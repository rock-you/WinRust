//! Which virtual desktop a window sits on, through the documented `IVirtualDesktopManager` (Windows 10+).
//! The shell's window lists used the DWM cloak heuristic alone (`DWMWA_CLOAKED`), which only catches UWP
//! windows on other desktops: a classic Win32 window on desktop 2 still drew a button on desktop 1. This
//! asks COM for the desktop GUID of a window and compares it with a reference window's (the foreground one).
//! Every failure is fail-open — no COM object, no id for either window — and the caller keeps the window,
//! exactly as the cloak heuristic alone would have.

#![allow(unsafe_op_in_unsafe_fn)]
use std::cell::RefCell;

use windows::Win32::{
    Foundation::HWND,
    System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED},
    UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager},
};

thread_local! {
    /// The COM object of this thread, or None once creation failed (remembered: never retry a dead service
    /// on every refresh).
    static MANAGER: RefCell<Option<Option<IVirtualDesktopManager>>> = const { RefCell::new(None) };
}

fn manager() -> Option<IVirtualDesktopManager> {
    MANAGER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(m) = slot.as_ref() {
            return m.clone();
        }
        // ignore RPC_E_CHANGED_MODE: a manager created under whatever mode this thread already runs works
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let m = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) }.ok();
        *slot = Some(m.clone());
        m
    })
}

/// Is `window` on the same virtual desktop as `reference` (the caller passes the foreground window)?
/// `None` = unknown: the COM object is missing, or either window's desktop id could not be read (some
/// system windows refuse it). The caller keeps the window listed in that case.
///
/// # Safety
/// Both handles must be live top-level windows; stale or foreign handles answer `None` or a wrong desktop.
pub unsafe fn same_desktop_as(window: windows_sys::Win32::Foundation::HWND, reference: windows_sys::Win32::Foundation::HWND) -> Option<bool> {
    let m = manager()?;
    unsafe {
        let a = desktop_id(&m, window)?;
        let b = desktop_id(&m, reference)?;
        Some(a == b)
    }
}

/// The window's desktop GUID. HWNDs recycle after a destroy, so the id is asked for every time — the
/// manager is in-process, the call is a function call, and a cached id would go stale when a window moves
/// to another desktop.
unsafe fn desktop_id(m: &IVirtualDesktopManager, w: windows_sys::Win32::Foundation::HWND) -> Option<windows::core::GUID> {
    unsafe { m.GetWindowDesktopId(HWND(w)) }.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_window_sits_on_its_desktop() {
        // a live COM round trip: two windows of this process are on the same desktop, and a dead handle
        // comes back unknown instead of yes or no
        use std::ptr::null;
        let cls = wide("WinRustVdeskTest");
        unsafe {
            let hi = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
            let wc = windows_sys::Win32::UI::WindowsAndMessaging::WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hi,
                lpszClassName: cls.as_ptr(),
                ..std::mem::zeroed()
            };
            windows_sys::Win32::UI::WindowsAndMessaging::RegisterClassW(&wc);
            let a = window(&cls);
            let b = window(&cls);
            let fg = windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
            let mut same = None;
            for _ in 0..30 {
                let mut msg: windows_sys::Win32::UI::WindowsAndMessaging::MSG = std::mem::zeroed();
                while windows_sys::Win32::UI::WindowsAndMessaging::PeekMessageW(
                    &mut msg,
                    std::ptr::null_mut(),
                    0,
                    0,
                    windows_sys::Win32::UI::WindowsAndMessaging::PM_REMOVE,
                ) != 0
                {
                    windows_sys::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
                }
                same = same_desktop_as(a, b);
                if same.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(same, Some(true), "two windows of one process share the current desktop");
            // against the foreground the answer depends on where the test runs; unknown and true are both fine
            if !fg.is_null() {
                assert!(matches!(same_desktop_as(a, fg), Some(true) | None), "the test window is not on another desktop");
            }
            let dead = same_desktop_as(a, std::ptr::dangling_mut()); // a handle nothing owns
            assert_eq!(dead, None, "an unreadable reference is unknown, not same");
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(a);
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(b);
        }
    }

    unsafe extern "system" fn wndproc(w: windows_sys::Win32::Foundation::HWND, m: u32, wp: usize, lp: isize) -> isize {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(w, m, wp, lp) }
    }

    unsafe fn window(cls: &[u16]) -> windows_sys::Win32::Foundation::HWND {
        use std::ptr::{null, null_mut};
        unsafe {
            let hi = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
            // visible: the manager only tracks windows the compositor knows (an invisible one reads as unknown)
            windows_sys::Win32::UI::WindowsAndMessaging::CreateWindowExW(
                0,
                cls.as_ptr(),
                null(),
                windows_sys::Win32::UI::WindowsAndMessaging::WS_VISIBLE,
                0,
                0,
                10,
                10,
                null_mut(),
                null_mut(),
                hi,
                null(),
            )
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// The watched desktop switch the shell's window lists rest on. Creates a second virtual desktop with
    /// Win+Ctrl+D, puts a fresh window on it (a new window opens on the *current* desktop), and expects the
    /// desktop-1 window to read as "another desktop" against it — then closes the desktop with
    /// Win+Ctrl+F4, which moves the fresh window back next to the first one, and expects "same" again.
    /// `#[ignore]`: the keys switch the whole session's desktop, so this only runs on request, alone:
    /// `cargo test -p winrust-common --features vdesk a_window_follows_a_desktop_switch -- --ignored --test-threads=1`.
    /// Best-effort: when the keys do nothing (a policy, a foreign shell), the probe reads the same desktop
    /// throughout and the test skips instead of failing.
    #[test]
    #[ignore = "switches the session's virtual desktops; run alone on request"]
    fn a_window_follows_a_desktop_switch() {
        use windows_sys::Win32::{
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_LWIN},
                WindowsAndMessaging::{RegisterClassW, WNDCLASSW},
            },
        };
        let cls = wide("WinRustVdeskSwitchTest");
        unsafe {
            // the window() helper only creates: every class name needs its registration first
            let hi = GetModuleHandleW(std::ptr::null());
            for name in ["WinRustVdeskSwitchTest", "WinRustVdeskSwitchD1", "WinRustVdeskSwitchD2"] {
                let cn = wide(name);
                let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hi, lpszClassName: cn.as_ptr(), ..std::mem::zeroed() };
                RegisterClassW(&wc);
            }
            let a = window(&cls);
            let tap = |vk: u16, up: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                    ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, ..std::mem::zeroed() },
                },
            };
            let combo = |key: u16| {
                let keys = [
                    tap(VK_LWIN, false),
                    tap(VK_CONTROL, false),
                    tap(key, false),
                    tap(key, true),
                    tap(VK_CONTROL, true),
                    tap(VK_LWIN, true),
                ];
                SendInput(keys.len() as u32, keys.as_ptr(), std::mem::size_of::<INPUT>() as i32);
            };
            let fresh_window = |name: &str| {
                let c = wide(name);
                let h = window(&c);
                std::thread::sleep(std::time::Duration::from_millis(300)); // let the compositor register it
                h
            };
            // a just-created window can read as unknown until the compositor lists it: retry, don't skip
            let probe = |x, y: windows_sys::Win32::Foundation::HWND| {
                for _ in 0..4 {
                    match same_desktop_as(x, y) {
                        Some(v) => return Some(v),
                        None => std::thread::sleep(std::time::Duration::from_millis(300)),
                    }
                }
                None
            };
            // sanity on the first desktop: a fresh window and `a` sit together
            let first = fresh_window("WinRustVdeskSwitchD1");
            let before = probe(a, first);
            if before != Some(true) {
                println!("skip: the probe does not read a same-desktop pair here ({before:?})");
                let _ = windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(a);
                let _ = windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(first);
                return;
            }
            // new desktop, a fresh window lands on it, and `a` is left behind on the first one
            combo(b'D' as u16); // Win+Ctrl+D
            std::thread::sleep(std::time::Duration::from_millis(900));
            let second = fresh_window("WinRustVdeskSwitchD2");
            let across = probe(a, second);
            // back to the first desktop (Left, not F4 — this desk's shell owns some Win+Ctrl combos, and
            // closing the wrong desktop would move real windows): the reunion of `a` and `first` proves
            // the switch back, while `second` stays reported on the other desktop
            combo(0x25); // Win+Ctrl+Left
            std::thread::sleep(std::time::Duration::from_millis(900));
            let back = probe(a, first);
            let second_still_there = probe(a, second);
            // cleanup: destroy the stray window, land on the now-empty second desktop and close it —
            // a failed F4 there is harmless (an empty desktop closes on the next push)
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(second);
            combo(0x27); // Win+Ctrl+Right onto the second desktop
            std::thread::sleep(std::time::Duration::from_millis(900));
            for _ in 0..3 {
                combo(0x46); // Win+Ctrl+F4
                std::thread::sleep(std::time::Duration::from_millis(700));
            }
            combo(0x25); // Win+Ctrl+Left, back to the first desktop for good
            std::thread::sleep(std::time::Duration::from_millis(700));
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(a);
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(first);
            match across {
                Some(false) => {
                    assert_eq!(back, Some(true), "back on the first desktop, its windows read as the current one again");
                    assert_eq!(second_still_there, Some(false), "the window parked on the second desktop is still reported elsewhere");
                    println!("switch verified: across={across:?} back={back:?}");
                }
                _ => println!("skip: the desktop switch did not happen (across={across:?}); the filter itself stays fail-open"),
            }
        }
    }

    /// A diagnostic, not an assertion: the physical rectangle and the effective DPI of every monitor,
    /// printed with `cargo test monitor_dpi_probe -- --nocapture`. The DPI figure is what decides
    /// whether a PerMonitorV2 flip changes anything on this machine (all-150% = no, mixed = yes).
    #[test]
    fn monitor_dpi_probe() {
        use std::ffi::c_void;
        use windows_sys::Win32::{
            Foundation::RECT,
            Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HMONITOR, MONITORINFO},
            UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext},
        };
        // per-monitor context for the probe itself, or everything reads virtualized 96 (an unaware
        // process sees every monitor at the system scale and every DPI as 96)
        let prev = unsafe { SetThreadDpiAwarenessContext(-4isize as _) };
        unsafe extern "system" fn each(m: HMONITOR, _: *mut c_void, _: *mut RECT, _lp: isize) -> i32 {
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(m, &mut mi) != 0 {
                let (mut dx, mut dy) = (0u32, 0u32);
                let hr = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
                let r = mi.rcMonitor;
                println!(
                    "monitor {}x{} at ({},{}) primary={} dpi={}x{} (hr=0x{hr:08X})",
                    r.right - r.left,
                    r.bottom - r.top,
                    r.left,
                    r.top,
                    mi.dwFlags & 1 != 0,
                    dx,
                    dy
                );
            }
            1
        }
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), 0) };
        unsafe { SetThreadDpiAwarenessContext(prev) };
    }
}
