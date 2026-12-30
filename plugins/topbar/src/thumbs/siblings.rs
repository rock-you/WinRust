//! Preview window-to-button pairing, split-mode sibling runs, and initial selection helpers.

use super::*;

pub(super) fn single_button_pairs(btn: i32) -> Vec<(HWND, i32)> {
    if btn <= 0 {
        return Vec::new();
    }
    BTNS.with_borrow(|b| {
        b.get(btn as usize)
            .map(|item| item.wins.iter().copied().map(|w| (w, btn)).collect())
            .unwrap_or_default()
    })
}

pub(super) fn pair_with_button(wins: Vec<HWND>, btn: i32) -> Vec<(HWND, i32)> {
    wins.into_iter().map(|w| (w, btn)).collect()
}

/// Filters live windows while keeping each window paired with its taskbar button and sorted in seen order.
pub(super) fn prepare_preview_pairs(mut pairs: Vec<(HWND, i32)>, is_alive: impl Fn(HWND) -> bool) -> Vec<(HWND, i32)> {
    pairs.retain(|&(w, _)| is_alive(w));
    crate::buttons::in_seen_order_pairs(&mut pairs);
    pairs
}

/// Whether `hot` is still a button the open preview stands for: its own button or any button in its
/// split-mode sibling run.
pub(super) fn holds_hot(btns: &[i32], pv_btn: i32, hot: i32) -> bool {
    hot != NONE && (hot == pv_btn || btns.contains(&hot))
}

/// Initial highlighted card on open: only pre-highlight in multi-button split runs where multiple buttons
/// share the popup; classic single-button previews start with no card highlighted until hovered.
pub(super) fn initial_preview_sel(btns: &[i32], hovered_btn: i32) -> Option<usize> {
    if btns.iter().any(|&b| b != hovered_btn) {
        btns.iter().position(|&b| b == hovered_btn)
    } else {
        None
    }
}

/// The windows of app button `btn`'s run of adjacent same-program buttons, each paired with its button. The run
/// ends at any other program's button, an idle pin included, so neighbours only. `bar_mon` keeps only
/// the windows of that bar's monitor.
pub(super) unsafe fn sibling_group(btn: i32, bar_mon: Option<HWND>) -> Vec<(HWND, i32)> {
    if btn <= 0 {
        return Vec::new();
    }
    let target_mon = bar_mon.map(|bar| MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST));
    let on_mon = |w: HWND| target_mon.is_none_or(|mon| MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) == mon);
    let btn_wins: Vec<Vec<HWND>> = BTNS.with_borrow(|b| b.iter().map(|item| item.wins.clone()).collect());
    let id = |i: usize| -> Option<String> {
        let w = btn_wins.get(i)?.first().copied()?;
        group_key(&exe_of(w), &win_meta(w).0)
    };
    let idx = btn as usize;
    let Some(my) = id(idx) else {
        return btn_wins.get(idx)
            .map(|wins| wins.iter().copied().filter(|&w| on_mon(w)).map(|w| (w, btn)).collect())
            .unwrap_or_default();
    };
    let (mut lo, mut hi) = (idx, idx);
    while lo > 1 && id(lo - 1).as_deref() == Some(my.as_str()) { lo -= 1; }
    while hi + 1 < btn_wins.len() && id(hi + 1).as_deref() == Some(my.as_str()) { hi += 1; }
    let mut pairs = Vec::new();
    for i in lo..=hi {
        for &w in &btn_wins[i] {
            if on_mon(w) { pairs.push((w, i as i32)); }
        }
    }
    pairs
}