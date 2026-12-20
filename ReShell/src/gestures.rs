//! Opt-in Mouse Gestures & Screen-Edge Wheel (#ProductivitySuite).
//! Zero hooks are installed when `Config.input.mouse_gestures_enabled` is false.
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(dead_code)] // fork WIP: no caller routes this subsystem from main() yet (fork HEAD state, kept for the upcoming wiring)
use std::{
    cell::RefCell,
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

static MOUSE_HOOK: AtomicIsize = AtomicIsize::new(0);
static TRACKING: AtomicBool = AtomicBool::new(false);
static LAST_MOVE_MS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static STROKE_PTS: RefCell<Vec<(i32, i32)>> = const { RefCell::new(Vec::new()) };
}

/// Converts raw cursor points into a deduplicated direction sequence (`U`, `D`, `L`, `R`).
pub fn quantize_stroke(pts: &[(i32, i32)], min_step_px: i32) -> String {
    if pts.len() < 2 {
        return String::new();
    }
    let mut seq = String::new();
    let mut anchor = pts[0];
    for &(x, y) in &pts[1..] {
        let dx = x - anchor.0;
        let dy = y - anchor.1;
        if dx.abs() < min_step_px && dy.abs() < min_step_px {
            continue;
        }
        let dir = if dx.abs() >= dy.abs() {
            if dx > 0 { 'R' } else { 'L' }
        } else if dy > 0 {
            'D'
        } else {
            'U'
        };
        if !seq.ends_with(dir) {
            seq.push(dir);
        }
        anchor = (x, y);
    }
    seq
}

fn tap_chord(mods: &[u16], vk: u16) {
    let mut seq = Vec::new();
    let push = |out: &mut Vec<INPUT>, k: u16, up: bool| {
        let mut i: INPUT = unsafe { std::mem::zeroed() };
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki = KEYBDINPUT {
            wVk: k,
            wScan: 0,
            dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
            time: 0,
            dwExtraInfo: 0,
        };
        out.push(i);
    };
    for &m in mods { push(&mut seq, m, false); }
    push(&mut seq, vk, false);
    push(&mut seq, vk, true);
    for &m in mods.iter().rev() { push(&mut seq, m, true); }
    unsafe { SendInput(seq.len() as u32, seq.as_ptr(), size_of::<INPUT>() as i32) };
}

unsafe fn dispatch_gesture(pattern: &str, target_hwnd: HWND) {
    let cfg = winrust_common::config::load();
    let Some(rule) = cfg.input.gestures.iter().find(|r| r.enabled && r.pattern.eq_ignore_ascii_case(pattern)) else {
        return;
    };
    let action = rule.action.clone();
    let hw_raw = target_hwnd as isize;
    std::thread::spawn(move || unsafe {
        let hw = hw_raw as HWND;
        match action.as_str() {
            "back" => tap_chord(&[VK_MENU], VK_LEFT),
            "forward" => tap_chord(&[VK_MENU], VK_RIGHT),
            "close_tab" => tap_chord(&[VK_CONTROL], b'W' as u16),
            "close_window" => {
                if !hw.is_null() {
                    PostMessageW(hw, WM_CLOSE, 0, 0);
                }
            }
            "minimize" => {
                if !hw.is_null() {
                    ShowWindow(hw, SW_MINIMIZE);
                }
            }
            "maximize" => {
                if !hw.is_null() {
                    ShowWindow(hw, if IsZoomed(hw) != 0 { SW_RESTORE } else { SW_MAXIMIZE });
                }
            }
            other => {
                if let Some(cmd) = other.strip_prefix("cmd:") {
                    let _ = winrust_common::launch::program(cmd.trim());
                } else if let Some(mod_name) = other.strip_prefix("rhai:") {
                    let _ = winrust_common::search::ask_all(&format!("WAKE {}", mod_name.trim()));
                }
            }
        }
    });
}

unsafe fn is_bypassed(fg: HWND) -> bool {
    let cfg = winrust_common::config::load();
    if crate::remote::is_remote_foreground() {
        return true;
    }
    if let Some(name) = crate::remote::hwnd_exe_name(fg) {
        if crate::remote::matches_process_list(&name, &cfg.input.gesture_bypass_processes) {
            return true;
        }
    }
    if !fg.is_null() {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(fg, &mut r) != 0 {
            let mon = MonitorFromPoint(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                let style = GetWindowLongW(fg, GWL_STYLE) as u32;
                let borderless = (style & WS_CAPTION) == 0;
                if borderless && r.left <= mi.rcMonitor.left && r.top <= mi.rcMonitor.top && r.right >= mi.rcMonitor.right && r.bottom >= mi.rcMonitor.bottom {
                    return true;
                }
            }
        }
    }
    false
}

unsafe extern "system" fn mouse_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    // the net: a panic inside a low-level mouse hook would first hang the hook (the system's timeout removes
    // it — gestures die until restart) and then abort reshell as it unwinds out of the FFI boundary. Caught
    // here, the hook has logged the backtrace and gestures keep working; the click falls through the chain.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { mouse_hook_body(n, w, l) }))
        .unwrap_or_else(|_| unsafe { CallNextHookEx(MOUSE_HOOK.load(Relaxed) as _, n, w, l) })
}

unsafe fn mouse_hook_body(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let m = &*(l as *const MSLLHOOKSTRUCT);
        if m.flags & LLMHF_INJECTED == 0 {
            match w as u32 {
                WM_RBUTTONDOWN => {
                    let fg = GetForegroundWindow();
                    if !is_bypassed(fg) {
                        TRACKING.store(true, Relaxed);
                        LAST_MOVE_MS.store(crate::remote::now_ms(), Relaxed);
                        STROKE_PTS.with_borrow_mut(|pts| {
                            pts.clear();
                            pts.push((m.pt.x, m.pt.y));
                        });
                    }
                }
                WM_MOUSEMOVE if TRACKING.load(Relaxed) => {
                    LAST_MOVE_MS.store(crate::remote::now_ms(), Relaxed);
                    STROKE_PTS.with_borrow_mut(|pts| {
                        if pts.len() < 256 {
                            pts.push((m.pt.x, m.pt.y));
                        }
                    });
                }
                WM_RBUTTONUP if TRACKING.swap(false, Relaxed) => {
                    let elapsed = crate::remote::now_ms().saturating_sub(LAST_MOVE_MS.load(Relaxed));
                    let pts = STROKE_PTS.with_borrow_mut(std::mem::take);
                    // Pause > 550ms cancels gesture safely; only swallow RBUTTONUP when a valid gesture matched
                    if elapsed <= 550 {
                        let pat = quantize_stroke(&pts, 20);
                        if !pat.is_empty() {
                            let cfg = winrust_common::config::load();
                            if cfg.input.gestures.iter().any(|g| g.enabled && g.pattern.eq_ignore_ascii_case(&pat)) {
                                dispatch_gesture(&pat, GetForegroundWindow());
                                return 1;
                            }
                        }
                    }
                }
                WM_MOUSEWHEEL => {
                    let cfg = winrust_common::config::load();
                    if cfg.input.edge_wheel_volume && m.pt.x >= GetSystemMetrics(SM_CXSCREEN) - 4 {
                        let up = ((m.mouseData >> 16) as i16) > 0;
                        std::thread::spawn(move || tap_chord(&[], if up { VK_VOLUME_UP } else { VK_VOLUME_DOWN }));
                        return 1;
                    }
                }
                _ => {}
            }
        }
    }
    CallNextHookEx(MOUSE_HOOK.load(Relaxed) as _, n, w, l)
}

/// Dynamically installs or uninstalls `WH_MOUSE_LL` based on `Config.input.mouse_gestures_enabled`.
pub fn sync() {
    let want = winrust_common::config::load().input.mouse_gestures_enabled;
    let cur = MOUSE_HOOK.load(Relaxed);
    if want && cur == 0 {
        let h = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), GetModuleHandleW(null_mut()), 0) };
        if !h.is_null() {
            MOUSE_HOOK.store(h as isize, Relaxed);
        }
    } else if !want && cur != 0 {
        unsafe { UnhookWindowsHookEx(cur as _) };
        MOUSE_HOOK.store(0, Relaxed);
        TRACKING.store(false, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stroke_quantizes_cleanly_to_directions() {
        let pts = [(0, 0), (30, 2), (60, 0), (62, 40), (60, 80)];
        assert_eq!(quantize_stroke(&pts, 18), "RD");
    }

    #[test]
    fn micro_jitter_produces_empty_gesture() {
        let pts = [(100, 100), (105, 102), (103, 106)];
        assert_eq!(quantize_stroke(&pts, 20), "");
    }
}
