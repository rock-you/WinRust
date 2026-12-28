//! topbar: Dynamic Island click-through toggling and sound-output switching.

use super::*;

/// Clicks go through the island (on) or reach it (off).
pub(super) unsafe fn set_through(h: HWND, on: bool) {
    if ST.with_borrow_mut(|s| std::mem::replace(&mut s.through, on)) != on {
        screens::each(h, |h, _| {
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            SetWindowLongW(h, GWL_EXSTYLE, (if on { ex | WS_EX_TRANSPARENT } else { ex & !WS_EX_TRANSPARENT }) as i32);
        });
    }
}

/// The sound goes to the next output in the list (with two of them: to the other one).
pub(super) fn next_output() {
    let d = winrust_common::audio::devices(false);
    if d.len() > 1 {
        let cur = d.iter().position(|x| x.default).unwrap_or(0);
        winrust_common::audio::set_default(&d[(cur + 1) % d.len()].id);
    }
}
