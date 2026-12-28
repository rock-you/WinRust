//! topbar flyouts: a click on the bar while a panel is open over a fullscreen game.
//!
//! A press on the bar takes the activation from Start. Start then closed, the bar hid for the game, and only after that
//! came the click itself, to a bar that was gone: no menu of a button ever opened. Without a game the bar stays, so the
//! click arrives all the same.

use super::*;

/// The press and the release of one click, and the foreground events that arrive after them.
const SETTLE_MS: u64 = 500;

thread_local! { static PRESSED: Cell<u64> = const { Cell::new(0) }; } // when a press on something of ours was last seen

/// Whether a panel that lost the focus stays: only over a fullscreen game, and only for a click on the bar or the panel.
fn stays(game: bool, pressed_now: bool, since_press: u64) -> bool {
    game && (pressed_now || since_press < SETTLE_MS)
}

/// The last fullscreen window is still there, whoever has the focus at this moment.
unsafe fn game_behind() -> bool {
    let w = crate::FS_WND.get() as HWND;
    !w.is_null() && IsWindow(w) != 0 && IsWindowVisible(w) != 0 && IsIconic(w) == 0 && crate::fullscreen::covers_own_monitor(w)
}

unsafe fn pressed_on_ours(panel: HWND) -> bool {
    if ![VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|&b| GetAsyncKeyState(b as i32) < 0) {
        return false;
    }
    // real pixels, as `point_in_window` compares them
    let ctx = windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _);
    let mut pt: POINT = zeroed();
    let got = GetCursorPos(&mut pt) != 0;
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(ctx);
    got && (wnd::point_in_window(panel, pt) || wnd::point_in_any_bar(pt))
}

/// `panel` lost the focus: true when it stays open. A click outside it closes it from then on, as it has no focus to lose.
pub(super) unsafe fn holds(panel: HWND) -> bool {
    let now = now_ms();
    let pressed = pressed_on_ours(panel);
    if pressed { PRESSED.set(now); }
    let hold = stays(game_behind(), pressed, now.saturating_sub(PRESSED.get()));
    if hold { unfocused_watch(); }
    hold
}

#[test]
fn a_panel_stays_only_for_a_click_of_ours_over_a_game() {
    assert!(stays(true, true, 0)); // the press
    assert!(stays(true, false, 120)); // its release, or the late foreground event
    assert!(!stays(true, false, SETTLE_MS)); // Alt+Tab, a click in the game
    assert!(!stays(false, true, 0)); // no game: the focus rules as before
}
