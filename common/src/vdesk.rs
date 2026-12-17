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
pub fn same_desktop_as(window: windows_sys::Win32::Foundation::HWND, reference: windows_sys::Win32::Foundation::HWND) -> Option<bool> {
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
        use std::ptr::{null, null_mut};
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
            let same = same_desktop_as(a, b);
            assert_eq!(same, Some(true), "two windows of one process share the current desktop");
            // against the foreground the answer depends on where the test runs; unknown and true are both fine
            if !fg.is_null() {
                assert!(matches!(same_desktop_as(a, fg), Some(true) | None), "the test window is not on another desktop");
            }
            let dead = same_desktop_as(a, 1usize as *mut _); // a handle nothing owns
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
