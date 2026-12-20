//! Opt-in global / per-app Keyboard Remapper & CapsLock+IJKL navigation layer (#ProductivitySuite).
//! Zero key interference when `Config.input.keyboard_remapper_enabled` is false.
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(dead_code)] // fork WIP: no caller routes this subsystem from main() yet (fork HEAD state, kept for the upcoming wiring)
use std::process::{Command, Stdio};
use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::GetForegroundWindow};

/// OS-critical chords that are NEVER swallowed or remapped.
pub fn is_protected_chord(ctrl: bool, alt: bool, _shift: bool, win: bool, vk: u32) -> bool {
    if ctrl && alt && (vk == VK_DELETE as u32 || vk == VK_BACK as u32) {
        return true;
    }
    if win && vk == b'L' as u32 {
        return true;
    }
    if alt && vk == VK_F4 as u32 {
        return true;
    }
    false
}

fn send_key_chord(mods: u32, vk: u32) {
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
    if mods & MOD_CONTROL != 0 { push(&mut seq, VK_CONTROL, false); }
    if mods & MOD_ALT != 0 { push(&mut seq, VK_MENU, false); }
    if mods & MOD_SHIFT != 0 { push(&mut seq, VK_SHIFT, false); }
    if mods & MOD_WIN != 0 { push(&mut seq, VK_LWIN, false); }
    push(&mut seq, vk as u16, false);
    push(&mut seq, vk as u16, true);
    if mods & MOD_WIN != 0 { push(&mut seq, VK_LWIN, true); }
    if mods & MOD_SHIFT != 0 { push(&mut seq, VK_SHIFT, true); }
    if mods & MOD_ALT != 0 { push(&mut seq, VK_MENU, true); }
    if mods & MOD_CONTROL != 0 { push(&mut seq, VK_CONTROL, true); }
    unsafe { SendInput(seq.len() as u32, seq.as_ptr(), size_of::<INPUT>() as i32) };
}

fn spawn_launch(spec: &str) {
    let rest = spec.trim();
    let (exe, args) = rest.split_once('|').unwrap_or((rest, ""));
    let exe = exe.trim().to_string();
    let args = args.trim().to_string();
    if exe.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let mut cmd = Command::new(&exe);
        if !args.is_empty() {
            cmd.args(args.split_whitespace());
        }
        let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    });
}

/// Evaluates opt-in remapper rules. Returns `Some(true)` if handled & swallowed.
pub unsafe fn handle_key(vk: u32, down: bool, win_held: bool, ctrl_held: bool) -> bool {
    let cfg = winrust_common::config::load();
    if !cfg.input.keyboard_remapper_enabled {
        return false;
    }
    let alt = GetAsyncKeyState(VK_MENU as i32) < 0;
    let shift = GetAsyncKeyState(VK_SHIFT as i32) < 0;
    if is_protected_chord(ctrl_held, alt, shift, win_held, vk) {
        return false;
    }

    // Optional CapsLock + I/J/K/L -> arrow navigation layer
    if cfg.input.capslock_ijkl_layer && GetAsyncKeyState(VK_CAPITAL as i32) < 0 {
        let arrow = match vk as u8 {
            b'I' => Some(VK_UP),
            b'J' => Some(VK_LEFT),
            b'K' => Some(VK_DOWN),
            b'L' => Some(VK_RIGHT),
            _ => None,
        };
        if let Some(avk) = arrow {
            if down {
                std::thread::spawn(move || send_key_chord(0, avk as u32));
            }
            return true;
        }
    }

    if cfg.input.remaps.is_empty() {
        return false;
    }
    let fg_exe = crate::remote::hwnd_exe_name(GetForegroundWindow()).unwrap_or_default();
    for r in &cfg.input.remaps {
        if !r.enabled {
            continue;
        }
        if !r.app_filter.trim().is_empty() && !r.app_filter.trim().eq_ignore_ascii_case(&fg_exe) {
            continue;
        }
        let Some((fmods, fvk)) = winrust_common::config::parse_hotkey(&r.from) else {
            continue;
        };
        if fvk != vk
            || ctrl_held != (fmods & MOD_CONTROL != 0)
            || alt != (fmods & MOD_ALT != 0)
            || shift != (fmods & MOD_SHIFT != 0)
            || win_held != (fmods & MOD_WIN != 0)
        {
            continue;
        }
        if down {
            if let Some(target) = r.to.strip_prefix("launch:") {
                spawn_launch(target);
            } else if let Some((tmods, tvk)) = winrust_common::config::parse_hotkey(&r.to) {
                std::thread::spawn(move || send_key_chord(tmods, tvk));
            }
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_chords_never_intercepted() {
        assert!(is_protected_chord(true, true, false, false, VK_DELETE as u32));
        assert!(is_protected_chord(true, true, false, false, VK_BACK as u32));
        assert!(is_protected_chord(false, false, false, true, b'L' as u32));
        assert!(is_protected_chord(false, true, false, false, VK_F4 as u32));
        assert!(!is_protected_chord(true, false, false, false, b'K' as u32));
    }
}
