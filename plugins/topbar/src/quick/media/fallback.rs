//! Core Audio window fallback for media commands when no SMTC session is available (#4711).
//!
//! When neither in-process SMTC nor the unelevated SMTC helper finds a session, routes `WM_APPCOMMAND`
//! to the frontmost top-level window of an active Core Audio render session, guarded against bounce loops.

use crate::*;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use windows_sys::Win32::System::{SystemInformation::GetTickCount64, Threading::GetCurrentProcessId};

const BOUNCE_GUARD_MS: u64 = 400;
/// Packs `(cmd as u64) << 56 | (tick_ms & 0x00FF_FFFF_FFFF_FFFF)` to suppress `DefWindowProcW -> HSHELL_APPCOMMAND` loops.
static LAST_SENT: AtomicU64 = AtomicU64::new(0);

pub(super) fn appcommand_for(cmd: u8) -> Option<u32> {
    match cmd {
        0 => Some(APPCOMMAND_MEDIA_PREVIOUSTRACK),
        1 => Some(APPCOMMAND_MEDIA_PLAY_PAUSE),
        2 => Some(APPCOMMAND_MEDIA_NEXTTRACK),
        3 => Some(APPCOMMAND_MEDIA_STOP),
        4 => Some(APPCOMMAND_MEDIA_PLAY),
        5 => Some(APPCOMMAND_MEDIA_PAUSE),
        _ => None,
    }
}

pub(super) fn appcommand_lparam(appcmd: u32) -> LPARAM {
    ((appcmd as usize) << 16) as LPARAM
}

fn pack_sent(cmd: u8, tick: u64) -> u64 {
    (((cmd as u64) + 1) << 56) | (tick & 0x00FF_FFFF_FFFF_FFFF)
}

fn unpack_sent(packed: u64) -> (u8, u64) {
    (((packed >> 56).saturating_sub(1)) as u8, packed & 0x00FF_FFFF_FFFF_FFFF)
}

fn allow_send(prev_packed: u64, cmd: u8, now: u64) -> bool {
    if prev_packed == 0 {
        return true;
    }
    let (prev_cmd, prev_tick) = unpack_sent(prev_packed);
    prev_cmd != cmd || now.saturating_sub(prev_tick) >= BOUNCE_GUARD_MS
}

fn pick_target<T: Copy + PartialEq>(
    candidates: &[(T, u32, String)],
    pids: &[u32],
    exes: &[String],
    self_pid: u32,
    foreground: Option<T>,
) -> Option<T> {
    candidates.iter().find_map(|(w, pid, exe)| {
        if *pid == self_pid || foreground == Some(*w) {
            return None;
        }
        (pids.contains(pid) || (!exe.is_empty() && exes.iter().any(|e| e == exe))).then_some(*w)
    })
}

/// Routes a media command (`0..=5`) as `WM_APPCOMMAND` to the frontmost active Core Audio window.
pub(super) fn send_media_command(cmd: u8) -> bool {
    let Some(appcmd) = appcommand_for(cmd) else { return false };
    let now = unsafe { GetTickCount64() };
    let prev = LAST_SENT.load(Relaxed);
    if !allow_send(prev, cmd, now) {
        return false;
    }
    let (pids, exes) = super::super::source::sounding_apps();
    if pids.is_empty() && exes.is_empty() {
        return false;
    }
    let mut wins: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut wins as *mut _ as LPARAM) };
    let self_pid = unsafe { GetCurrentProcessId() };
    let fg = unsafe { GetForegroundWindow() };
    let candidates: Vec<(HWND, u32, String)> = wins
        .into_iter()
        .map(|w| {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(w, &mut pid) };
            (w, pid, unsafe { exe_of(w) })
        })
        .collect();
    let Some(target) = pick_target(&candidates, &pids, &exes, self_pid, (!fg.is_null()).then_some(fg)) else {
        return false;
    };
    LAST_SENT.store(pack_sent(cmd, now), Relaxed);
    unsafe { PostMessageW(target, WM_APPCOMMAND, target as WPARAM, appcommand_lparam(appcmd)) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appcommand_mapping_roundtrips_with_appcommand_of() {
        for (cmd, expected) in [
            (0, APPCOMMAND_MEDIA_PREVIOUSTRACK),
            (1, APPCOMMAND_MEDIA_PLAY_PAUSE),
            (2, APPCOMMAND_MEDIA_NEXTTRACK),
            (3, APPCOMMAND_MEDIA_STOP),
            (4, APPCOMMAND_MEDIA_PLAY),
            (5, APPCOMMAND_MEDIA_PAUSE),
        ] {
            let code = appcommand_for(cmd).unwrap();
            assert_eq!(code, expected);
            assert_eq!(appcommand_of(appcommand_lparam(code)), expected);
        }
        assert_eq!(appcommand_for(6), None);
    }

    #[test]
    fn bounce_guard_blocks_immediate_repeat_and_allows_after_cooldown() {
        assert!(allow_send(0, 1, 1000));
        let sent = pack_sent(1, 1000);
        assert!(!allow_send(sent, 1, 1005));
        assert!(!allow_send(sent, 1, 1399));
        assert!(allow_send(sent, 1, 1400));
        assert!(allow_send(sent, 2, 1005));
    }

    #[test]
    fn target_picker_skips_self_and_foreground_and_matches_pid_or_exe() {
        let rows = vec![
            (1usize, 100u32, r"c:\app\topbar.exe".to_string()),
            (2usize, 200u32, r"c:\app\vlc.exe".to_string()),
            (3usize, 300u32, r"c:\app\spotify.exe".to_string()),
            (4usize, 400u32, r"c:\app\chrome.exe".to_string()),
        ];
        // Skips self (100) and foreground (2), picks matching exe (4).
        assert_eq!(pick_target(&rows, &[200], &[r"c:\app\chrome.exe".into()], 100, Some(2)), Some(4));
        // Picks frontmost matching PID when not foreground.
        assert_eq!(pick_target(&rows, &[200, 300], &[], 100, None), Some(2));
        // Returns None when nothing matches.
        assert_eq!(pick_target(&rows, &[999], &[], 100, None), None);
    }
}
