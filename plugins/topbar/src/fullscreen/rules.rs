//! When a fullscreen window counts as left, with no Windows call.

const FRONT_STABLE_MS: u64 = 200;

/// A full screen window that is minimized or hidden while another program's window holds the front has been left (Win key,
/// Win+D, the game stepped aside): no game mode switch looks like that, so the bar need not wait out the settling time.
/// `stable_ms` is how long that other window has held the front.
pub(crate) fn left_for_real(minimized: bool, other_program_in_front: bool, stable_ms: u64) -> bool {
    minimized && other_program_in_front && stable_ms >= FRONT_STABLE_MS
}

/// Telegram Desktop's fullscreen media viewer closes by hiding its window and giving the front back to the chat window of
/// the same process (#2003): the viewer still exists and the foreground window is no other program, so neither the "gone"
/// nor the "another program" rule fires and the bar waited out the whole settling time. A hidden fullscreen window with a
/// shown, not minimized, not fullscreen window of its own program in front is the user back in that app: no wait. A game
/// switching modes keeps its window shown, or brings up a fullscreen window of its own.
pub(crate) fn back_to_own_window(hidden: bool, same_process: bool, fg_shown: bool, fg_minimized: bool, fg_fullscreen: bool) -> bool {
    hidden && same_process && fg_shown && !fg_minimized && !fg_fullscreen
}

/// Foreground-window facts that can change when a window enters or leaves fullscreen without a new foreground handle
/// (Alt+Enter switches `WS_POPUP`/rect, a display-mode change moves the monitor rect).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct FgSample {
    pub(crate) fg: isize,
    pub(crate) style: u32,
    pub(crate) rect: [i32; 4],
    pub(crate) monitor: [i32; 4],
}

/// Whether the foreground window changed enough to ask the kernel for exclusive display ownership again.
pub(crate) fn fg_needs_exclusive_sample(prev: Option<FgSample>, cur: FgSample) -> bool {
    prev != Some(cur)
}

/// Shell hook notifications that can signal a fullscreen transition without changing the foreground window (#3148):
/// HSHELL_WINDOWACTIVATED (4), HSHELL_RUDEAPPACTIVATED (0x8004), or HSHELL_WINDOWDESTROYED (2) for the tracked window.
pub(crate) fn shell_hook_checks_fullscreen(wp: usize, w: isize, fs_wnd: isize) -> bool {
    matches!(wp, 4 | 0x8004) || (wp == 2 && w != 0 && w == fs_wnd)
}

/// DWMWA_CLOAKED flag set by the Windows shell when a window lives on another virtual desktop.
pub(crate) const DWM_CLOAKED_SHELL: u32 = 2;

/// A fullscreen window cloaked by the shell has moved off the active virtual desktop (#3990):
/// a display-mode switch never sets DWM_CLOAKED_SHELL, so the bar can return without waiting out the settling window.
pub(crate) fn cloaked_on_other_desktop(cloaked: u32) -> bool {
    cloaked & DWM_CLOAKED_SHELL != 0
}

/// WinEvent notifications that require a fullscreen re-check for the tracked fullscreen window (#3990):
/// EVENT_OBJECT_CLOAKED (0x8017) fires as soon as Windows cloaks a fullscreen window on a virtual desktop switch.
pub(crate) fn win_event_checks_fullscreen(ev: u32, w: isize, fs_wnd: isize) -> bool {
    ev == 0x8017 && w != 0 && w == fs_wnd
}

/// Keep the 250 ms watch running while auto-hide, dock, desktop-hide, active fullscreen, or exit-settling needs it.
pub(crate) fn needs_fs_poll(autohide: bool, dock: bool, desk_hide: bool, fullscreen: bool, fs_off_pending: bool) -> bool {
    autohide || dock || desk_hide || fullscreen || fs_off_pending
}

/// Start brings the bar over a fullscreen game, and a menu opened from that bar keeps it: Start closes as the menu takes its
/// place, and hiding the bar then closed the menu at once, so a game could not be closed from its button. A menu on another
/// monitor's bar does not bring the main bar over the game.
pub(crate) fn flyout_holds_bar(open: Option<crate::fly::Kind>, on_bar_monitor: bool) -> bool {
    open == Some(crate::fly::Kind::Start) || (open == Some(crate::fly::Kind::Menu) && on_bar_monitor)
}

/// Which bars a flyout change raises: the main bar when the flyout holds it (Start, or a menu of its own bar), and
/// every secondary bar while Start or a menu is open (a menu may sit on a secondary bar).
pub(crate) fn raise_bars_for(open: Option<crate::fly::Kind>, on_bar_monitor: bool) -> (bool, bool) {
    let secondary = matches!(open, Some(crate::fly::Kind::Start) | Some(crate::fly::Kind::Menu));
    (flyout_holds_bar(open, on_bar_monitor), secondary)
}

#[cfg(test)]
mod tests {
    use super::{FgSample, cloaked_on_other_desktop, fg_needs_exclusive_sample, flyout_holds_bar, needs_fs_poll, raise_bars_for, shell_hook_checks_fullscreen, win_event_checks_fullscreen};
    use crate::fly::Kind;

    #[test]
    fn exclusive_sample_follows_foreground_style_rect_and_monitor_changes() {
        let base = FgSample { fg: 10, style: 0x00CF_0000, rect: [100, 100, 900, 700], monitor: [0, 0, 1920, 1080] };
        assert!(!fg_needs_exclusive_sample(Some(base), base)); // idle desktop: no kernel sample
        assert!(fg_needs_exclusive_sample(None, base));
        assert!(fg_needs_exclusive_sample(Some(base), FgSample { fg: 20, ..base })); // another foreground window
        assert!(fg_needs_exclusive_sample(Some(base), FgSample { style: 0x9400_0000, ..base })); // Alt+Enter: WS_POPUP
        assert!(fg_needs_exclusive_sample(Some(base), FgSample { rect: [0, 0, 1920, 1080], ..base })); // same HWND resized
        assert!(fg_needs_exclusive_sample(Some(base), FgSample { monitor: [0, 0, 2560, 1440], ..base })); // display mode
    }

    #[test]
    fn a_button_menu_keeps_the_bar_over_a_fullscreen_game() {
        assert!(flyout_holds_bar(Some(Kind::Start), true));
        assert!(flyout_holds_bar(Some(Kind::Start), false));
        assert!(flyout_holds_bar(Some(Kind::Menu), true));
        assert!(!flyout_holds_bar(Some(Kind::Menu), false)); // another monitor's bar: the game keeps this one
        assert!(!flyout_holds_bar(Some(Kind::Cal), true));
        assert!(!flyout_holds_bar(None, true));
    }

    #[test]
    fn a_menu_raises_its_bar_when_it_replaces_start() {
        assert_eq!(raise_bars_for(Some(Kind::Menu), true), (true, true));
        assert_eq!(raise_bars_for(Some(Kind::Menu), false), (false, true)); // raise only the secondary bar, not the game's main bar
        assert_eq!(raise_bars_for(Some(Kind::Start), false), (true, true));
        assert_eq!(raise_bars_for(Some(Kind::Cal), true), (false, false));
        assert_eq!(raise_bars_for(None, true), (false, false));
    }

    #[test]
    fn shell_hook_triggers_fullscreen_check_on_activation_and_tracked_destroy() {
        assert!(shell_hook_checks_fullscreen(4, 100, 0));
        assert!(shell_hook_checks_fullscreen(0x8004, 100, 0));
        assert!(shell_hook_checks_fullscreen(2, 100, 100));
        assert!(!shell_hook_checks_fullscreen(2, 200, 100));
        assert!(!shell_hook_checks_fullscreen(2, 0, 0));
        assert!(!shell_hook_checks_fullscreen(0x8006, 100, 100));
    }

    #[test]
    fn fs_poll_stays_active_while_fullscreen_even_without_autohide() {
        assert!(needs_fs_poll(false, false, false, true, false));
        assert!(needs_fs_poll(false, false, false, false, true));
        assert!(needs_fs_poll(true, false, false, false, false));
        assert!(!needs_fs_poll(false, false, false, false, false));
    }

    #[test]
    fn shell_cloak_exits_fullscreen_without_waiting() {
        assert!(!cloaked_on_other_desktop(0));
        assert!(!cloaked_on_other_desktop(1)); // DWM_CLOAKED_APP
        assert!(cloaked_on_other_desktop(2));  // DWM_CLOAKED_SHELL
        assert!(!cloaked_on_other_desktop(4)); // DWM_CLOAKED_INHERITED
        assert!(cloaked_on_other_desktop(1 | 2));
        assert!(cloaked_on_other_desktop(2 | 4));
    }

    #[test]
    fn win_event_triggers_fullscreen_check_on_tracked_cloak() {
        assert!(win_event_checks_fullscreen(0x8017, 100, 100));
        assert!(!win_event_checks_fullscreen(0x8017, 200, 100));
        assert!(!win_event_checks_fullscreen(0x8017, 0, 0));
        assert!(!win_event_checks_fullscreen(0x8018, 100, 100));
        assert!(!win_event_checks_fullscreen(0x8003, 100, 100));
    }
}
