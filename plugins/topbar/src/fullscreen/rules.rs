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
