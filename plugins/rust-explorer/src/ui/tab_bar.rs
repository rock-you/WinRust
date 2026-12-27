//! Tab strip overflow layout, scroll state, hit/gap helpers and active-tab reveal (#3461).
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;

/// DPI-scaled pixel metrics for the top tab strip.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TabMetrics {
    pub(crate) top: i32, pub(crate) bottom: i32, pub(crate) pad: i32, pub(crate) gap: i32,
    pub(crate) min_w: i32, pub(crate) max_w: i32, pub(crate) close_w_min: i32, pub(crate) close_fit: i32,
    pub(crate) close_l: i32, pub(crate) close_r: i32, pub(crate) close_half_h: i32,
    pub(crate) plus_w: i32, pub(crate) nav_w: i32, pub(crate) btn_inset_y: i32, pub(crate) reserve_w: i32,
}

impl TabMetrics {
    pub(crate) fn current() -> Self {
        Self {
            top: sc(8), bottom: sc(36), pad: sc(12), gap: sc(4), min_w: sc(44), max_w: sc(220),
            close_w_min: sc(72), close_fit: sc(32), close_l: sc(26), close_r: sc(6), close_half_h: sc(10),
            plus_w: sc(26), nav_w: sc(24), btn_inset_y: sc(2), reserve_w: sc(36),
        }
    }
}

/// Laid-out tab strip. `tabs` and `close` keep real tab indices (`0..n`); off-screen tabs have empty rects.
pub(crate) struct TabStrip {
    pub(crate) tabs: Vec<RECT>, pub(crate) close: Vec<RECT>, pub(crate) prev: RECT, pub(crate) next: RECT,
    pub(crate) plus: RECT, pub(crate) first: usize, pub(crate) visible: usize,
}

#[derive(Clone, Copy)]
struct StripGeom { prev: RECT, next: RECT, plus: RECT, track_l: i32, tw: i32, visible: usize, overflow: bool }

fn strip_geometry(cw: i32, n: usize, m: TabMetrics) -> StripGeom {
    let empty = rc(0, 0, 0, 0);
    let (btn_t, btn_b) = (m.top + m.btn_inset_y, m.bottom - m.btn_inset_y);
    if cw <= 0 {
        return StripGeom { prev: empty, next: empty, plus: empty, track_l: 0, tw: 0, visible: 0, overflow: false };
    }
    if n == 0 {
        let pl = m.pad.min((cw - m.plus_w).max(0));
        let pr = (pl + m.plus_w).min(cw);
        return StripGeom { prev: empty, next: empty, plus: rc(pl, btn_t, pr, btn_b), track_l: pl, tw: 0, visible: 0, overflow: false };
    }
    // Normal geometry when all tabs and '+' fit within the right margin.
    let tw = ((cw - m.pad * 2 - m.reserve_w) / n as i32 - m.gap).clamp(m.min_w, m.max_w);
    let px = m.pad + n as i32 * (tw + m.gap);
    if px + m.plus_w <= cw - m.pad {
        return StripGeom { prev: empty, next: empty, plus: rc(px, btn_t, px + m.plus_w, btn_b), track_l: m.pad, tw, visible: n, overflow: false };
    }
    if n == 1 {
        let pad = m.pad.min(((cw - m.plus_w - m.gap - m.min_w) / 2).max(0));
        let pr = (cw - pad).max(0);
        let pl = (pr - m.plus_w).max(0);
        let track_w = (pl - m.gap - pad).max(0);
        return StripGeom { prev: empty, next: empty, plus: rc(pl, btn_t, pr, btn_b), track_l: pad, tw: track_w, visible: usize::from(track_w > 0), overflow: false };
    }
    // Overflow mode: [<] [visible tabs...] [>] [+], with '+' always inside [0, cw] and disjoint.
    let min_chrome = 2 * m.nav_w + m.plus_w + 3 * m.gap + m.min_w;
    let pad = m.pad.min(((cw - min_chrome) / 2).max(0));
    let pr = (cw - pad).max(0);
    let pl = (pr - m.plus_w).max(0);
    let plus = rc(pl, btn_t, pr, btn_b);
    let (next_r, prev_l) = (pl - m.gap, pad);
    let (next_l, prev_r) = (next_r - m.nav_w, prev_l + m.nav_w);
    let track_l = prev_r + m.gap;
    let track_w = next_l - m.gap - track_l;
    if track_w > 0 {
        let (prev, next) = (rc(prev_l, btn_t, prev_r, btn_b), rc(next_l, btn_t, next_r, btn_b));
        let visible = if track_w >= m.min_w { (((track_w + m.gap) / (m.min_w + m.gap)) as usize).clamp(1, n - 1) } else { 1 };
        let tw = if track_w >= m.min_w { ((track_w + m.gap) / visible as i32 - m.gap).clamp(m.min_w, m.max_w) } else { track_w };
        return StripGeom { prev, next, plus, track_l, tw, visible, overflow: true };
    }
    let track_w = (pl - m.gap).max(0);
    StripGeom { prev: empty, next: empty, plus, track_l: 0, tw: track_w, visible: usize::from(track_w > 0), overflow: true }
}

fn close_rect(t: RECT, tw: i32, is_active: bool, m: TabMetrics) -> RECT {
    // A tab too narrow for a name beside the cross has one only while it is the active one, as in browsers.
    if tw < m.close_fit || (tw < m.close_w_min && !is_active) { return rc(0, 0, 0, 0); }
    let cy = (t.top + t.bottom) / 2;
    rc(t.right - m.close_l, cy - m.close_half_h, t.right - m.close_r, cy + m.close_half_h)
}

/// At the minimum tab width the usual padding consumes the entire space beside the active close button.
pub(crate) fn tab_caption(t: RECT, close: RECT, colored: bool) -> (RECT, bool) {
    let has_close = close.right > close.left;
    let end = if has_close { close.left } else { t.right };
    let compact = has_close && end - t.left < sc(36);
    let dot = colored && !compact && end - t.left >= sc(24);
    let left = t.left + sc(if compact { 2 } else if dot { 26 } else { 14 });
    let right = end - sc(if compact { 1 } else if has_close { 4 } else { 10 });
    (rc(left, t.top, right, t.bottom), dot)
}

fn build_strip(geom: StripGeom, n: usize, active: usize, first: usize, m: TabMetrics) -> TabStrip {
    let empty = rc(0, 0, 0, 0);
    let (mut tabs, mut close) = (vec![empty; n], vec![empty; n]);
    for slot in 0..geom.visible {
        let i = first + slot;
        let l = geom.track_l + slot as i32 * (geom.tw + m.gap);
        let t = rc(l, m.top, l + geom.tw, m.bottom);
        tabs[i] = t;
        close[i] = close_rect(t, geom.tw, i == active, m);
    }
    TabStrip { tabs, close, prev: geom.prev, next: geom.next, plus: geom.plus, first, visible: geom.visible }
}

/// Stateful scroll offset for the tab strip. Follows the active tab when selection, width or DPI changes,
/// while preserving manual scroll from '<', '>' and mouse wheel until the next selection/resize.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TabScrollState {
    first: usize, last_active: usize, last_cw: i32, last_scale: i32, follow_active: bool, wheel_rest: [i32; 2],
}

impl TabScrollState {
    pub(crate) const fn new() -> Self {
        Self { first: 0, last_active: 0, last_cw: 0, last_scale: 0, follow_active: true, wheel_rest: [0; 2] }
    }

    pub(crate) fn resolve(&mut self, cw: i32, n: usize, active: usize, scale_key: i32, m: TabMetrics) -> TabStrip {
        if active != self.last_active || cw != self.last_cw || scale_key != self.last_scale {
            (self.follow_active, self.last_active, self.last_cw, self.last_scale) = (true, active, cw, scale_key);
        }
        let geom = strip_geometry(cw, n, m);
        let max_first = n.saturating_sub(geom.visible);
        let mut first = self.first.min(max_first);
        if !geom.overflow {
            (first, self.follow_active) = (0, true);
        } else if self.follow_active && geom.visible > 0 && active < n {
            if active < first { first = active; }
            else if active >= first + geom.visible { first = active + 1 - geom.visible; }
        }
        self.first = first;
        build_strip(geom, n, active, first, m)
    }

    pub(crate) fn scroll(&mut self, delta: i32, cw: i32, n: usize, active: usize, scale_key: i32, m: TabMetrics) -> bool {
        let strip = self.resolve(cw, n, active, scale_key, m);
        let max_first = n.saturating_sub(strip.visible);
        if max_first == 0 || delta == 0 { return false; }
        let next = (self.first as isize + delta as isize).clamp(0, max_first as isize) as usize;
        if next == self.first { return false; }
        (self.first, self.follow_active) = (next, false);
        true
    }

    pub(crate) fn wheel(&mut self, delta: i32, horizontal: bool, cw: i32, n: usize, active: usize, scale_key: i32, m: TabMetrics) -> bool {
        let axis = usize::from(horizontal);
        let (steps, rest) = crate::wheel_steps(self.wheel_rest[axis], delta);
        self.wheel_rest[axis] = rest;
        if steps == 0 { return false; }
        self.scroll(if horizontal { steps } else { -steps }, cw, n, active, scale_key, m)
    }

    pub(crate) fn reveal_active(&mut self) { self.follow_active = true; }

    pub(crate) fn on_removed(&mut self, i: usize, was_active: bool) {
        if was_active { self.follow_active = true; } else {
            if i < self.first { self.first -= 1; }
            if i < self.last_active { self.last_active -= 1; }
        }
    }

    pub(crate) fn on_moved(&mut self, from: usize, to: usize) {
        self.last_active = crate::navigate::moved_active(self.last_active, from, to);
    }

    pub(crate) fn on_inserted(&mut self, at: usize, activate: bool) {
        if activate { self.follow_active = true; } else {
            if at <= self.first && self.first > 0 { self.first += 1; }
            if at <= self.last_active { self.last_active += 1; }
        }
    }
}

thread_local! { static TAB_SCROLL: RefCell<TabScrollState> = const { RefCell::new(TabScrollState::new()) }; }

pub(crate) fn layout_tabs(cw: i32, n: usize, active: usize) -> TabStrip {
    TAB_SCROLL.with_borrow_mut(|s| s.resolve(cw, n, active, sc(96), TabMetrics::current()))
}

pub(crate) fn scroll_tabs(delta: i32, cw: i32, n: usize, active: usize) -> bool {
    TAB_SCROLL.with_borrow_mut(|s| s.scroll(delta, cw, n, active, sc(96), TabMetrics::current()))
}

pub(crate) fn wheel_tabs(delta: i32, horizontal: bool, cw: i32, n: usize, active: usize) -> bool {
    TAB_SCROLL.with_borrow_mut(|s| s.wheel(delta, horizontal, cw, n, active, sc(96), TabMetrics::current()))
}

/// Ensures the active tab is scrolled into view on the next paint.
pub fn reveal_active_tab() {
    TAB_SCROLL.with_borrow_mut(TabScrollState::reveal_active);
    let tab = ST.with(|c| c.try_borrow().map_or(ptr::null_mut(), |s| s.tab));
    if !tab.is_null() { unsafe { InvalidateRect(tab, ptr::null(), 0); } }
}

pub(crate) fn on_tab_removed(i: usize, was_active: bool) { TAB_SCROLL.with_borrow_mut(|s| s.on_removed(i, was_active)); }
pub(crate) fn on_tab_moved(from: usize, to: usize) { TAB_SCROLL.with_borrow_mut(|s| s.on_moved(from, to)); }
pub(crate) fn on_tab_inserted(at: usize, activate: bool) { TAB_SCROLL.with_borrow_mut(|s| s.on_inserted(at, activate)); }
#[cfg(test)]
pub(crate) fn reset_tab_scroll() { TAB_SCROLL.replace(TabScrollState::new()); }

/// The gap between the visible tabs (first..=first+visible) nearest to client `x`: where a dragged tab lands.
pub(crate) fn tab_gap(tabs: &[RECT], x: i32) -> usize {
    let mut last_vis = None;
    for (i, t) in tabs.iter().enumerate() {
        if t.right <= t.left { continue; }
        if x < (t.left + t.right) / 2 { return i; }
        last_vis = Some(i);
    }
    last_vis.map_or(tabs.len(), |i| i + 1)
}

/// Client x coordinate of the drag-drop insertion halo for tab gap `slot`.
pub(crate) fn tab_gap_x(tabs: &[RECT], slot: usize, fallback: i32, half_gap: i32) -> i32 {
    let (Some(first), Some(last)) = (tabs.iter().position(|t| t.right > t.left), tabs.iter().rposition(|t| t.right > t.left)) else { return fallback };
    if slot <= first { tabs[first].left - half_gap }
    else if slot > last { tabs[last].right + half_gap }
    else { tabs[slot].left - half_gap }
}

/// Whether the screen coordinates in a wheel message's `lParam` rest over the chrome window's tab bar row.
pub unsafe fn over_tab_bar(lp: LPARAM) -> bool {
    let tab = ST.with(|c| c.try_borrow().map_or(ptr::null_mut(), |s| s.tab));
    if tab.is_null() { return false; }
    let mut pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
    if WindowFromPoint(pt) != tab { return false; }
    ScreenToClient(tab, &mut pt);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(tab, &mut cr);
    pt.x >= 0 && pt.x < cr.right && pt.y >= 0 && pt.y < sc(40)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics_96() -> TabMetrics {
        TabMetrics {
            top: 8, bottom: 36, pad: 12, gap: 4, min_w: 44, max_w: 220,
            close_w_min: 72, close_fit: 32, close_l: 26, close_r: 6, close_half_h: 10,
            plus_w: 26, nav_w: 24, btn_inset_y: 2, reserve_w: 36,
        }
    }

    #[test]
    fn issue_3461_width_790_keeps_plus_inside_and_tabs_unclipped() {
        let m = metrics_96();
        let mut s = TabScrollState::new();
        // 15 tabs still fit in normal non-overflow geometry at 790 px / 96 DPI.
        let fit = s.resolve(790, 15, 0, 96, m);
        assert_eq!((fit.first, fit.visible), (0, 15));
        assert_eq!((fit.prev.right, fit.next.right), (0, 0));
        assert_eq!((fit.tabs[0].left, fit.tabs[0].right), (12, 56));
        assert_eq!((fit.tabs[14].left, fit.tabs[14].right), (684, 728));
        assert_eq!((fit.plus.left, fit.plus.right), (732, 758));

        // 16 tabs previously placed '+' at x780..806; now it stays strictly inside and disjoint.
        let ov16 = s.resolve(790, 16, 0, 96, m);
        assert_eq!(ov16.tabs.len(), 16);
        assert_eq!((ov16.first, ov16.visible), (0, 14));
        assert_eq!((ov16.prev.left, ov16.prev.right), (12, 36));
        assert_eq!((ov16.next.left, ov16.next.right), (724, 748));
        assert_eq!((ov16.plus.left, ov16.plus.right), (752, 778));
        assert!(ov16.tabs[13].right < ov16.next.left);
        assert_eq!((ov16.tabs[14].right, ov16.tabs[15].right), (0, 0));

        // 17 and 120 tabs keep the exact same unclipped controls and visible window.
        for n in [17, 30, 120] {
            let ov = s.resolve(790, n, n - 1, 96, m);
            assert_eq!(ov.tabs.len(), n);
            assert_eq!(ov.visible, 14);
            assert_eq!(ov.first, n - 14);
            assert!(ov.plus.left > ov.next.right && ov.plus.right <= 790);
            assert!(ov.tabs[n - 1].right > ov.tabs[n - 1].left && ov.tabs[n - 1].right < ov.next.left);
            assert_eq!(ov.tabs[0].right, 0);
        }
    }

    #[test]
    fn active_tab_becomes_visible_when_selection_changes_or_window_resizes() {
        let m = metrics_96();
        let mut s = TabScrollState::new();
        for active in [0, 15, 19, 0, 14, 13, 19] {
            let strip = s.resolve(790, 20, active, 96, m);
            assert!(strip.first <= active && active < strip.first + strip.visible, "active {active} not in {}..{}", strip.first, strip.first + strip.visible);
            assert!(strip.tabs[active].right > strip.tabs[active].left);
        }
        // Shrinking from wide (no overflow) to narrow keeps active tab 15 visible, then widening exits overflow.
        let wide = s.resolve(900, 16, 15, 96, m);
        assert_eq!((wide.first, wide.visible, wide.prev.right), (0, 16, 0));
        for cw in [790, 400, 150, 84] {
            let narrow = s.resolve(cw, 16, 15, 96, m);
            let right_limit = if narrow.next.right > narrow.next.left { narrow.next.left } else { narrow.plus.left };
            assert!(narrow.tabs[15].right > narrow.tabs[15].left && narrow.tabs[15].right < right_limit, "cw={cw}");
        }
        let wide_again = s.resolve(900, 16, 15, 96, m);
        assert_eq!((wide_again.first, wide_again.visible, wide_again.prev.right), (0, 16, 0));
    }

    #[test]
    fn manual_scroll_buttons_and_wheel_navigate_overflow_without_snapping_back() {
        let m = metrics_96();
        let mut s = TabScrollState::new();
        let start = s.resolve(790, 20, 0, 96, m);
        assert_eq!((start.first, start.visible), (0, 14));
        assert!(!s.scroll(-1, 790, 20, 0, 96, m));
        for expected in 1..=6 {
            assert!(s.scroll(1, 790, 20, 0, 96, m));
            let strip = s.resolve(790, 20, 0, 96, m);
            assert_eq!(strip.first, expected);
            // Subsequent resolve calls (e.g. hover/paint) keep the scrolled position.
            assert_eq!(s.resolve(790, 20, 0, 96, m).first, expected);
        }
        assert!(!s.scroll(1, 790, 20, 0, 96, m)); // reached end
        // Vertical wheel up (+120) scrolls left; fractional deltas accumulate.
        assert!(!s.wheel(60, false, 790, 20, 0, 96, m));
        assert!(s.wheel(60, false, 790, 20, 0, 96, m));
        assert_eq!(s.resolve(790, 20, 0, 96, m).first, 5);
        // Vertical wheel down (-120) scrolls right; horizontal wheel left (-120) scrolls left.
        assert!(s.wheel(-120, false, 790, 20, 0, 96, m));
        assert_eq!(s.resolve(790, 20, 0, 96, m).first, 6);
        assert!(s.wheel(-120, true, 790, 20, 0, 96, m));
        assert_eq!(s.resolve(790, 20, 0, 96, m).first, 5);
        // Explicit reveal or selecting another tab brings the active tab back into view.
        s.reveal_active();
        assert_eq!(s.resolve(790, 20, 0, 96, m).first, 0);
    }

    #[test]
    fn fractional_wheel_deltas_from_different_axes_do_not_combine() {
        let m = metrics_96();
        let mut s = TabScrollState::new();
        assert!(s.scroll(2, 790, 20, 0, 96, m));
        assert!(!s.wheel(60, true, 790, 20, 0, 96, m));
        assert!(!s.wheel(60, false, 790, 20, 0, 96, m));
        assert!(s.wheel(60, true, 790, 20, 0, 96, m));
        assert_eq!(s.first, 3);
        assert!(s.wheel(60, false, 790, 20, 0, 96, m));
        assert_eq!(s.first, 2);
    }

    #[test]
    fn tab_mutations_keep_scroll_stable_and_reveal_active_on_close() {
        let m = metrics_96();
        let mut s = TabScrollState::new();
        s.resolve(790, 20, 18, 96, m); // first = 6, showing 6..20
        assert!(s.scroll(-6, 790, 20, 18, 96, m)); // scrolled to 0..14 while active is 18
        assert_eq!(s.resolve(790, 20, 18, 96, m).first, 0);
        // Closing inactive tab 2 shifts active 18 -> 17 without yanking scroll away from 0.
        s.on_removed(2, false);
        assert_eq!(s.resolve(790, 19, 17, 96, m).first, 0);
        // Reordering visible inactive tab 1 -> 5 keeps scroll at 0.
        s.on_moved(1, 5);
        assert_eq!(s.resolve(790, 19, 17, 96, m).first, 0);
        // Closing active tab (even if index stays 16 -> 16) reveals the new active tab.
        s.on_removed(16, true);
        let after = s.resolve(790, 18, 16, 96, m);
        assert!(after.first <= 16 && 16 < after.first + after.visible);
    }

    #[test]
    fn visible_tab_gap_and_halo_preserve_real_indices_when_scrolled() {
        let m = metrics_96();
        let mut s = TabScrollState::new();
        s.resolve(790, 20, 0, 96, m);
        assert!(s.scroll(4, 790, 20, 0, 96, m));
        let strip = s.resolve(790, 20, 0, 96, m); // visible 4..18
        assert_eq!((strip.first, strip.visible), (4, 14));
        assert_eq!(tab_gap(&strip.tabs, strip.prev.left), 4);
        assert_eq!(tab_gap(&strip.tabs, strip.tabs[4].left + 2), 4);
        assert_eq!(tab_gap(&strip.tabs, strip.tabs[6].right - 2), 7);
        assert_eq!(tab_gap(&strip.tabs, strip.tabs[17].right - 2), 18);
        assert_eq!(tab_gap(&strip.tabs, strip.next.right), 18);
        assert_eq!(tab_gap_x(&strip.tabs, 4, 12, 2), strip.tabs[4].left - 2);
        assert_eq!(tab_gap_x(&strip.tabs, 7, 12, 2), strip.tabs[7].left - 2);
        assert_eq!(tab_gap_x(&strip.tabs, 18, 12, 2), strip.tabs[17].right + 2);
        assert_eq!(tab_gap_x(&strip.tabs, 20, 12, 2), strip.tabs[17].right + 2);
        assert_eq!(crate::navigate::tab_drop_index(6, tab_gap(&strip.tabs, strip.tabs[4].left)), 4);
        assert_eq!(crate::navigate::tab_drop_index(6, tab_gap(&strip.tabs, strip.tabs[17].right)), 17);
    }
}
