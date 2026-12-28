//! Sideways scrolling of a table whose columns are wider than the window (#3720). The first column (the name) stays in
//! place; the others slide under its right edge, the way the rows slide under the header.
use super::*;
use winapi::shared::windef::HWND;

/// The left edge of every shown column and the right edge of the last one, with the table scrolled by `scroll`, and how
/// far it can be scrolled. `widths` are in pixels, left to right. The first column does not move: it ends at `Lay::pin`,
/// and what the others have left of that line is out of sight.
pub(super) fn borders(left: i32, right: i32, widths: &[i32], scroll: i32) -> (Vec<i32>, i32) {
    let max = (widths.iter().sum::<i32>() - (right - left)).max(0);
    let mut xs = vec![left];
    let mut x = left - scroll.clamp(0, max);
    for w in widths {
        x += w;
        xs.push(x);
    }
    (xs, max)
}

impl Lay {
    /// The part of column `i` that is in sight: its left and right. Nothing of it when they are equal.
    pub fn cell(&self, i: usize) -> (i32, i32) {
        if i == 0 { (self.col_x[0], self.pin) } else { (self.col_x[i].max(self.pin), self.col_x[i + 1].max(self.pin)) }
    }

    /// The border on the right of column `i - 1` (`1..=columns`), where it is in sight.
    pub fn border(&self, i: usize) -> Option<i32> {
        if i == 1 { Some(self.pin) } else { self.col_x.get(i).copied().filter(|&x| x > self.pin) }
    }

    /// The column in sight at `x`.
    pub fn col_at(&self, x: i32) -> Option<usize> {
        (0..self.cols.len()).find(|&i| x >= self.cell(i).0 && x < self.cell(i).1)
    }

    /// The borders as they are seen: those of the columns out of sight are all at the first column's right edge.
    pub fn edges(&self) -> Vec<i32> {
        self.col_x.iter().enumerate().map(|(i, &x)| if i == 0 { x } else { x.max(self.pin) }).collect()
    }

    /// The part of the table that moves sideways: header and rows, right of the first column.
    fn moving(&self) -> R {
        R::new(self.pin, self.header.t, self.rows_area.r, self.rows_area.b)
    }

    /// Where the bar is: (the track's left, its width, the thumb's width). None when the columns fit.
    fn bar(&self, scale: f64) -> Option<(i32, f64, f64)> {
        let area = (self.rows_area.r - self.pin) as f64;
        let content = area + self.hmax as f64;
        (self.hmax > 0 && area > 0.0).then(|| (self.pin, area, ((area / content) * area).max(24.0 * scale).min(area)))
    }
}

/// The thin bar along the bottom of the rows, the look of the vertical one.
pub(crate) fn draw_bar(g: &G, lay: &Lay, scroll: f64, active: bool) {
    let Some((left, area, thumb)) = lay.bar(g.s) else { return };
    let x = left as f64 + scroll / lay.hmax as f64 * (area - thumb);
    let (h, b) = (if active { g.px(6.0) } else { g.px(3.0) }, lay.rows_area.b - g.px(2.0));
    g.round(R::new(x as i32, b - h, (x + thumb) as i32, b), g.px(2.0), Some(g.th.dim.lerp(g.th.bg, if active { 0.0 } else { 0.35 })), None);
}

impl App {
    /// Is the point over the horizontal bar?
    pub(super) fn over_hbar(&self, lay: &Lay, x: i32, y: i32) -> bool {
        lay.bar(self.scale).is_some_and(|(left, ..)| x >= left && y >= lay.rows_area.b - (10.0 * self.scale) as i32)
    }

    /// The horizontal wheel, a sideways swipe on a touchpad, or Shift with the wheel. Positive goes right.
    pub fn on_hwheel(&self, delta: i16) {
        let mut ui = self.ui.borrow_mut();
        let Some(lay) = ui.lay.clone().filter(|l| ui.has_table() && l.hmax > 0) else { return };
        let to = (ui.hscroll + delta as f64 / 120.0 * 48.0 * self.scale).clamp(0.0, lay.hmax as f64);
        let dx = ui.hscroll as i32 - to as i32;
        (ui.hscroll, ui.tip) = (to, None);
        let whole = ui.rows.is_empty();
        drop(ui);
        let Some(hwnd) = self.win.handle.hwnd().filter(|_| !whole) else { return self.invalidate() };
        // What is on the screen moves as it is, and only the strip that comes into sight is painted: painting the text
        // of every cell at each step of a swipe is what makes scrolling stutter. The bars do not move with the columns.
        let (m, edge) = (lay.moving(), (12.0 * self.scale) as i32);
        unsafe {
            ScrollWindowEx(hwnd as HWND, dx, 0, &m.rc(), &m.rc(), std::ptr::null_mut(), std::ptr::null_mut(), SW_INVALIDATE);
            InvalidateRect(hwnd as HWND, &R::new(m.l, m.b - edge, m.r, m.b).rc(), 0);
            InvalidateRect(hwnd as HWND, &R::new(m.r - edge - dx.abs(), m.t, m.r, m.b).rc(), 0); // and where its thumb was moved to
        }
    }

    /// The bar's thumb follows the mouse while it is dragged. True when it was.
    pub(super) fn hbar_move(&self, ui: &mut Ui, x: i32) -> bool {
        let (Some((x0, s0)), Some(lay)) = (ui.hdrag, ui.lay.as_ref()) else { return false };
        let Some((_, area, thumb)) = lay.bar(self.scale) else { return false };
        let max = lay.hmax as f64;
        ui.hscroll = (s0 + (x - x0) as f64 * max / (area - thumb).max(1.0)).clamp(0.0, max);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay(left: i32, right: i32, widths: &[i32], scroll: i32) -> Lay {
        let z = R::new(0, 0, 0, 0);
        let (col_x, hmax) = borders(left, right, widths, scroll);
        Lay {
            client: z, nav: z, nav_toggle: z, nav_items: vec![], band: z, title: z, search: z, search_cue: "", buttons: vec![], body: z,
            header: R::new(left, 0, right, 30), rows_area: R::new(left, 30, right, 300), cols: (0..widths.len()).collect(), col_x,
            col_w: widths.to_vec(), hmax, pin: left + widths.first().copied().unwrap_or(0), vbar: z, perf_list: z, perf_items: vec![],
            perf_main: z, perf_content_h: 0.0, perf_last_bottom: 0, setting_cards: vec![], run_panel: z, run_label: z, run_input: z,
            run_ok: z, run_cancel: z, run_browse: z,
        }
    }

    #[test]
    fn columns_that_fit_stay_where_they_were() {
        assert_eq!(borders(10, 510, &[200, 100, 100], 0), (vec![10, 210, 310, 410], 0));
        // nothing to scroll: an old position does not move them
        assert_eq!(borders(10, 510, &[200, 100, 100], 80), (vec![10, 210, 310, 410], 0));
        assert_eq!(borders(10, 510, &[], 5), (vec![10], 0));
    }

    #[test]
    fn wider_columns_slide_under_the_first_one() {
        let w = [140, 100, 100, 100, 100]; // 540 in a table of 400
        assert_eq!(borders(0, 400, &w, 0), (vec![0, 140, 240, 340, 440, 540], 140));
        let l = lay(0, 400, &w, 50); // half of the second column is under the name
        assert_eq!((l.cell(0), l.cell(1), l.cell(2)), ((0, 140), (140, 190), (190, 290)));
        assert_eq!((l.col_at(139), l.col_at(140), l.col_at(189), l.col_at(190)), (Some(0), Some(1), Some(1), Some(2)));
        let l = lay(0, 400, &w, 140); // at the end: the last column ends at the right edge, the second is out of sight
        assert_eq!((l.cell(1), l.cell(2), l.cell(4)), ((140, 140), (140, 200), (300, 400)));
        assert_eq!((l.col_at(140), l.border(1), l.border(2), l.border(3)), (Some(2), Some(140), None, Some(200)));
        assert_eq!(l.edges(), vec![0, 140, 140, 200, 300, 400]);
        // never further than the end, never before the start
        assert_eq!(borders(0, 400, &w, 9000).0, borders(0, 400, &w, 140).0);
        assert_eq!(borders(0, 400, &w, -7).0, borders(0, 400, &w, 0).0);
    }

    #[test]
    fn the_bar_is_there_only_when_there_is_something_to_scroll() {
        assert!(lay(0, 400, &[140, 100, 100], 0).bar(1.0).is_none());
        let (left, area, thumb) = lay(0, 400, &[140, 100, 100, 100, 100], 0).bar(1.0).unwrap();
        assert_eq!((left, area), (140, 260.0));
        assert!(thumb > 24.0 && thumb < area);
    }
}
