//! topbar: getting out of the way of full screen windows.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

thread_local! {
    pub(super) static AUTOHIDE: Cell<autohide::AutoHideState> = const { Cell::new(autohide::AutoHideState::new()) }; // primary bar auto-hide countdown state
    pub(super) static FS_OFF: Cell<u64> = const { Cell::new(0) }; // when a fullscreen window was last missing, ms (0 = it is there)
    pub(super) static FS_POLL: Cell<bool> = const { Cell::new(true) }; // timer 3 runs (set in main)
    pub(super) static BAR_REVEAL: Cell<bool> = const { Cell::new(false) }; // explicit taskbar reveal shortcut hold (#2950)
    static FS_MON: RefCell<Vec<[i32; 4]>> = const { RefCell::new(Vec::new()) }; // the monitors FS_WND was full screen on (a spanning window fills several); empty once seen in front as an ordinary window
    static FS_FRONT: Cell<(isize, u64)> = const { Cell::new((0, 0)) }; // the window that holds the front and since when, ms
}


mod autohide;
mod detect;
mod dock;
mod exclusive;
mod rules;
mod shrunk;

pub(crate) use autohide::{AutoHideState, KeepOpen, classic_menu_on, keep_bar_awake, on_monitor, pointer_over_secondary_popup, primary_keep_open, primary_over_edge, should_dismiss_tray_flyout, step_primary_autohide, tray_in_use};
pub(crate) use detect::{covers_own_monitor, desktop_class, fullscreen_now, fullscreen_monitors, bare, covers_monitor, is_desktop_class};
pub(crate) use shrunk::was_fullscreen;
pub(crate) use exclusive::{cached_exclusive_ownership, effective_quns, exclusive_fullscreen, exclusive_ownership, quns_exclusive_fullscreen, quns_fullscreen, quns_is_exclusive_fullscreen, sample_exclusive_on_fg, should_query_kernel_ownership};
#[cfg(test)]
pub(crate) use detect::keeps_fullscreen;
pub(crate) use rules::{flyout_holds_bar, needs_fs_poll, raise_bars_for, shell_hook_checks_fullscreen, win_event_checks_fullscreen};
#[cfg(test)]
pub(crate) use rules::{back_to_own_window, left_for_real};
#[cfg(test)]
pub(crate) use exclusive::quns_is_fullscreen;
pub(crate) use dock::{bar_revealed, clear_bar_reveal, front_covers, fs_update, hide_delay, keep_in_place, toggle_bar_reveal};
#[cfg(test)]
pub(crate) use dock::{in_the_way, hide_for_fullscreen};

#[cfg(test)]
mod quns_tests {
    use super::{quns_is_exclusive_fullscreen, quns_is_fullscreen};

    #[test]
    fn matches_fullscreen_and_presentation_states() {
        assert!(!quns_is_fullscreen(1)); // QUNS_NOT_PRESENT
        assert!(quns_is_fullscreen(2));  // QUNS_BUSY
        assert!(quns_is_fullscreen(3));  // QUNS_RUNNING_D3D_FULL_SCREEN
        assert!(quns_is_fullscreen(4));  // QUNS_PRESENTATION_MODE
        assert!(!quns_is_fullscreen(5)); // QUNS_ACCEPTS_NOTIFICATIONS
        assert!(!quns_is_fullscreen(6)); // QUNS_QUIET_TIME
        assert!(!quns_is_fullscreen(7)); // QUNS_APP
    }

    #[test]
    fn exclusive_quns_excludes_borderless_busy_and_desktop_states() {
        assert!(!quns_is_exclusive_fullscreen(0)); // unknown
        assert!(!quns_is_exclusive_fullscreen(1)); // QUNS_NOT_PRESENT
        assert!(!quns_is_exclusive_fullscreen(2)); // QUNS_BUSY (borderless windowed game / video)
        assert!(quns_is_exclusive_fullscreen(3));  // QUNS_RUNNING_D3D_FULL_SCREEN
        assert!(quns_is_exclusive_fullscreen(4));  // QUNS_PRESENTATION_MODE
        assert!(!quns_is_exclusive_fullscreen(5)); // QUNS_ACCEPTS_NOTIFICATIONS
        assert!(!quns_is_exclusive_fullscreen(6)); // QUNS_QUIET_TIME
        assert!(!quns_is_exclusive_fullscreen(7)); // QUNS_APP
    }
}
