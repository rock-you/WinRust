//! Recovery from a Win or Alt release the hook never saw (#3098, #3152) and UIPI `SendInput` checks.

use super::*;
use crate::run::hook_match::{
    alt_down_after, alt_recovery_mask, alt_release_targets, alt_system_bits, drop_streak_blocks,
    should_swallow_on_recovery, uipi_blocks_send_input, win_recovery_mask,
};

/// Everything `kb_hook` has to reset when its Win view goes stale - a Win release was lost and the system
/// says both physical Win keys are up (#3098). The swallow bits belong to that state: leaving
/// `SWALLOWED_WIN` set made the hook eat every later non-modifier key, the "keyboard dead inside the
/// game" report.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(in crate::run) struct WinStaleReset {
    pub win_down: u8,
    pub win_held: u32,
    pub win_alone: bool,
    pub swallowed_win: u8,
    pub clear_swallowed_keys: bool,
}

/// `Some` when the hook still tracks a Win key as held (`seen != 0`) but Windows holds neither
/// (`system == 0`): a release went missing (Secure Desktop, Game Bar, a fullscreen focus fight), so
/// every piece of Win state is stale - the swallow bits included.
pub(in crate::run) fn win_reset_if_stale(seen: u8, system: u8) -> Option<WinStaleReset> {
    (seen != 0 && system == 0)
        .then_some(WinStaleReset { win_down: 0, win_held: 0, win_alone: false, swallowed_win: 0, clear_swallowed_keys: true })
}

pub(in crate::run) fn modifier_tracked_down(vk: u16) -> bool {
    match vk {
        VK_LWIN => WIN_DOWN.load(Relaxed) & 1 != 0,
        VK_RWIN => WIN_DOWN.load(Relaxed) & 2 != 0,
        VK_LMENU => ALT_DOWN.load(Relaxed) & 1 != 0,
        VK_RMENU => ALT_DOWN.load(Relaxed) & 2 != 0,
        VK_MENU => ALT_DOWN.load(Relaxed) != 0,
        _ => false,
    }
}

/// Whether `RecoverRelease` should inject a release: skip when the key cleared or was re-pressed, and keep AltGr
/// (`Ctrl+RAlt`, plus generic `VK_MENU` which Windows may report first under Ctrl) safe.
pub(in crate::run) fn should_release_stuck_alt(vk: u16, async_down: bool, tracked_down: bool, ctrl_down: bool) -> bool {
    async_down && !tracked_down && !(ctrl_down && matches!(vk, VK_RMENU | VK_MENU))
}

/// Runs a `RecoverRelease` on `kb-synth`: skips `SendInput` if the key already cleared or was re-pressed, and trips
/// `SENDINPUT_BLOCKED` after consecutive silent drops so UIPI/anti-cheat filters never cause a swallow loop.
pub(in crate::run) unsafe fn exec_recover_release(vk: u16, ext: bool) -> bool {
    let still_down = should_release_stuck_alt(
        vk,
        GetAsyncKeyState(vk as i32) < 0,
        modifier_tracked_down(vk),
        GetAsyncKeyState(VK_CONTROL as i32) < 0,
    );
    if !still_down {
        STUCK_DROP_STREAK.store(0, Relaxed);
        return true;
    }
    if !masked_release(vk, ext) {
        SENDINPUT_BLOCKED.store(true, Relaxed);
        return false;
    }
    let still_stuck = should_release_stuck_alt(
        vk,
        GetAsyncKeyState(vk as i32) < 0,
        modifier_tracked_down(vk),
        GetAsyncKeyState(VK_CONTROL as i32) < 0,
    );
    let (next_streak, blocked) = drop_streak_blocks(still_stuck, STUCK_DROP_STREAK.load(Relaxed));
    STUCK_DROP_STREAK.store(next_streak, Relaxed);
    if blocked {
        SENDINPUT_BLOCKED.store(true, Relaxed);
    } else if !still_stuck {
        SENDINPUT_BLOCKED.store(false, Relaxed);
    }
    !blocked
}

fn note_swallowed_key(vk: u32) {
    SWALLOWED_KEYS.with_borrow_mut(|keys| {
        if !keys.contains(&vk) {
            keys.push(vk);
        }
    });
}

/// Tracks `WIN_DOWN` and recovers a stuck Win release (or stale `WIN_DOWN`) on real non-Win key-downs.
/// Returns `((prev_win, next_win), swallowed)`.
pub(in crate::run) unsafe fn track_win_key(vk: u32, down: bool, injected: bool) -> ((u8, u8), bool) {
    let prev = WIN_DOWN.load(Relaxed);
    let next = win_down_after(prev, vk, down);
    if next != prev {
        WIN_DOWN.store(next, Relaxed);
        if vk == b'L' as u32 && down {
            WIN_ALONE.store(false, Relaxed); // Win+L release goes to the Secure Desktop
        }
        return ((prev, next), false);
    }
    if matches!(vk as u16, VK_LWIN | VK_RWIN) || !down || injected {
        return ((prev, next), false);
    }
    // a lost release leaves Win held: typing G then opened the Game Bar (#308). Win+V's panel steals the keyboard
    // while Win is mid-release and can leave it held the same way: swallow a non-modifier key that catches the stuck
    // state only when a synthetic release was actually queued (never when SendInput is blocked, #3152).
    let sys = (GetAsyncKeyState(VK_LWIN as i32) < 0) as u8 | ((GetAsyncKeyState(VK_RWIN as i32) < 0) as u8) << 1;
    let stuck = win_recovery_mask(next, sys, REMOTE_FG.load(Relaxed));
    if stuck != 0 {
        let mut queued = false;
        for (bit, win_vk) in [(1, VK_LWIN), (2, VK_RWIN)] {
            if stuck & bit != 0 {
                queued |= queue_recover_release(win_vk, true);
            }
        }
        if should_swallow_on_recovery(queued, sc::is_modifier_vk(vk)) {
            note_swallowed_key(vk);
            return ((prev, next), true);
        }
        return ((prev, next), false);
    }
    // The opposite stale state: our hook still thinks Win is down, but Windows has both Win keys up (#3098).
    if let Some(reset) = win_reset_if_stale(next, sys) {
        WIN_DOWN.store(reset.win_down, Relaxed);
        WIN_ALONE.store(reset.win_alone, Relaxed);
        WIN_HELD.store(reset.win_held, Relaxed);
        SWALLOWED_WIN.store(reset.swallowed_win, Relaxed);
        CHORD_NEEDS_E8.store(false, Relaxed);
        if reset.clear_swallowed_keys {
            SWALLOWED_KEYS.with_borrow_mut(|keys| keys.clear());
        }
        return ((prev, reset.win_down), false);
    }
    ((prev, next), false)
}

/// Pure Alt key transition used by `track_alt_key`: updates tracked state, clears stale L/R bits when both physical
/// keys are up, then queues recovery. Returns whether the key-down must be swallowed.
pub(in crate::run) fn track_alt_state(
    alt_down: &AtomicU8, vk: u32, down: bool, injected: bool, sys_alt: u8, ctrl_down: bool, remote_fg: bool,
    switching: bool, mut queue: impl FnMut(u16, bool) -> bool, mut swallow: impl FnMut(u32),
) -> bool {
    let prev = alt_down.load(Relaxed);
    let next = alt_down_after(prev, vk, down);
    if next != prev {
        alt_down.store(next, Relaxed);
        return false;
    }
    if matches!(vk as u16, VK_LMENU | VK_RMENU | VK_MENU) || !down || injected || switching {
        return false;
    }
    let mut seen = next;
    if sys_alt & 3 == 0 && seen != 0 {
        // Lost Alt-up during a game/display transition: hook still holds L/R bits while Windows has both physical
        // keys up. Clear them before deciding so a generic VK_MENU stuck bit recovers on this key, not the next.
        alt_down.store(0, Relaxed);
        seen = 0;
    }
    let stuck = alt_recovery_mask(seen, sys_alt, ctrl_down, remote_fg, false);
    if stuck != 0 {
        let mut queued = false;
        for (alt_vk, ext) in alt_release_targets(stuck) {
            queued |= queue(alt_vk, ext);
        }
        // A physical Alt press racing the queued release makes kb-synth skip it; do not swallow the key then.
        if should_swallow_on_recovery(queued, sc::is_modifier_vk(vk)) && alt_down.load(Relaxed) == 0 {
            swallow(vk);
            return true;
        }
    }
    false
}

/// Tracks `ALT_DOWN` and recovers a stuck Alt release (or stale `ALT_DOWN`) on real non-Alt key-downs.
pub(in crate::run) unsafe fn track_alt_key(vk: u32, down: bool, injected: bool) -> bool {
    let sys = alt_system_bits(
        GetAsyncKeyState(VK_LMENU as i32) < 0,
        GetAsyncKeyState(VK_RMENU as i32) < 0,
        GetAsyncKeyState(VK_MENU as i32) < 0,
    );
    track_alt_state(
        &ALT_DOWN, vk, down, injected, sys, GetAsyncKeyState(VK_CONTROL as i32) < 0, REMOTE_FG.load(Relaxed),
        SWITCHING.load(Relaxed), queue_recover_release, note_swallowed_key,
    )
}

/// Alt half of `recover_stuck_modifiers`, split out to test the stale-reset and generic `VK_MENU` release plan.
pub(in crate::run) fn recover_alt_modifiers(
    alt_down: &AtomicU8, sys_alt: u8, ctrl_down: bool, remote_fg: bool, switching: bool, mut queue: impl FnMut(u16, bool),
) {
    if remote_fg || switching {
        return;
    }
    let mut seen = alt_down.load(Relaxed);
    if sys_alt & 3 == 0 && seen != 0 {
        alt_down.store(0, Relaxed);
        seen = 0;
    }
    for (vk, ext) in alt_release_targets(alt_recovery_mask(seen, sys_alt, ctrl_down, false, false)) {
        queue(vk, ext);
    }
}

/// Proactively releases any Win/Alt key stuck down in Windows once focus moves to an unblocked local window,
/// so mouse clicks (e.g. Chrome Alt+Click downloading HTML, #3152) never stay broken before the next keypress.
pub(in crate::run) unsafe fn recover_stuck_modifiers() {
    if REMOTE_FG.load(Relaxed) || SENDINPUT_BLOCKED.load(Relaxed) {
        return;
    }
    let sys_win = (GetAsyncKeyState(VK_LWIN as i32) < 0) as u8 | ((GetAsyncKeyState(VK_RWIN as i32) < 0) as u8) << 1;
    let stuck_w = win_recovery_mask(WIN_DOWN.load(Relaxed), sys_win, false);
    for (bit, vk) in [(1, VK_LWIN), (2, VK_RWIN)] {
        if stuck_w & bit != 0 {
            queue_recover_release(vk, true);
        }
    }
    let sys_alt = alt_system_bits(
        GetAsyncKeyState(VK_LMENU as i32) < 0,
        GetAsyncKeyState(VK_RMENU as i32) < 0,
        GetAsyncKeyState(VK_MENU as i32) < 0,
    );
    recover_alt_modifiers(
        &ALT_DOWN, sys_alt, GetAsyncKeyState(VK_CONTROL as i32) < 0, false, SWITCHING.load(Relaxed),
        |vk, ext| {
            queue_recover_release(vk, ext);
        },
    );
}

unsafe fn token_uipi(tok: HANDLE) -> Result<(u32, bool), u32> {
    use windows_sys::Win32::{
        Foundation::GetLastError,
        Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TokenIntegrityLevel, TokenUIAccess},
    };
    let mut buf = [0u64; 16]; // u64: TOKEN_MANDATORY_LABEL holds a pointer, a byte array is not aligned for it
    let mut len = 0u32;
    if GetTokenInformation(tok, TokenIntegrityLevel, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut len) == 0 {
        return Err(GetLastError());
    }
    let sid = (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
    let cnt_ptr = if sid.is_null() { null_mut() } else { GetSidSubAuthorityCount(sid) };
    if cnt_ptr.is_null() || *cnt_ptr == 0 {
        return Err(0);
    }
    let il_ptr = GetSidSubAuthority(sid, (*cnt_ptr - 1) as u32);
    if il_ptr.is_null() {
        return Err(0);
    }
    let mut uiaccess = 0u32;
    let mut ulen = 0u32;
    let ui = GetTokenInformation(tok, TokenUIAccess, (&mut uiaccess as *mut u32).cast(), 4, &mut ulen) != 0 && uiaccess != 0;
    Ok((*il_ptr, ui))
}

fn own_uipi() -> Option<(u32, bool)> {
    use windows_sys::Win32::{Security::TOKEN_QUERY, System::Threading::{GetCurrentProcess, OpenProcessToken}};
    static OWN: std::sync::OnceLock<Option<(u32, bool)>> = std::sync::OnceLock::new();
    *OWN.get_or_init(|| unsafe {
        let mut tok: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return None;
        }
        let info = token_uipi(tok).ok();
        CloseHandle(tok);
        info
    })
}

/// True when the foreground process rejects our `TOKEN_QUERY` or sits above our UIPI boundary (higher integrity
/// level or UIAccess at the same integrity level), meaning `SendInput` from this process will be blocked.
pub(in crate::run) unsafe fn fg_blocks_synth(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{ERROR_ACCESS_DENIED, GetLastError},
        Security::TOKEN_QUERY,
        System::Threading::{OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if proc.is_null() {
        return GetLastError() == ERROR_ACCESS_DENIED;
    }
    let mut tok: HANDLE = null_mut();
    let ok = OpenProcessToken(proc, TOKEN_QUERY, &mut tok);
    let err = if ok == 0 { GetLastError() } else { 0 };
    CloseHandle(proc);
    if ok == 0 {
        return err == ERROR_ACCESS_DENIED;
    }
    let fg = token_uipi(tok);
    CloseHandle(tok);
    match (fg, own_uipi()) {
        (Err(e), _) => e == ERROR_ACCESS_DENIED,
        (Ok((fg_il, fg_ui)), Some((my_il, my_ui))) => uipi_blocks_send_input(my_il, my_ui, fg_il, fg_ui),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    /// Debug builds stop at a misaligned read; whether a byte buffer was one depended on the stack.
    #[test]
    fn our_own_token_is_read() {
        let (level, _) = super::own_uipi().expect("our own token");
        assert!(level >= 0x1000, "{level:#x}"); // SECURITY_MANDATORY_LOW_RID, the least a test can run with
    }
}
