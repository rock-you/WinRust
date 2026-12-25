//! Pure shortcut-table matchers for the low-level keyboard hook.

use super::*;

/// The modifiers Windows holds around the F22 it injects for a three-finger tap set to "Search": exactly Win+Ctrl+Shift.
pub(super) fn touchpad_search_tap(win: bool, ctrl: bool, shift: bool, alt: bool) -> bool {
    win && ctrl && shift && !alt
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShellHook { Files, Desktop, Settings, Terminal }

pub(super) fn match_shell_hook(table: &i18n::shortcuts::Table, cur: u32, vk: u32) -> Option<ShellHook> {
    [
        (Action::ShellOpenFiles, ShellHook::Files),
        (Action::ShellShowDesktop, ShellHook::Desktop),
        (Action::ShellOpenSettings, ShellHook::Settings),
        (Action::ShellOpenTerminal, ShellHook::Terminal),
    ]
    .into_iter()
    .find_map(|(act, hook)| table[act as usize].matches(cur, vk).then_some(hook))
}

/// Default Win+E belongs to WinRust only while its file manager replaces Explorer. Otherwise leave the key
/// to Windows or to another file manager's integration (e.g. Arke, #1070); a user's own remap is still ours.
pub(super) fn owns_shell_hook(act: ShellHook, files_default: bool, has_file_manager: bool) -> bool {
    act != ShellHook::Files || !files_default || has_file_manager
}

pub(super) fn match_window_mgmt_hook(table: &i18n::shortcuts::Table, cur: u32, vk: u32, explorer_up: bool) -> Option<(u32, usize, isize)> {
    use i18n::shortcuts::Action;
    for (act, msg, wp, lp) in [
        (Action::BarSnapLeft, WIN_ARROW, 0, 0),
        (Action::BarSnapRight, WIN_ARROW, 1, 0),
        (Action::BarSnapUp, WIN_ARROW, 2, 0),
        (Action::BarSnapDown, WIN_ARROW, 3, 0),
        (Action::BarMoveLeftMonitor, WIN_ARROW, 0, 1),
        (Action::BarMoveRightMonitor, WIN_ARROW, 1, 1),
        (Action::BarMinimizeAll, WIN_MIN, 0, 0),
        (Action::BarRestoreAll, WIN_MIN, 1, 0),
        (Action::BarMinimizeOthers, WIN_MIN, 2, 0),
    ] {
        let configured = table[act as usize];
        if (!explorer_up || configured != act.default()) && configured.matches(cur, vk) {
            return Some((msg, wp, lp));
        }
    }
    None
}

pub(super) fn matches_win_q_fallback(table: &i18n::shortcuts::Table, cur: u32, vk: u32) -> bool {
    use i18n::shortcuts::{self as sc, Action};
    vk == 0x51
        && cur == sc::MOD_WIN
        && table[Action::SearchWinS as usize] == Action::SearchWinS.default()
        && !sc::ALL.iter().any(|&a| a.global() && table[a as usize].matches(sc::MOD_WIN, 0x51))
}

pub(super) fn matches_emoji_hook(table: &i18n::shortcuts::Table, cur: u32, vk: u32, explorer_up: bool) -> bool {
    use i18n::shortcuts::{self as sc, Action};
    let configured = table[Action::BarEmoji as usize];
    let is_default = configured == Action::BarEmoji.default();
    if (!explorer_up || !is_default) && configured.matches(cur, vk) {
        return true;
    }
    !explorer_up
        && is_default
        && cur == sc::MOD_WIN
        && vk == VK_OEM_1 as u32
        && !sc::ALL.iter().any(|&a| a.global() && table[a as usize].matches(sc::MOD_WIN, VK_OEM_1 as u32))
}

/// Whether this event is a new press of a Win+key shortcut, not the auto-repeat of the key in `held`.
pub(super) fn first_press(held: &AtomicU32, vk: u32, down: bool) -> bool {
    down && held.swap(vk, Relaxed) != vk
}

/// The key in `WIN_HELD` after this event. Pressing Win clears it too: a release on the UAC or lock screen never gets here.
pub(super) fn held_after(held: u32, vk: u32, down: bool) -> u32 {
    let win = matches!(vk as u16, VK_LWIN | VK_RWIN);
    let over = if down { win } else { held == vk };
    if over { 0 } else { held }
}

#[test]
fn a_held_win_shortcut_acts_once_per_press() {
    const WIN: u32 = VK_LWIN as u32;
    let presses = |keys: &[(u32, bool)]| {
        let held = AtomicU32::new(0);
        keys.iter().filter(|&&(vk, down)| {
            held.store(held_after(held.load(Relaxed), vk, down), Relaxed);
            vk != WIN && first_press(&held, vk, down)
        }).count()
    };
    let (win, one, one_up, two) = ((WIN, true), (0x31, true), (0x31, false), (0x32, true));
    assert_eq!(presses(&[win, one, one, one, one_up]), 1, "auto-repeat");
    assert_eq!(presses(&[win, one, one_up, one, one_up]), 2, "pressed twice while Win stays down");
    assert_eq!(presses(&[win, one, two, two]), 2, "another key");
    // UAC or the lock screen took the releases: the next Win press starts over
    assert_eq!(presses(&[win, one, win, one]), 2, "a lost release");
}
