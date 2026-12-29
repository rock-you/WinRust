//! Coalesced Ctrl+wheel zoom for folder windows (#3611): accumulates rapid wheel notches into a single
//! frame-paced view transition and debounces `folders.txt` persistence until the zoom burst settles.

use crate::*;
use super::view::{set_thumb_size_opt, set_thumbs_opt, wheel_steps};
use std::cell::{Cell, RefCell};

pub(crate) const ZOOM_TIMER: usize = 19;
pub(crate) const ZOOM_SAVE_TIMER: usize = 20;
const SAVE_DEBOUNCE_MS: u32 = 250;

/// Pure zoom state machine: level `-1` = Details, `0..THUMB_SIZES.len()` = index into `THUMB_SIZES`.
#[derive(Default)]
struct ZoomState {
    rest: i32,
    pending: Option<i32>,
    save: Option<(PathBuf, (bool, i32))>,
}

impl ZoomState {
    fn step(&mut self, current_level: i32, delta: i32) -> Option<i32> {
        let (steps, rest) = wheel_steps(self.rest, delta);
        self.rest = rest;
        if steps == 0 { return None; }
        let base = self.pending.unwrap_or(current_level);
        let last = THUMB_SIZES.len() as i32 - 1;
        let next = (base + steps).clamp(-1, last);
        if next == base { return None; }
        self.pending = Some(next);
        Some(next)
    }

    fn take_pending(&mut self) -> Option<i32> { self.pending.take() }

    fn clear_pending(&mut self) {
        self.rest = 0;
        self.pending = None;
    }
}

thread_local! {
    static STATE: RefCell<ZoomState> = RefCell::new(ZoomState::default());
    static TARGET_HWND: Cell<isize> = const { Cell::new(0) };
}

fn current_level() -> i32 {
    let on = ST.with_borrow(|st| st.thumbs);
    let last = THUMB_SIZES.len() as i32 - 1;
    if on && !viewmode::list() {
        THUMB_SIZES.iter().position(|&s| thumb_px_for(s) >= thumb()).map_or(last, |i| i as i32)
    } else {
        -1
    }
}

/// Handles a Ctrl+wheel event on a folder window by coalescing rapid notches onto a single frame-paced commit.
pub(crate) fn on_wheel(h: HWND, delta: i32) {
    ui::smooth_scroll::cancel_all();
    let cur = current_level();
    let changed = STATE.with_borrow_mut(|z| z.step(cur, delta));
    if changed.is_none() { return; }
    TARGET_HWND.set(h as isize);
    if !h.is_null() {
        unsafe { winrust_common::frames::next(h, ZOOM_TIMER); }
    } else {
        commit_zoom(h);
    }
}

/// `ZOOM_TIMER`: applies the latest accumulated zoom target once per frame and schedules debounced preference save.
pub(crate) fn commit_zoom(h: HWND) {
    if !h.is_null() { unsafe { KillTimer(h, ZOOM_TIMER); } }
    let Some(target) = STATE.with_borrow_mut(ZoomState::take_pending) else { return };
    if target == current_level() { return; }
    ui::smooth_scroll::cancel_all();
    let save_dir = (!ui::searching() && !in_zip()).then(cur_dir);
    let target_view = if target < 0 { (false, view_size()) } else { (true, THUMB_SIZES[target as usize]) };
    // Update the in-memory folder cache BEFORE relisting so This PC (`load` -> `for_dir`) never reverts the zoom.
    if let Some(ref dir) = save_dir {
        folders::remember_view_memory(dir, target_view);
    }
    if target < 0 {
        set_thumbs_opt(h, false, false);
    } else {
        set_thumb_size_opt(h, THUMB_SIZES[target as usize], false);
    }
    if let Some(dir) = save_dir {
        let view = viewmode::current_view();
        STATE.with_borrow_mut(|z| z.save = Some((dir, view)));
        if h.is_null() || unsafe { SetTimer(h, ZOOM_SAVE_TIMER, SAVE_DEBOUNCE_MS, None) } == 0 {
            flush_zoom_save(h);
        }
    }
}

/// `ZOOM_SAVE_TIMER` (and navigation / destroy): persists the settled folder view once after a zoom burst ends.
pub(crate) fn flush_zoom_save(h: HWND) {
    if !h.is_null() { unsafe { KillTimer(h, ZOOM_SAVE_TIMER); } }
    if let Some((dir, view)) = STATE.with_borrow_mut(|z| z.save.take()) {
        folders::remember_view(h, &dir, view);
    }
}

/// Cancels any queued zoom transition (e.g. on explicit view-menu selection or folder change) and flushes pending saves.
pub(crate) fn cancel_pending(h: HWND) {
    if !h.is_null() { unsafe { KillTimer(h, ZOOM_TIMER); } }
    STATE.with_borrow_mut(ZoomState::clear_pending);
    flush_zoom_save(h);
}

/// Discards a debounced per-folder zoom save without writing it (used before "Apply to all folders" clears overrides).
pub(crate) fn discard_pending_save(h: HWND) {
    if !h.is_null() { unsafe { KillTimer(h, ZOOM_TIMER); KillTimer(h, ZOOM_SAVE_TIMER); } }
    STATE.with_borrow_mut(|z| { z.clear_pending(); z.save = None; });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_rapid_notches_reversals_partial_deltas_and_clamps() {
        let mut z = ZoomState::default();
        // Partial touchpad deltas accumulate until reaching a full notch (120).
        assert_eq!(z.step(2, 60), None);
        assert_eq!(z.step(2, 60), Some(3));
        // Rapid burst in one frame coalesces into a single final target.
        assert_eq!(z.step(2, 120), Some(4));
        assert_eq!(z.step(2, 120), Some(5));
        assert_eq!(z.step(2, 120), Some(6));
        // Direction reversal steps back from the pending target cleanly.
        assert_eq!(z.step(2, -240), Some(4));
        assert_eq!(z.take_pending(), Some(4));
        assert_eq!(z.take_pending(), None);

        // Clamping at Details (-1) and Extra Large (last) does not overflow or emit no-ops.
        let last = THUMB_SIZES.len() as i32 - 1;
        assert_eq!(z.step(0, -120), Some(-1));
        assert_eq!(z.step(0, -120), None);
        assert_eq!(z.take_pending(), Some(-1));
        assert_eq!(z.step(last - 1, 120), Some(last));
        assert_eq!(z.step(last - 1, 120), None);
        assert_eq!(z.take_pending(), Some(last));
    }
}
