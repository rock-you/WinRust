//! Notification icons on a wide side bar. The chevron, when present, occupies slot zero.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rows {
    width: i32,
    cell: i32,
    cols: usize,
    count: usize,
}

impl Rows {
    fn new(width: i32, pad: i32, cell: i32, count: usize) -> Self {
        let cols = ((width - 2 * pad) / cell).max(1) as usize;
        Self { width, cell, cols, count }
    }

    pub(crate) fn side(width: i32, count: usize) -> Self {
        Self::new(width, sc(6), sc(24).max(1), count)
    }

    pub(crate) fn height(self) -> i32 {
        self.count.div_ceil(self.cols) as i32 * self.cell
    }

    fn inset(self, row: usize) -> i32 {
        let n = self.count.saturating_sub(row * self.cols).min(self.cols);
        (self.width - n as i32 * self.cell) / 2
    }

    pub(crate) fn bounds(self, start: i32, slot: usize) -> RECT {
        let row = slot / self.cols;
        let left = self.inset(row) + (slot % self.cols) as i32 * self.cell;
        let top = start + row as i32 * self.cell;
        RECT { left, top, right: left + self.cell, bottom: top + self.cell }
    }

    pub(crate) fn icon(self, start: i32, slot: usize, size: i32) -> RECT {
        let r = self.bounds(start, slot);
        let left = r.left + (self.cell - size) / 2;
        let top = r.top + (self.cell - size) / 2;
        RECT { left, top, right: left + size, bottom: top + size }
    }

    pub(crate) fn hit(self, start: i32, x: i32, y: i32) -> Option<usize> {
        if y < start || y >= start + self.height() { return None; }
        let row = ((y - start) / self.cell) as usize;
        let offset = x - self.inset(row);
        if offset < 0 { return None; }
        let col = (offset / self.cell) as usize;
        let slot = row * self.cols + col;
        (col < self.cols && slot < self.count).then_some(slot)
    }
}

pub(crate) fn tip_center(start: i32, key: i32) -> i32 {
    let slot = (key - TAPP - i32::from(!chevron_shown())).max(0);
    let at = if side_titles() { Rows::side(bar_h(), tray_count()).bounds(start, slot as usize).top } else { start + slot * sc(24) };
    at + sc(12)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_rows_are_centered_and_padding_is_inert() {
        let g = Rows::new(144, 6, 24, 7);
        assert_eq!(g.height(), 48);
        assert_eq!(g.bounds(100, 5).left, 48);
        assert_eq!(g.hit(100, 47, 124), None);
        assert_eq!(g.hit(100, 48, 124), Some(5));
        assert_eq!(g.hit(100, 96, 124), None);
        assert_eq!(g.hit(100, 132, 100), None);
        assert_eq!(g.hit(100, 72, 148), None);
        assert_eq!(Rows::new(144, 6, 24, 0).height(), 0);
    }

    #[test]
    fn every_icon_hits_its_own_slot_across_wraps_and_scales() {
        for (w, pad, cell) in [(120, 6, 24), (216, 9, 36), (288, 12, 48), (840, 12, 48)] {
            for n in 1..=64 {
                let grid = Rows::new(w, pad, cell, n);
                for i in 0..n {
                    let r = grid.icon(50, i, cell - 3);
                    assert!(r.left >= pad && r.right <= w - pad && r.bottom <= 50 + grid.height());
                    assert_eq!(grid.hit(50, r.left, r.top), Some(i));
                    assert_eq!(grid.hit(50, r.right - 1, r.bottom - 1), Some(i));
                }
            }
        }
    }
}
