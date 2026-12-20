//! Remote desktop passthrough guard and stuck-modifier recovery (#ProductivitySuite).
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(dead_code)] // fork WIP: no caller routes this subsystem from main() yet (fork HEAD state, kept for the upcoming wiring)
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    UI::{
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
};

static LAST_RCTRL_DOWN_MS: AtomicU64 = AtomicU64::new(0);
static RCTRL_HELD: AtomicBool = AtomicBool::new(false);
static FG_CACHE: Mutex<(isize, u64, String)> = Mutex::new((0, 0, String::new()));

pub fn now_ms() -> u64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
}

/// Returns lowercase executable basename (e.g. `"mstsc.exe"`) for `hwnd`.
pub unsafe fn hwnd_exe_name(hwnd: HWND) -> Option<String> {
    if hwnd.is_null() {
        return None;
    }
    let now = now_ms();
    {
        let c = FG_CACHE.lock().unwrap();
        if c.0 == hwnd as isize && now.saturating_sub(c.1) < 250 {
            return (!c.2.is_empty()).then(|| c.2.clone());
        }
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return None;
    }
    let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if p.is_null() {
        return None;
    }
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0;
    CloseHandle(p);
    let name = if ok && len > 0 {
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase()
    } else {
        String::new()
    };
    *FG_CACHE.lock().unwrap() = (hwnd as isize, now, name.clone());
    (!name.is_empty()).then_some(name)
}

pub fn matches_process_list(exe_basename: &str, list: &[String]) -> bool {
    if exe_basename.is_empty() {
        return false;
    }
    let low = exe_basename.to_ascii_lowercase();
    list.iter().any(|p| p.trim().eq_ignore_ascii_case(&low))
}

/// True when `remote_desktop_guard` is enabled and a remote-desktop client holds focus.
pub unsafe fn is_remote_foreground() -> bool {
    let cfg = winrust_common::config::load();
    if !cfg.input.remote_desktop_guard {
        return false;
    }
    let Some(name) = hwnd_exe_name(GetForegroundWindow()) else {
        return false;
    };
    matches_process_list(&name, &cfg.input.remote_processes)
}

/// Sends key-up events for all standard modifier keys to clear stuck state after RDP/VM switches.
pub fn unstick_modifiers() {
    let vks = [
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LWIN,
        VK_RWIN,
    ];
    let inputs: Vec<INPUT> = vks
        .into_iter()
        .map(|vk| {
            let mut i: INPUT = unsafe { std::mem::zeroed() };
            i.r#type = INPUT_KEYBOARD;
            i.Anonymous.ki = KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: 0,
            };
            i
        })
        .collect();
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

/// Returns true on a double-tap of Right Control within 350ms (auto-repeat ignored).
pub fn detect_double_rctrl(vk: u32, down: bool, t_ms: u64) -> bool {
    if vk != VK_RCONTROL as u32 {
        return false;
    }
    if !down {
        RCTRL_HELD.store(false, Relaxed);
        return false;
    }
    if RCTRL_HELD.swap(true, Relaxed) {
        return false; // OS auto-repeat while key held down
    }
    let prev = LAST_RCTRL_DOWN_MS.swap(t_ms, Relaxed);
    let dt = t_ms.saturating_sub(prev);
    if prev != 0 && (30..=350).contains(&dt) {
        LAST_RCTRL_DOWN_MS.store(0, Relaxed);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_process_matching_is_case_insensitive() {
        let list = vec!["mstsc.exe".into(), "RustDesk.exe".into()];
        assert!(matches_process_list("MSTSC.EXE", &list));
        assert!(matches_process_list("rustdesk.exe", &list));
        assert!(!matches_process_list("notepad.exe", &list));
    }

    #[test]
    fn double_tap_right_ctrl_triggers_once_within_window() {
        LAST_RCTRL_DOWN_MS.store(0, Relaxed);
        RCTRL_HELD.store(false, Relaxed);
        assert!(!detect_double_rctrl(VK_RCONTROL as u32, true, 1000));
        assert!(!detect_double_rctrl(VK_RCONTROL as u32, true, 1080)); // auto-repeat ignored
        assert!(!detect_double_rctrl(VK_RCONTROL as u32, false, 1100));
        assert!(detect_double_rctrl(VK_RCONTROL as u32, true, 1250));
        assert!(!detect_double_rctrl(VK_RCONTROL as u32, false, 1300));
        assert!(!detect_double_rctrl(VK_RCONTROL as u32, true, 2000)); // too late
    }
}
