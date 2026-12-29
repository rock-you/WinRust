//! The desktop's icon grid: which cells there are on the monitors, and which one an icon gets (pure, tested).
use super::cell_inset;
use crate::desk_metrics;
use std::collections::HashSet;

/// A monitor's part of the icon grid, in px from origin(): where icons may go and its cell size, which follows the
/// monitor's scale. The desktop is one window across every monitor, drawn at one scale (#125). `last`: the x of the
/// lattice's column that is a little too wide for what is left at the right edge; its cells are moved left to fit (#1459).
#[derive(Clone, Copy)]
pub(super) struct Area { l: i32, t: i32, r: i32, b: i32, ox: i32, oy: i32, cx: i32, cy: i32, last: Option<i32>, pub(super) scale: f32 }

impl Area {
    /// `cell`: the list's cell size, at the window's scale. Monitors at that scale share one lattice from origin(); one with
    /// another scale has its own from its corner, `margin` lower: a tile starts a little above its cell.
    pub(super) fn new((l, t, r, b): (i32, i32, i32, i32), cell: (i32, i32), scale: f32, margin: i32) -> Area {
        let (ox, oy) = if scale == 1.0 { (0, 0) } else { (l, t + desk_metrics::scaled(margin, scale)) };
        let (cx, cy) = (desk_metrics::scaled(cell.0, scale), desk_metrics::scaled(cell.1, scale));
        // 5/6 of a cell left at the right edge: one more column, flush with it. A full label is about that wide, so what
        // overlaps is the empty rims of the last two columns. Counted in the monitor's own cells, from its own lattice
        let (first, end) = ((l - ox + cx - 1).div_euclid(cx), (r - ox).div_euclid(cx));
        let last = (first < end && (r - ox - end * cx) * 6 >= cx * 5).then_some(ox + end * cx);
        Area { l, t, r, b, ox, oy, cx, cy, last, scale }
    }
    /// The size of its cells.
    pub(super) fn cell_size(&self) -> (i32, i32) { (self.cx, self.cy) }
    /// How far (x, y) lies outside, squared; 0 = inside.
    fn distance(&self, (x, y): (i32, i32)) -> i64 {
        let out = |v: i32, lo: i32, hi: i32| (i64::from(lo) - i64::from(v)).max(i64::from(v) - i64::from(hi) + 1).max(0);
        out(x, self.l, self.r).pow(2).saturating_add(out(y, self.t, self.b).pow(2))
    }
    /// The corner of the lattice's cell nearest to a cell at (x, y); in the last column, where that cell was moved to.
    fn snap(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let to = |v: i32, o: i32, c: i32| {
            let (v, o, c) = (i64::from(v), i64::from(o), i64::from(c));
            (o + (v - o + c / 2).div_euclid(c) * c).clamp(i32::MIN.into(), i32::MAX.into()) as i32
        };
        let x = to(x, self.ox, self.cx);
        (if self.last == Some(x) { self.r - self.cx } else { x }, to(y, self.oy, self.cy))
    }
    /// A cell's place in the lattice: the last column counts as one cell from its neighbor, though it was moved closer.
    fn slot(&self, (x, y): (i32, i32)) -> (i32, i32) { (self.last.filter(|_| x == self.r - self.cx).unwrap_or(x), y) }
}

/// The icon grid: the monitors' areas, the primary one first, and the cells that lie wholly on one, in the order new
/// icons take them. A cell is its top left corner in px from `o`, the origin(); `icon_w` is the width of the list's icons.
pub(super) struct Grid { pub(super) o: (i32, i32), icon_w: i32, areas: Vec<Area>, pub(super) cells: Vec<(i32, i32)> }

/// Coordinates in the layout file are pixels. Only a single primary grid has an unambiguous
/// origin for turning those pixels back into columns and rows across a live display switch.
#[derive(Clone, Copy)]
pub(super) enum LayoutGrid { Single(Area), Multiple }

impl LayoutGrid {
    /// A packed desktop that loses rows needs to wrap as a whole. Sending each displaced
    /// icon to the nearest hole leaves a staircase along the bottom. Only wrap an exact
    /// prefix in column order, so gaps and manually placed groups keep their positions.
    pub(super) fn wrap_columns(self, old: &mut std::collections::HashMap<String, (i32, i32)>, grid: &Grid) -> bool {
        let (Self::Single(from), Self::Single(_)) = (self, grid.layout_grid()) else { return false; };
        if old.len() > grid.cells.len() { return false; }
        let available = grid.cells.iter().take_while(|p| p.0 == 0).count();
        let rows = old.values().filter(|p| p.0 == 0).count();
        if available == 0 || rows <= available { return false; }
        let mut order: Vec<_> = old.values_mut().collect();
        order.sort_unstable_by_key(|p| **p);
        if !order.iter().enumerate().all(|(i, p)| {
            let slot = ((i / rows) as i32 * from.cx, (i % rows) as i32 * from.cy);
            from.distance(**p) == 0 && **p == from.snap(slot)
        }) { return false; }
        for (p, &cell) in order.into_iter().zip(&grid.cells) { *p = cell; }
        true
    }

    pub(super) fn project(self, p: (i32, i32), target: Self) -> (i32, i32) {
        let (Self::Single(from), Self::Single(to)) = (self, target) else { return p; };
        if from.cell_size() == to.cell_size() || from.distance(p) != 0 || from.snap(p) != p { return p; }
        // Count the rightmost column at its lattice position before applying the new edge.
        let (x, y) = from.slot(p);
        to.snap(((x / from.cx).saturating_mul(to.cx), (y / from.cy).saturating_mul(to.cy)))
    }
}

impl Grid {
    pub(super) fn layout_grid(&self) -> LayoutGrid {
        match self.areas.as_slice() {
            [a] => LayoutGrid::Single(*a),
            _ => LayoutGrid::Multiple,
        }
    }

    pub(super) fn new(o: (i32, i32), icon_w: i32, areas: Vec<Area>) -> Grid {
        let mut cells = vec![];
        for a in &areas {
            let within = |lo: i32, hi: i32, o: i32, c: i32| ((lo - o + c - 1).div_euclid(c)..(hi - o).div_euclid(c)).map(move |k| o + k * c);
            for x in within(a.l, a.r, a.ox, a.cx).chain(a.last.map(|_| a.r - a.cx)) {
                cells.extend(within(a.t, a.b, a.oy, a.cy).map(|y| (x, y)));
            }
        }
        Grid { o, icon_w, areas, cells }
    }
    /// The area at a position, or the nearest one.
    pub(super) fn area(&self, p: (i32, i32)) -> &Area { self.areas.iter().min_by_key(|a| a.distance(p)).expect("the primary monitor") }
    /// Where the list has to put an icon for it to be in the middle of a cell (cell_inset), and the way back.
    pub(super) fn cell_icon(&self, (x, y): (i32, i32)) -> (i32, i32) { (x + cell_inset(self.area((x, y)).cx, self.icon_w), y) }
    pub(super) fn icon_cell(&self, (x, y): (i32, i32)) -> (i32, i32) { (x - cell_inset(self.icon_area((x, y)).cx, self.icon_w), y) }
    /// The monitor an icon is on, by the middle of the list's icon.
    pub(super) fn icon_area(&self, (x, y): (i32, i32)) -> &Area { self.area((x + self.icon_w / 2, y)) }
    /// Nearest cell to a position; None if it is on no monitor (one was unplugged or got smaller).
    pub(super) fn cell(&self, p: (i32, i32)) -> Option<(i32, i32)> {
        let a = self.area(p);
        Some(a.snap(p)).filter(|&c| a.distance(c) == 0 && self.cells.contains(&c))
    }
    /// Restore saved positions while the work area settles (#2526). A partial row or column can keep
    /// its icon if half the cell still fits. Do not offer those places for new icons or drops.
    pub(super) fn loose_cell(&self, p: (i32, i32)) -> Option<(i32, i32)> {
        let a = self.area(p);
        let (x, y) = a.snap(p);
        (a.distance((x, y)) == 0 && (self.cells.contains(&(x, y))
            || (i64::from(x) + i64::from(a.cx / 2) <= i64::from(a.r)
                && i64::from(y) + i64::from(a.cy / 2) <= i64::from(a.b)))).then_some((x, y))
    }
    /// A partial right column can still work, but a saved row must leave room for its label.
    pub(super) fn visible_cell(&self, p: (i32, i32), minimum: i32) -> Option<(i32, i32)> {
        self.loose_cell(p).filter(|&c| {
            let a = self.area(c);
            c.1.saturating_add(desk_metrics::scaled(minimum, a.scale)) <= a.b
        })
    }
    /// The cell of its monitor's lattice that holds a position, for a click (#1763); `cell` rounds, for an icon's corner.
    pub(super) fn under(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let a = self.area((x, y));
        a.snap((x.saturating_sub(a.cx / 2), y.saturating_sub(a.cy / 2)))
    }
    /// The nearest cell after moving the icon on `cell` by (dx, dy), and its monitor. When dragging a single icon by
    /// its label the pointer can cross a monitor edge before the centre. Groups still move by each cell's centre.
    fn moved(&self, (x, y): (i32, i32), (dx, dy): (i32, i32), pointer: Option<(i32, i32)>) -> (&Area, (i32, i32)) {
        let from = self.area((x, y));
        let mid = (x.saturating_add(dx + from.cx / 2), y.saturating_add(dy + from.cy / 2));
        let to = pointer.and_then(|p| self.areas.iter().find(|a| a.distance(p) == 0)).unwrap_or_else(|| self.area(mid));
        (to, to.snap((mid.0 - to.cx / 2, mid.1 - to.cy / 2)))
    }
    /// Assign target cells in selection order. This one function drives both the live drag preview and the final drop,
    /// so the painted positions and the committed positions cannot diverge.
    pub(super) fn placed_targets(&self, cells: &[(i32, i32)], from: (i32, i32), at: (i32, i32), taken: &mut HashSet<(i32, i32)>) -> Vec<(i32, i32)> {
        let pointer = (cells.len() == 1).then_some((at.0 - self.o.0, at.1 - self.o.1));
        cells.iter().map(|&cell| {
            let (area, want) = self.moved(cell, (at.0 - from.0, at.1 - from.1), pointer);
            let c = Some(want).filter(|c| area.distance(*c) == 0 && self.cells.contains(c) && !taken.contains(c))
                .unwrap_or_else(|| self.free(taken, Some((area, want))));
            taken.insert(c);
            c
        }).collect()
    }
    /// Free cell nearest to a wished one on monitor `a`, counted in its cells; on another monitor only when `a` is full. With
    /// no wish the first free one going down the columns, like Windows.
    pub(super) fn free(&self, taken: &HashSet<(i32, i32)>, want: Option<(&Area, (i32, i32))>) -> (i32, i32) {
        self.near(taken, want.map(|(a, w)| (a, w, true)))
    }
    /// `free` with a choice, the third part of the wish: stay on monitor `a` while it has a free cell, or take the nearest
    /// free cell on any monitor, as main does for a new item made at a click and for an icon that lost its place (#1763).
    /// Both are counted in the cells of `a`; every last column counts as its own monitor's lattice has it.
    pub(super) fn near(&self, taken: &HashSet<(i32, i32)>, want: Option<(&Area, (i32, i32), bool)>) -> (i32, i32) {
        let mut all = self.cells.iter().copied().filter(|c| !taken.contains(c));
        match want {
            Some((a, w, stay)) => {
                let away = |c| stay && a.distance(c) != 0;
                let w = a.slot(w);
                let off = |c| { let (x, y) = self.area(c).slot(c); ((f64::from(x) - f64::from(w.0)) / f64::from(a.cx)).powi(2) + ((f64::from(y) - f64::from(w.1)) / f64::from(a.cy)).powi(2) };
                all.min_by(|&p, &q| away(p).cmp(&away(q)).then(off(p).total_cmp(&off(q))))
            }
            None => all.next(),
        }
        .unwrap_or((0, 0))
    }
    /// The cell for an icon that cannot have its saved place: the free cell nearest to it (#1763). While the monitor of
    /// that place is there and has a free cell, on that monitor (after a scale change two icons can share a cell of the
    /// new size); else on any monitor. With no saved place the first free cell.
    pub(super) fn fallback(&self, taken: &HashSet<(i32, i32)>, saved: Option<(i32, i32)>) -> (i32, i32) {
        self.near(taken, saved.map(|p| { let a = self.area(p); (a, a.snap(p), a.distance(p) == 0) }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Area, Grid};
    use crate::desk_metrics::{label_cell_extra, relative_scale, scaled};
    use std::collections::{HashMap, HashSet};

    /// Monitors at the window's scale with 100x90 cells.
    fn same_scale(areas: &[(i32, i32, i32, i32)]) -> Grid {
        Grid::new((0, 0), 48, areas.iter().map(|&a| Area::new(a, (100, 90), 1.0, 8)).collect())
    }

    /// Monitors at the window's scale with cells of any size: one cell size for all, as on main.
    fn single(cx: i32, cy: i32, areas: &[(i32, i32, i32, i32)]) -> Grid {
        Grid::new((0, 0), 48, areas.iter().map(|&a| Area::new(a, (cx, cy), 1.0, 8)).collect())
    }

    #[test]
    fn saved_half_row_must_fit_the_label_on_its_own_monitor() {
        let grid = same_scale(&[(0, 0, 450, 315), (500, 0, 1000, 720)]);
        assert_eq!(grid.visible_cell((0, 270), 85), None);
        assert_eq!(grid.visible_cell((500, 270), 85), Some((500, 270)));
        assert_eq!(grid.visible_cell((400, 180), 85), Some((400, 180)));
        let restored = same_scale(&[(0, 0, 450, 360)]);
        assert_eq!(restored.visible_cell((0, 270), 85), Some((0, 270)));
    }

    #[test]
    fn packed_columns_wrap_in_saved_order_when_eleven_rows_become_nine() {
        let monitor = single(80, 92, &[(0, 0, 1920, 1032)]);
        let panel = single(160, 186, &[(0, 0, 2880, 1704)]);
        let source = monitor.layout_grid();
        let saved: HashMap<_, _> = (0..114).map(|i| (i.to_string(), (i / 11 * 80, i % 11 * 92))).collect();
        let mut visible = saved.clone();
        assert!(source.wrap_columns(&mut visible, &panel));
        for i in 0..114 {
            assert_eq!(visible[&i.to_string()], (i / 9 * 160, i % 9 * 186));
        }
        let mut restored = saved.clone();
        assert!(!source.wrap_columns(&mut restored, &monitor));
        assert_eq!(restored, saved);
    }

    #[test]
    fn wrapping_needs_a_packed_layout_and_room_on_one_monitor() {
        let source = single(80, 92, &[(0, 0, 1920, 1032)]).layout_grid();
        let mut old: HashMap<_, _> = (0..114).map(|i| (i.to_string(), (i / 11 * 80, i % 11 * 92))).collect();
        let tiny = single(80, 92, &[(0, 0, 800, 850)]);
        let two = single(80, 92, &[(0, 0, 1920, 850), (-1920, 0, 0, 850)]);
        assert!(!source.wrap_columns(&mut old, &tiny));
        assert!(!source.wrap_columns(&mut old, &two));
        let short = single(80, 92, &[(0, 0, 1920, 850)]);
        assert!(source.wrap_columns(&mut old.clone(), &short));
        old.remove("21");
        let before = old.clone();
        assert!(!source.wrap_columns(&mut old, &short));
        assert_eq!(old, before);
    }

    #[test]
    fn live_display_switch_keeps_columns_and_rows_in_both_directions() {
        let panel = single(160, 186, &[(0, 0, 2880, 1700)]);
        let monitor = single(80, 92, &[(0, 0, 1920, 1040)]);
        let (high, low) = (panel.layout_grid(), monitor.layout_grid());
        let mut taken = HashSet::new();
        for col in 0..13 {
            for row in 0..9 {
                let p = (col * 160, row * 186);
                let q = (col * 80, row * 92);
                assert_eq!(monitor.loose_cell(high.project(p, low)), Some(q));
                assert!(taken.insert(q));
                assert_eq!(panel.cell(low.project(q, high)), Some(p));
                assert_eq!(high.project(p, high), p);
            }
        }
    }

    #[test]
    fn projection_keeps_gaps_and_uses_the_existing_fallback_for_displaced_icons() {
        let wide = single(100, 90, &[(0, 0, 490, 360)]);
        let small = single(80, 80, &[(0, 0, 320, 320)]);
        let (a, b) = (wide.layout_grid(), small.layout_grid());
        assert_eq!(a.project((200, 270), b), (160, 240));
        let edge = a.project((390, 90), b);
        assert_eq!(edge, (320, 80));
        assert_eq!(small.loose_cell(edge), None);
        assert_eq!(small.fallback(&HashSet::new(), Some(edge)), (240, 80));
        // A partial append on the smaller screen goes back into the saved grid.
        assert_eq!(b.project((240, 80), a), (300, 90));
        assert_eq!(a.project((300, 90), b), (240, 80));
    }

    #[test]
    fn ambiguous_saved_pixels_are_not_rescaled() {
        let a = single(160, 186, &[(0, 0, 2880, 1700)]).layout_grid();
        let b = single(80, 92, &[(0, 0, 1920, 1040)]).layout_grid();
        let both = single(80, 92, &[(0, 0, 1920, 1040), (-1920, 0, 0, 1040)]).layout_grid();
        for p in [(-160, 186), (161, 186), (3200, 0), (0, 99)] {
            assert_eq!(a.project(p, b), p);
        }
        assert_eq!(both.project((160, 186), a), (160, 186));
        assert_eq!(a.project((160, 186), both), (160, 186));
    }

    #[test]
    fn saved_positions_keep_half_cells_but_new_icons_need_full_cells() {
        let g = same_scale(&[(0, 0, 450, 315)]);
        let mut taken = HashSet::new();
        for p in [(400, 0), (0, 270), (400, 270)] {
            assert_eq!(g.cell(p), None);
            assert_eq!(g.loose_cell(p).filter(|c| taken.insert(*c)), Some(p));
            assert_eq!(g.loose_cell(p).filter(|c| taken.insert(*c)), None);
            assert_eq!(g.loose_cell(g.icon_cell(g.cell_icon(p))), Some(p));
        }
        let smaller = same_scale(&[(0, 0, 449, 314)]);
        assert_eq!(smaller.loose_cell((400, 0)), None);
        assert_eq!(smaller.loose_cell((0, 270)), None);
        assert_eq!(g.loose_cell((i32::MAX, i32::MAX)), None);
        assert_eq!(same_scale(&[(0, 0, 490, 360)]).loose_cell((400, 0)), Some((390, 0)));
    }

    #[test]
    fn saved_partial_cells_use_their_own_monitor_scale() {
        let grid = |width, height| Grid::new((0, 0), 48, vec![
            Area::new((0, 0, 500, 360), (100, 90), 1.0, 0),
            Area::new((-600, 0, -600 + width, height), (100, 90), 1.5, 8),
        ]);
        let p = (-150, 282); // 3 * 150 from the left, 12 + 2 * 135 from the top
        let g = grid(525, 349);
        assert_eq!(g.cell(p), None);
        assert_eq!(g.loose_cell(p), Some(p));
        assert_eq!(grid(524, 349).loose_cell(p), None);
        assert_eq!(grid(525, 348).loose_cell(p), None);
        assert_eq!(grid(600, 417).cell(p), Some(p));
    }

    #[test]
    fn grid_cells() {
        let g = same_scale(&[(0, 0, 500, 360)]);
        assert_eq!(g.cell((0, 0)), Some((0, 0)));
        assert_eq!(g.cell((149, 44)), Some((100, 0))); // rounds to the nearest cell
        assert_eq!(g.cell((900, 0)), None); // off the grid
        let mut taken: HashSet<_> = [(0, 0), (0, 90)].into();
        assert_eq!(g.free(&taken, None), (0, 180)); // down the first column first
        taken.insert((200, 180));
        assert_eq!(g.free(&taken, Some((&g.areas[0], (200, 180)))), (100, 180)); // nearest free to the wish (ties: lowest)
    }

    #[test]
    fn last_column_reaches_the_right_edge() {
        // #1459: 2560x1600 at 150 %, Medium: 21 cells of 117 px leave 103 px free, and no icon could be put there
        let g = single(117, 144, &[(0, 0, 2560, 1500)]);
        assert_eq!(g.cell((20 * 117, 0)), Some((2340, 0)));
        assert_eq!(g.cell((21 * 117, 3 * 144)), Some((2560 - 117, 432))); // flush with the edge, wholly on the screen
        assert_eq!(g.cell((2500, 0)), Some((2560 - 117, 0)));
        assert_eq!(g.cell((2560 - 117, 0)), Some((2560 - 117, 0))); // a saved icon comes back to it
        assert_eq!(g.cell((2340, 0)), Some((2340, 0)));
        // too little left (1920 px at 100 %: 48 of 78 px): the icons would overlap
        assert_eq!(single(78, 98, &[(0, 0, 1920, 1000)]).cell((1872, 0)), None);
        // a second monitor to the right keeps its own first column
        let g = single(117, 144, &[(0, 0, 2560, 1500), (2560, 0, 4480, 1000)]);
        assert_eq!(g.cell((22 * 117, 0)), Some((22 * 117, 0)));
        // whatever the width: the cells are on the screen and map back to themselves
        for (width, cell) in (300..4000).step_by(7).flat_map(|w| [76, 78, 92, 117, 138].map(|c| (w, c))) {
            let g = single(cell, 90, &[(0, 0, width, 90)]);
            for &c in &g.cells {
                assert_eq!(g.cell(c), Some(c), "{cell} px cells on {width} px");
                assert!(c.0 + cell <= width, "{cell} px cells on {width} px");
            }
        }
    }

    #[test]
    fn adaptive_grid_preserves_edge_icon_positions_across_refresh() {
        // #2634: 1920x1080 @ 100% Medium with 48px taskbar (work area 1920x1020) uses 80x92 cells (24x11).
        let (cx, cy) = (crate::desktop_col_spacing(1920, 78), crate::desktop_row_spacing(1020, 98));
        assert_eq!((cx, cy), (80, 92));
        let g = single(cx, cy, &[(0, 0, 1920, 1020)]);
        assert!(g.areas[0].last.is_none(), "adaptive 80px columns fill 1920px cleanly without an overlapping edge column");
        for c in [(0, 0), (0, 10 * 92), (23 * 80, 0), (23 * 80, 10 * 92)] {
            assert_eq!(g.cell(c), Some(c));
            assert_eq!(g.loose_cell(c), Some(c));
        }
        assert_eq!(g.cell((1920, 0)), None);
        assert_eq!(g.cell((0, 1020)), None);
    }

    #[test]
    fn grid_spans_monitors() {
        // primary 200x180, one monitor left of it that does not start on a cell edge
        let g = same_scale(&[(0, 0, 200, 180), (-250, 0, -10, 90)]);
        assert_eq!(g.cell((-200, 0)), Some((-200, 0)));
        assert_eq!(g.cell((-300, 0)), None); // that cell would stick out of the left monitor
        assert_eq!(g.cell((200, 0)), None); // right of the primary there is nothing
        assert_eq!(g.cell((-40, 0)), None); // on the left monitor, but the nearest cell is the primary's
        let mut taken = HashSet::new();
        for want in [(0, 0), (0, 90), (100, 0), (100, 90), (-200, 0)] {
            assert_eq!(g.free(&taken, None), want); // the primary fills first
            taken.insert(want);
        }
    }

    /// A 2560x1440 primary at the window's scale and 1920x1080 monitors at another one: right, left and above it.
    fn mixed(icon: i32, cell: (i32, i32), scale: f32, margin: i32) -> Grid {
        let areas = [(0, 0, 2560, 1380), (2560, 0, 4480, 1040), (-1920, 100, 0, 1180), (0, -1092, 1920, -12)];
        Grid::new((0, 0), icon, areas.iter().enumerate().map(|(i, &a)| Area::new(a, cell, if i == 0 { 1.0 } else { scale }, margin)).collect())
    }

    #[test]
    fn cells_follow_each_monitors_scale() {
        // 150 % window, medium icons: the primary keeps the list's cells, a 100 % monitor gets those of a 100 % desktop
        let g = mixed(72, (117, 147), relative_scale(96, 1.5), 12);
        assert_eq!(g.cell((234, 147)), Some((234, 147)));
        assert_eq!((g.areas[1].cx, g.areas[1].cy), (78, 98));
        assert_eq!(g.cell((2560, 8)), Some((2560, 8))); // its own lattice, from its own corner
        assert_eq!(g.cell((2560 + 80, 8 + 100)), Some((2560 + 78, 8 + 98)));
        assert_eq!(g.cells.iter().filter(|c| c.0 >= 2560).count(), (1920 / 78 * ((1040 - 8) / 98)) as usize);
    }

    #[test]
    fn saved_places_survive_any_mix_of_scales() {
        // (icon, cell) at 100 % for small, medium and large icons; the window's scale and the other monitors'
        for (icon, cx, cy) in [(32, 76, 78), (48, 78, 98), (64, 92, 114)] {
            for (window, dpi) in [(1.5, 96), (1.5, 120), (2.0, 96), (3.0, 96), (1.0, 120), (1.0, 144), (1.0, 192), (1.0, 288)] {
                let px = |v: i32| (v as f32 * window).round() as i32;
                let scale = relative_scale(dpi, window);
                let g = mixed(px(icon), (px(cx), px(cy)), scale, px(8));
                assert!(g.areas.iter().all(|a| g.cells.iter().any(|&c| a.distance(c) == 0)));
                for &c in &g.cells {
                    let a = g.area(c);
                    assert_eq!(g.cell(c), Some(c), "a saved cell is found again");
                    let at = g.cell_icon(c); // what the list stores and is read back from it
                    assert_eq!((g.icon_cell(at), g.icon_area(at).scale), (c, a.scale), "{icon}px at {window} on {dpi} dpi");
                    // drawn inside its own cell, and below its monitor's top edge
                    let s = |v: i32| scaled(px(v), a.scale);
                    let (tile, ..) = crate::desk_alpha::compute_tile_rect(at.0 + px(icon) / 2 + 10_000, at.1 + 10_000, s(icon), a.cx, s(30), s(6), s(5), s(6), 30_000, 30_000);
                    assert!(tile.left - 10_000 >= c.0 && tile.right - 10_000 <= c.0 + a.cx, "{icon}px at {window} on {dpi} dpi: the tile leaves its cell");
                    assert!(a.scale == 1.0 || tile.top - 10_000 >= a.t);
                }
            }
        }
    }

    #[test]
    fn a_drag_between_scales_lands_where_the_icon_is_dropped() {
        let g = mixed(72, (117, 147), relative_scale(96, 1.5), 12);
        // the middle of the big cell (117, 147) over the middle of the small one: 4 columns and 2 rows into the right monitor
        let small = (2560 + 4 * 78, 8 + 2 * 98);
        let d = ((small.0 + 39) - (117 + 58), (small.1 + 49) - (147 + 73));
        assert_eq!(g.moved((117, 147), d, None).1, small);
        assert_eq!(g.moved(small, (-d.0, -d.1), None).1, (117, 147)); // and back
        // two neighbors keep apart, and a taken cell is not used twice
        let mut taken: HashSet<_> = [small].into();
        let to = g.placed_targets(&[(117, 147), (117, 294)], (0, 0), d, &mut taken);
        assert!(to.iter().all(|c| g.cells.contains(c) && c.0 >= 2560) && taken.len() == 3, "{to:?}");
    }

    /// A primary and a second monitor right, left, above and below it (their work areas), at 100 % and medium icons; the
    /// second one's cells at `scale`.
    fn pairs(scale: f32) -> Vec<Grid> {
        [((2560, 1392), (2560, 0)), ((1920, 1032), (1920, 0)), ((2560, 1392), (-1920, 0)), ((2560, 1392), (0, -1080)), ((2560, 1392), (320, 1440))].into_iter().map(|((r, b), (x, y))| {
            Grid::new((0, 0), 48, vec![Area::new((0, 0, r, b), (78, 98), 1.0, 0), Area::new((x, y, x + 1920, y + 1040), (78, 98), scale, 8)])
        }).collect()
    }

    /// The cells on the second monitor, those next to the primary first.
    fn second(g: &Grid) -> Vec<(i32, i32)> {
        let mut on: Vec<_> = g.cells.iter().copied().filter(|&c| g.areas[1].distance(c) == 0).collect();
        on.sort_by_key(|&(x, y)| { let a = &g.areas[1]; g.areas[0].distance((x, y)).min(g.areas[0].distance((x + a.cx - 1, y + a.cy - 1))) });
        on
    }

    #[test]
    fn a_scale_change_keeps_icons_on_their_monitor() {
        let scales = [1.0, 1.25, 1.5, 1.75, 2.0];
        for (from, to) in scales.iter().flat_map(|&a| scales.map(|b| (a, b))) {
            for (old, g) in pairs(from).iter().zip(pairs(to)) {
                // the cells next to the primary, the first columns, and a full monitor
                let columns: Vec<_> = old.cells.iter().copied().filter(|&c| old.areas[1].distance(c) == 0).collect();
                for saved in [&second(old)[..12], &columns[..12], &columns] {
                    // like layout_grid: first the icons whose cell is there and free, then the others
                    let (mut taken, mut later) = (HashSet::new(), vec![]);
                    for &p in saved {
                        if !g.cell(p).is_some_and(|c| taken.insert(c)) { later.push(p); }
                    }
                    for p in later { assert!(taken.insert(g.fallback(&taken, Some(p)))); }
                    let stayed = taken.iter().filter(|&&c| g.areas[1].distance(c) == 0).count();
                    assert_eq!(stayed, saved.len().min(second(&g).len()), "{} icons, {from} to {to}, second monitor at {:?}", saved.len(), (g.areas[1].l, g.areas[1].t));
                }
            }
        }
        // a new icon takes the first free cell. One from the primary and one from an unplugged monitor take the free cell
        // nearest to their saved place (#1763): on the primary, and on whichever monitor that is
        let g = &pairs(2.0)[0];
        for (saved, to) in [(None, (0, 0)), (Some((40, 0)), (78, 0)), (Some((9000, 0)), (4276, 16))] { assert_eq!(g.fallback(&HashSet::new(), saved), to); }
    }

    #[test]
    fn dragging_by_the_label_to_the_top_of_the_monitor_below() {
        let mut g = single(78, 98, &[(0, 0, 2560, 1424), (320, 1432, 2240, 2472)]);
        g.o = (8, 8);
        // The pointer is 5 px inside the lower work area, but the cell centre is still above it.
        let (from, at) = ((8 + 39, 8 + 60), (8 + 819, 8 + 1437));
        let mut taken = HashSet::new();
        assert_eq!(g.placed_targets(&[(0, 0)], from, at, &mut taken), [(780, 1470)]);
        let next = g.placed_targets(&[(0, 0)], from, at, &mut taken)[0];
        assert!(next.1 >= 1432 && next != (780, 1470));
    }

    #[test]
    fn the_cell_under_the_centre_can_belong_to_the_other_monitor() {
        let mut g = single(78, 98, &[(0, 0, 1920, 1372), (0, 1372, 1920, 2452)]);
        g.o = (8, 8);
        // Grab above the centre and move upward. Only the pointer has crossed the edge.
        let (from, at) = ((8 + 39, 8 + 1470 + 24), (8 + 39, 8 + 1367));
        assert_eq!(g.placed_targets(&[(0, 1470)], from, at, &mut HashSet::new()), [(0, 1274)]);
        assert_eq!(g.placed_targets(&[(0, 1470), (0, 1568)], from, at, &mut HashSet::new()), [(0, 1372), (0, 1470)]);
    }

    #[test]
    fn a_drop_on_a_taken_cell_stays_on_that_monitor() {
        for g in [1.0, 1.25, 1.5, 2.0].into_iter().flat_map(pairs) {
            let a = g.areas[1];
            for c in second(&g) {
                // an icon of the primary with its middle on the middle of the taken cell
                let to = g.placed_targets(&[(0, 0)], (39, 49), (c.0 + a.cx / 2, c.1 + a.cy / 2), &mut [c].into())[0];
                assert!(a.distance(to) == 0 && (to.0 - c.0).abs() + (to.1 - c.1).abs() <= a.cx.max(a.cy), "{c:?} at {}: {to:?}", a.scale);
            }
        }
        // the first column of a 200 % monitor
        let g = &pairs(2.0)[0];
        assert_eq!(g.placed_targets(&[(0, 0)], (39, 49), (2560 + 78, 16 + 98), &mut [(2560, 16)].into()), [(2560, 212)]);
        // a monitor at the window's scale whose edge cuts a column: dropped on that strip
        let g = &pairs(1.0)[0];
        assert_eq!(g.placed_targets(&[(0, 0)], (39, 49), (2565, 49), &mut HashSet::new()), [(2574, 0)]);
    }

    #[test]
    fn far_away_places_do_not_overflow() {
        let g = mixed(72, (117, 147), 0.5, 12);
        for p in [(i32::MIN, i32::MIN), (i32::MAX, i32::MAX), (i32::MIN, 0), (3_000_000, -3_000_000)] {
            assert_eq!(g.cell(p), None);
            assert!(g.cells.contains(&g.free(&HashSet::new(), Some((g.area(p), p)))));
        }
    }

    /// The single-size grid as main has it (#2145), which Grid replaces: columns and rows counted from origin(), the last
    /// column's place kept in `edge`. Only to compare with.
    struct Main { cx: i32, cy: i32, cells: Vec<(i32, i32)>, edge: HashMap<(i32, i32), i32> }

    impl Main {
        fn new(cx: i32, cy: i32, areas: &[(i32, i32, i32, i32)]) -> Main {
            let (mut cells, mut edge) = (vec![], HashMap::new());
            for &(l, t, r, b) in areas {
                let (first, end) = ((l + cx - 1).div_euclid(cx), r.div_euclid(cx));
                let rows = (t + cy - 1).div_euclid(cy)..b.div_euclid(cy);
                for c in first..end {
                    cells.extend(rows.clone().map(|row| (c, row)));
                }
                if first < end && (r - end * cx) * 6 >= cx * 5 {
                    cells.extend(rows.clone().map(|row| (end, row)));
                    edge.extend(rows.map(|row| ((end, row), r - cx)));
                }
            }
            Main { cx, cy, cells, edge }
        }
        fn nearest(&self, (x, y): (i32, i32)) -> (i32, i32) { ((x + self.cx / 2).div_euclid(self.cx), (y + self.cy / 2).div_euclid(self.cy)) }
        fn cell(&self, p: (i32, i32)) -> Option<(i32, i32)> { Some(self.nearest(p)).filter(|c| self.cells.contains(c)) }
        fn at(&self, (c, r): (i32, i32)) -> (i32, i32) { (self.edge.get(&(c, r)).copied().unwrap_or(c * self.cx), r * self.cy) }
        fn free(&self, taken: &HashSet<(i32, i32)>, want: (i32, i32)) -> (i32, i32) {
            self.cells.iter().copied().filter(|c| !taken.contains(c)).min_by_key(|&(c, r)| (c - want.0).pow(2) + (r - want.1).pow(2)).unwrap_or((0, 0))
        }
        /// plan_later as main has it (#2124): click_cell, nearest and free on columns and rows. The cells it gives as px;
        /// `taken` is left as it was.
        fn plan(&self, names: &[String], old: &HashMap<String, (i32, i32)>, later: &[usize], taken: &mut HashSet<(i32, i32)>, pending: Option<(&str, (i32, i32))>) -> Plan {
            let only_new = !later.is_empty() && later.iter().all(|&i| !old.contains_key(&names[i]));
            let is_pending = |i: usize| pending.is_some_and(|(pname, _)| !old.contains_key(&names[i]) && names[i].eq_ignore_ascii_case(pname));
            let order = later.iter().copied().filter(|&i| is_pending(i)).chain(later.iter().copied().filter(|&i| !is_pending(i)));
            let (mut placements, mut new_entries, mut placed) = (vec![], vec![], vec![]);
            for i in order {
                let want = if let Some((_, (x, y))) = pending.filter(|_| is_pending(i)) {
                    Some((x.div_euclid(self.cx), y.div_euclid(self.cy)))
                } else {
                    old.get(&names[i]).map(|&saved_pt| self.nearest(saved_pt))
                };
                let cell = want.map_or_else(|| self.cells.iter().copied().find(|c| !taken.contains(c)).unwrap_or((0, 0)), |w| self.free(taken, w));
                if taken.insert(cell) { placed.push(cell); }
                placements.push((i, self.at(cell)));
                if !old.contains_key(&names[i]) { new_entries.push((names[i].clone(), self.at(cell))); }
            }
            for c in placed { taken.remove(&c); }
            (placements, new_entries, only_new)
        }
    }

    /// What plan_later gives: the placements, what is saved for the new items, and only_new.
    type Plan = (Vec<(usize, (i32, i32))>, Vec<(String, (i32, i32))>, bool);

    #[test]
    fn new_and_displaced_icons_go_where_main_puts_them_at_the_windows_scale() {
        use super::super::place::plan_later;
        let names = ["Saved".to_string(), "New".to_string(), "Other".to_string()];
        let (mut crossed, mut kept) = (0, 0);
        // medium icons at 100 and 150 %, and #1459's own cells
        for (cx, cy) in [(78, 98), (117, 147), (117, 144)] {
            let setups: [&[(i32, i32, i32, i32)]; 4] = [&[(0, 0, 2560, 1500)], &[(0, 0, 1940, 1040)], &[(0, 0, 2560, 1500), (2560, 0, 5130, 1400)], &[(0, 0, 1940, 1040), (-2570, 100, -10, 1500), (0, -1090, 1930, -10)]];
            for areas in setups {
                let (m, g) = (Main::new(cx, cy, areas), single(cx, cy, areas));
                let on = |(x, y): (i32, i32)| areas.iter().position(|&(l, t, r, b)| (l..r).contains(&x) && (t..b).contains(&y));
                let (xs, ys) = (areas.iter().map(|a| a.0).min().unwrap() - 300..areas.iter().map(|a| a.2).max().unwrap() + 300, areas.iter().map(|a| a.1).min().unwrap() - 250..areas.iter().map(|a| a.3).max().unwrap() + 250);
                // two cells of three are taken; then every second one, and all on the monitors other than the primary
                for (step, full) in [(3, false), (2, true)] {
                    let mut taken: HashSet<_> = m.cells.iter().copied().enumerate().filter(|&(i, c)| i % step != 0 || full && on(m.at(c)) != Some(0)).map(|(_, c)| c).collect();
                    let mut taken_px: HashSet<_> = taken.iter().map(|&c| m.at(c)).collect();
                    // plan_later with the cells it took given back, so that every plan starts from the same desktop
                    let mut plan = |old: &HashMap<String, (i32, i32)>, later: &[usize], pending: Option<(&str, (i32, i32))>| -> Plan {
                        let plan = plan_later(&g, &names, old, later, &mut taken_px, pending);
                        for (_, c) in &plan.placements { taken_px.remove(c); }
                        (plan.placements, plan.new_entries, plan.only_new)
                    };
                    for p in xs.clone().step_by(331).flat_map(|x| ys.clone().step_by(283).map(move |y| (x, y))) {
                        // a new item made by a right click at p: the cell under it, or the free one nearest to that on any monitor
                        let there = m.plan(&names, &HashMap::new(), &[1], &mut taken, Some(("new", p)));
                        crossed += usize::from(on(p).is_some() && on(there.0[0].1) != on(p));
                        assert_eq!(plan(&HashMap::new(), &[1], Some(("new", p))), there, "a new item at {p:?}: {cx}x{cy} cells on {areas:?}, one of {step} free");
                        // an icon saved at p that cannot have that place. Main gives it the nearest free cell of all. Here it stays
                        // on its monitor while that is there and has a free cell, which is the same thing on one monitor
                        let old = HashMap::from([(names[0].clone(), p)]);
                        let there = m.plan(&names, &old, &[0], &mut taken, None);
                        let w = m.nearest(p);
                        let same = m.cells.iter().copied().filter(|&c| !taken.contains(&c) && on(p).is_some() && on(m.at(c)) == on(p)).min_by_key(|&(c, r)| (c - w.0).pow(2) + (r - w.1).pow(2));
                        let to = same.map_or(there.0[0].1, |c| m.at(c));
                        kept += usize::from(to != there.0[0].1);
                        assert!(areas.len() > 1 || to == there.0[0].1);
                        assert_eq!(plan(&old, &[0], None), (vec![(0, to)], vec![], false), "an icon saved at {p:?}: {cx}x{cy} cells on {areas:?}, one of {step} free");
                        // all three kinds at once, where the two rules agree: the new item first, the saved icon, a new one without a click
                        if areas.len() > 1 && on(p).is_some() { continue; }
                        let click = (p.0 + 5 * cx / 2, p.1 - 3 * cy / 2);
                        let there = m.plan(&names, &old, &[0, 1, 2], &mut taken, Some(("NEW", click)));
                        assert_eq!(plan(&old, &[0, 1, 2], Some(("NEW", click))), there, "three icons, one saved at {p:?}: {cx}x{cy} cells on {areas:?}, one of {step} free");
                    }
                }
            }
        }
        // both rules were at work: new items that left the clicked monitor, as on main, and saved icons that stayed on theirs
        assert!(crossed > 100 && kept > 4, "{crossed} new items on another monitor, {kept} saved icons kept on their monitor");
    }

    #[test]
    fn monitors_at_the_windows_scale_keep_the_grid_of_main() {
        // medium icons at 100 and 150 % with normal and with large labels (8 DIP more per row), and #1459's own cells
        for (cx, cy) in [(78, 98), (78, 106), (117, 147), (117, 159), (117, 144)] {
            let setups: [&[(i32, i32, i32, i32)]; 4] = [&[(0, 0, 2560, 1500)], &[(0, 0, 1940, 1040)], &[(0, 0, 2560, 1500), (2560, 0, 5130, 1400)], &[(0, 0, 1940, 1040), (-2570, 100, -10, 1500), (0, -1090, 1930, -10)]];
            for areas in setups {
                let (m, g) = (Main::new(cx, cy, areas), single(cx, cy, areas));
                // the same cells, the last columns too, in the order new icons take them
                let places: Vec<_> = m.cells.iter().map(|&c| m.at(c)).collect();
                assert_eq!(g.cells, places, "{cx}x{cy} cells on {areas:?}");
                // an icon saved on any of them comes back to it
                for (&c, &p) in m.cells.iter().zip(&places) { assert_eq!((m.cell(p), g.cell(p)), (Some(c), Some(p)), "{cx}x{cy} cells on {areas:?}"); }
                if areas.len() > 1 { continue; }
                // one monitor: any place gives the same cell, and an icon dropped there the same cell too, also where that
                // one is taken or there is none
                let taken: HashSet<_> = m.cells.iter().copied().skip(1).step_by(3).collect();
                let mut taken_px: HashSet<_> = taken.iter().map(|&c| m.at(c)).collect();
                for p in (-200..2800).step_by(47).flat_map(|x| (-150..1650).step_by(67).map(move |y| (x, y))) {
                    assert_eq!(g.cell(p), m.cell(p).map(|c| m.at(c)), "{cx}x{cy} cells, at {p:?}");
                    let on_main = m.cell(p).filter(|c| !taken.contains(c)).unwrap_or_else(|| m.free(&taken, m.nearest(p)));
                    let here = g.placed_targets(&[(0, 0)], (0, 0), p, &mut taken_px)[0];
                    assert_eq!(here, m.at(on_main), "{cx}x{cy} cells, dropped at {p:?}");
                    taken_px.remove(&here);
                }
            }
        }
    }

    #[test]
    fn the_last_column_is_counted_in_each_monitors_own_cells() {
        // a 100 % window (78x98 cells) and a 2560 px monitor at 150 % right or left of the primary: its own 117 px cells, from
        // its own corner, leave 103 px, so it has a last column. In the window's cells, or counted from origin(), it had none
        for l in [1920, -2560] {
            let g = Grid::new((0, 0), 48, vec![Area::new((0, 0, 1920, 1040), (78, 98), 1.0, 0), Area::new((l, 0, l + 2560, 1552), (78, 98), 1.5, 8)]);
            let (edge, top) = (l + 2560 - 117, 12);
            assert_eq!(g.cells.iter().filter(|c| g.areas[1].distance(**c) == 0 && c.1 == top).count(), 22, "monitor at {l}");
            assert_eq!(g.cell((l + 21 * 117, top)), Some((edge, top)), "monitor at {l}"); // flush with its right edge
            assert_eq!(g.cell((edge, top)), Some((edge, top)), "monitor at {l}"); // a saved icon comes back to it
            assert_eq!(g.cell((l + 20 * 117, top)), Some((l + 2340, top)), "monitor at {l}");
            assert_eq!(g.cell((edge + 60, top + 147)), Some((edge, top + 147)), "monitor at {l}");
            // an icon of the primary dropped on the taken last column goes to the column before it, on that monitor
            assert_eq!(g.placed_targets(&[(0, 0)], (39, 49), (edge + 58, top + 73), &mut [(edge, top)].into()), [(l + 2340, top)], "monitor at {l}");
        }
        // the other way round: a 150 % window and a 2560 px monitor at 100 % right of the primary. Its 78 px cells leave 64 px,
        // too little, though the window's 117 px cells would leave enough
        let g = Grid::new((0, 0), 72, vec![Area::new((0, 0, 2560, 1500), (117, 147), 1.0, 0), Area::new((2560, 0, 5120, 1400), (117, 147), relative_scale(96, 1.5), 12)]);
        assert_eq!(g.cell((2560 - 117, 0)), Some((2560 - 117, 0))); // the primary has one
        assert_eq!(g.cells.iter().filter(|c| c.0 >= 2560 && c.1 == 8).count(), 32);
        assert_eq!(g.cell((5120 - 78, 8)), None);
    }

    #[test]
    fn a_last_column_round_trips_on_a_monitor_with_another_scale() {
        // the sweep of last_column_reaches_the_right_edge for a second monitor with its own cells from its own corner, right
        // and left of the primary: every cell is on its monitor, and an icon saved there comes back to it, also by way of the
        // list, which keeps the icon's place and not the cell's
        let mut with_last = 0;
        for (scale, width, cell) in [2.0 / 3.0, 0.8, 1.5, 2.0].into_iter().flat_map(|s| (300..2600).step_by(7).flat_map(move |w| [76, 78, 92, 117, 138].map(|c| (s, w, c)))) {
            for l in [500, -width - 40] {
                let second = Area::new((l, 20, l + width, 22 + scaled(98, scale)), (cell, 90), scale, 8);
                let g = Grid::new((0, 0), 48, vec![Area::new((0, 0, 500, 90), (cell, 90), 1.0, 0), second]);
                with_last += usize::from(second.last.is_some());
                let on: Vec<_> = g.cells.iter().copied().filter(|&c| second.distance(c) == 0).collect();
                assert_eq!(on.len(), ((width / second.cx) + i32::from(second.last.is_some())) as usize, "{cell} px cells at {scale} on {width} px from {l}");
                for c in on {
                    assert_eq!(g.cell(c), Some(c), "{cell} px cells at {scale} on {width} px from {l}");
                    assert!(c.0 >= second.l && c.0 + second.cx <= second.r, "{cell} px cells at {scale} on {width} px from {l}");
                    assert_eq!((g.icon_cell(g.cell_icon(c)), g.moved(c, (0, 0), None).1), (c, c), "{cell} px cells at {scale} on {width} px from {l}");
                }
            }
        }
        assert!(with_last > 500, "{with_last} monitors with a last column");
    }

    #[test]
    fn a_larger_label_makes_each_monitors_cells_taller_at_its_own_scale() {
        // medium icons: 78x98 DIP cells, 8 DIP taller with large labels (desktop::set_desktop_spacing). The list's cell is
        // in the window's px; a monitor with another scale gets what a desktop at its scale would have
        let px = |v: i32, at: f32| (v as f32 * at).round() as i32;
        for (window, dpi) in [(1.5, 96), (1.0, 144), (1.25, 96), (2.0, 144), (1.5, 144)] {
            for label in [85, 100, 125] {
                let cy = 98 + label_cell_extra(label);
                let a = Area::new((2560, 0, 4480, 1040), (px(78, window), px(cy, window)), relative_scale(dpi, window), 0);
                assert_eq!((a.cx, a.cy), (px(78, dpi as f32 / 96.0), px(cy, dpi as f32 / 96.0)), "labels at {label} %, window at {window}, monitor at {dpi} dpi");
            }
        }
    }

    #[test]
    fn a_label_size_change_keeps_icons_on_their_monitor() {
        // normal to large labels and back, while the desktop runs: the list's cells get 8 DIP taller or lower, so every monitor
        // has other rows, and the reload puts the saved places on them (layout_grid). The primary and a second monitor right,
        // left, above and below it, both with a last column
        let grid = |cy: i32, scale: f32, (x, y): (i32, i32)| Grid::new((0, 0), 48, vec![Area::new((0, 0, 1940, 1040), (78, cy), 1.0, 0), Area::new((x, y, x + 2560, y + 1552), (78, cy), scale, 8)]);
        let on = |g: &Grid, c: (i32, i32)| g.areas.iter().position(|a| a.distance(c) == 0);
        for (scale, at) in [1.0, 1.5, 2.0].into_iter().flat_map(|s| [(1940, 0), (-2560, 0), (0, -1552), (0, 1040)].map(|at| (s, at))) {
            for (from, to) in [(98, 106), (106, 98)] {
                let (old, g) = (grid(from, scale, at), grid(to, scale, at));
                assert_eq!((g.areas[1].cy, g.areas[0].last.is_some(), g.areas[1].last.is_some()), (scaled(to, scale), true, scale == 1.5));
                // two icons of three, so that some rows are full: with taller cells two of them get the same row
                let saved: Vec<_> = old.cells.iter().copied().enumerate().filter(|(i, _)| i % 3 != 2).map(|(_, c)| c).collect();
                let (mut taken, mut later, mut placed) = (HashSet::new(), vec![], vec![]);
                for &p in &saved {
                    match g.cell(p).filter(|c| !taken.contains(c)) {
                        // only the rows changed: an icon keeps its column, the last one too
                        Some(c) => { assert_eq!(c.0, p.0); taken.insert(c); placed.push((p, c)); }
                        None => later.push(p),
                    }
                }
                assert_eq!(later.is_empty(), to < from, "taller cells push some icons out of their row");
                for p in later {
                    let c = g.fallback(&taken, Some(p));
                    assert!(taken.insert(c), "{c:?} is given twice");
                    placed.push((p, c));
                }
                for (p, c) in placed {
                    assert!(g.cells.contains(&c) && on(&g, c) == on(&old, p), "{p:?} went to {c:?}: labels {from} to {to}, second monitor at {scale} from {at:?}");
                }
            }
        }
    }
}
