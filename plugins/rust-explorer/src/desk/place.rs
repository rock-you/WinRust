//! Desktop new-item placement and partial `later` recovery.
//! Pure helpers live here so they can be unit-tested without Win32 windows.

use super::{Grid, origin};
use crate::*;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

thread_local! {
    static PENDING_NEW: RefCell<Option<(String, POINT)>> = const { RefCell::new(None) };
}

/// Record the screen position where a right-click created `name` on the desktop.
pub(crate) fn expect_new_at(name: &str, screen_pt: POINT) {
    PENDING_NEW.with_borrow_mut(|p| *p = Some((name.to_owned(), screen_pt)));
}

/// Consume the pending click position if `names` now contains that item.
pub(super) fn take_pending_area_pt(list: HWND, names: &[String]) -> Option<(String, (i32, i32))> {
    let matches = PENDING_NEW.with_borrow(|p| {
        p.as_ref().is_some_and(|(name, _)| names.iter().any(|n| n.eq_ignore_ascii_case(name)))
    });
    if !matches {
        return None;
    }
    let (name, mut pt) = PENDING_NEW.with_borrow_mut(Option::take)?;
    unsafe { windows_sys::Win32::Graphics::Gdi::ScreenToClient(list, &mut pt); }
    let o = origin();
    Some((name, (pt.x - o.0, pt.y - o.1)))
}

/// The grid cell containing a click at primary-area coordinates `(x, y)`, in the cells of the monitor it is on.
pub(super) fn click_cell(grid: &Grid, p: (i32, i32)) -> (i32, i32) {
    grid.under(p)
}

pub(super) struct LaterPlan {
    pub(super) placements: Vec<(usize, (i32, i32))>,
    pub(super) new_entries: Vec<(String, (i32, i32))>,
    pub(super) only_new: bool,
}

/// Assign cells for items whose saved position could not be used directly (`later`).
/// - A pending right-click-created item is placed first, nearest the clicked cell.
/// - Displaced items that already have a saved position stay nearest that saved position, on its monitor while that
///   is there and has a free cell.
/// - Other new items fill down the columns from the first free cell.
pub(super) fn plan_later(
    grid: &Grid,
    names: &[String],
    old: &HashMap<String, (i32, i32)>,
    later: &[usize],
    taken: &mut HashSet<(i32, i32)>,
    pending: Option<(&str, (i32, i32))>,
) -> LaterPlan {
    let only_new = !later.is_empty() && later.iter().all(|&i| !old.contains_key(&names[i]));
    let is_pending = |i: usize| {
        pending.is_some_and(|(pname, _)| !old.contains_key(&names[i]) && names[i].eq_ignore_ascii_case(pname))
    };
    let mut order = Vec::with_capacity(later.len());
    order.extend(later.iter().copied().filter(|&i| is_pending(i)));
    order.extend(later.iter().copied().filter(|&i| !is_pending(i)));

    let mut placements = Vec::with_capacity(order.len());
    let mut new_entries = Vec::new();
    for i in order {
        let cell = if let Some((_, pt)) = pending.filter(|_| is_pending(i)) {
            grid.near(taken, Some((grid.area(pt), click_cell(grid, pt), false)))
        } else {
            grid.fallback(taken, old.get(&names[i]).copied())
        };
        taken.insert(cell);
        placements.push((i, cell));
        if !old.contains_key(&names[i]) {
            new_entries.push((names[i].clone(), cell));
        }
    }
    LaterPlan { placements, new_entries, only_new }
}

/// The saved form of a layout. A full desktop stacks the icons that no longer fit on the first cell, and the store refuses
/// a layout where two share a position: only one is written for each, the icon that has it saved (`owns`) or else the first.
pub(super) fn layout_text(icons: &[((i32, i32), &str)], owns: impl Fn((i32, i32), &str) -> bool) -> String {
    let mut kept: HashMap<(i32, i32), usize> = HashMap::new();
    for (i, &(p, n)) in icons.iter().enumerate() {
        let k = kept.entry(p).or_insert(i);
        if *k != i && !owns(p, icons[*k].1) && owns(p, n) { *k = i; }
    }
    icons.iter().enumerate().filter(|(i, (p, _))| kept[p] == *i).map(|(_, ((x, y), n))| format!("{x}\t{y}\t{n}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::super::Area;
    use super::*;

    /// One monitor at the window's scale with 100x90 cells. A cell is its top left corner in px, not a column and a row.
    fn grid(area: (i32, i32, i32, i32)) -> Grid {
        Grid::new((0, 0), 48, vec![Area::new(area, (100, 90), 1.0, 0)])
    }

    #[test]
    fn a_desktop_with_more_icons_than_cells_can_be_saved() {
        let g = grid((0, 0, 200, 180)); // four cells
        let names: Vec<String> = (0..7).map(|i| format!("file {i}.txt")).collect();
        let mut taken = HashSet::new();
        let icons: Vec<_> = names.iter().map(|n| { let c = g.free(&taken, None); taken.insert(c); (c, n.as_str()) }).collect();
        let text = layout_text(&icons, |_, _| false);
        assert_eq!(text, "0\t0\tfile 0.txt\n0\t90\tfile 1.txt\n100\t0\tfile 2.txt\n100\t90\tfile 3.txt\n");
        assert!(crate::layouts::is_valid(&text));
        // the first cell is saved for an icon further down the list: those stacked on it do not take its place
        let text = layout_text(&icons, |p, n| p == (0, 0) && n == "file 5.txt");
        assert_eq!(text, "0\t90\tfile 1.txt\n100\t0\tfile 2.txt\n100\t90\tfile 3.txt\n0\t0\tfile 5.txt\n");
        assert!(crate::layouts::is_valid(&text));
    }

    #[test]
    fn click_cell_floors_inside_the_clicked_cell() {
        let g = grid((0, 0, 500, 360));
        assert_eq!(click_cell(&g, (0, 0)), (0, 0));
        assert_eq!(click_cell(&g, (190, 80)), (100, 0));
        assert_eq!(click_cell(&g, (100, 90)), (100, 90));
        assert_eq!(click_cell(&g, (-1, 0)), (-100, 0));
    }

    #[test]
    fn pending_new_item_takes_clicked_cell_even_with_displaced_saved_item() {
        let g = grid((0, 0, 500, 360));
        let names = vec!["OffScreen".to_string(), "New folder".to_string()];
        // OffScreen had a saved position on an unplugged monitor to the right.
        let old = HashMap::from([("OffScreen".to_string(), (900, 180))]);
        let mut taken = HashSet::new();
        let plan = plan_later(&g, &names, &old, &[0, 1], &mut taken, Some(("new folder", (250, 200))));
        assert!(!plan.only_new, "partial later must not claim all items are new");
        assert_eq!(plan.new_entries, vec![("New folder".to_string(), (200, 180))]);
        let pos_of = |idx: usize| plan.placements.iter().find(|&&(i, _)| i == idx).unwrap().1;
        assert_eq!(pos_of(1), (200, 180), "new item lands in the clicked cell");
        assert_eq!(pos_of(0), (400, 180), "displaced item stays nearest its saved position");
    }

    #[test]
    fn pending_new_item_uses_nearest_free_cell_when_clicked_cell_is_taken() {
        let g = grid((0, 0, 500, 360));
        let names = vec!["New.txt".to_string()];
        let old = HashMap::new();
        let mut taken = HashSet::from([(200, 90)]);
        let plan = plan_later(&g, &names, &old, &[0], &mut taken, Some(("New.txt", (240, 120))));
        assert!(plan.only_new);
        assert_eq!(plan.placements, vec![(0, (100, 90))]);
        assert_eq!(plan.new_entries, vec![("New.txt".to_string(), (100, 90))]);
    }

    /// A 1920x1040 primary at the window's scale with 78x98 cells and, at x = `l`, a 2560x1552 monitor at 150 %: its cells
    /// are 117x147 from its own corner, the first row 12 px down, and the 103 px left at its right edge are a last column.
    fn mixed(l: i32) -> Grid {
        Grid::new((0, 0), 48, vec![Area::new((0, 0, 1920, 1040), (78, 98), 1.0, 0), Area::new((l, 0, l + 2560, 1552), (78, 98), 1.5, 8)])
    }

    /// Where a new item made by a right click at `pt` goes. That place is also what is saved for it. `taken` is left as
    /// it was, here and in `displaced`.
    fn new_at(g: &Grid, taken: &mut HashSet<(i32, i32)>, pt: (i32, i32)) -> (i32, i32) {
        let plan = plan_later(g, &["New".to_string()], &HashMap::new(), &[0], taken, Some(("new", pt)));
        assert_eq!((plan.only_new, &plan.new_entries), (true, &vec![("New".to_string(), plan.placements[0].1)]));
        taken.remove(&plan.placements[0].1);
        plan.placements[0].1
    }

    /// Where an icon saved at `saved` goes when it cannot have that place. Nothing new is saved for it.
    fn displaced(g: &Grid, taken: &mut HashSet<(i32, i32)>, saved: (i32, i32)) -> (i32, i32) {
        let plan = plan_later(g, &["Old".to_string()], &HashMap::from([("Old".to_string(), saved)]), &[0], taken, None);
        assert!(!plan.only_new && plan.new_entries.is_empty());
        taken.remove(&plan.placements[0].1);
        plan.placements[0].1
    }

    #[test]
    fn new_item_lands_under_the_click_on_a_monitor_with_another_scale() {
        let mut none = HashSet::new();
        for l in [1920, -2560] {
            let g = mixed(l);
            // 4 columns and 2 rows into that monitor's own cells. The window's 78x98 cells from origin() lie elsewhere
            let cell = (l + 4 * 117, 12 + 2 * 147);
            for click in [cell, (cell.0 + 116, cell.1 + 146), (cell.0 + 60, cell.1 + 100)] {
                assert_eq!((click_cell(&g, click), new_at(&g, &mut none, click)), (cell, cell), "monitor at {l}, click at {click:?}");
            }
            assert_eq!(new_at(&g, &mut none, (cell.0 + 117, cell.1 + 147)), (cell.0 + 117, cell.1 + 147), "monitor at {l}");
            // right of its 21 full columns: the last column, flush with its right edge (#1459)
            assert_eq!(new_at(&g, &mut none, (l + 21 * 117 + 50, 12 + 70)), (l + 2560 - 117, 12), "monitor at {l}");
            // above its first row there is no cell: the first row
            assert_eq!(new_at(&g, &mut none, (l + 300, 5)), (l + 2 * 117, 12), "monitor at {l}");
            // the clicked cell is taken: the nearest free one, counted in that monitor's cells
            assert_eq!(new_at(&g, &mut [cell].into(), (cell.0 + 60, cell.1 + 100)), (cell.0 - 117, cell.1), "monitor at {l}");
        }
        // as on main, the nearest free cell can be on the monitor next to it. Right of the primary: the clicked cell in the
        // first column and the three around it are taken, and the primary's last column is nearer than a diagonal step
        let c = (1920, 12 + 2 * 147);
        assert_eq!(new_at(&mixed(1920), &mut [c, (c.0, c.1 - 147), (c.0, c.1 + 147), (c.0 + 117, c.1)].into(), (c.0 + 5, c.1 + 5)), (1794, 294));
        // left of the primary: the taken cell is in the last column, which counts as a whole cell away from its neighbor,
        // and the primary's first column begins right behind it
        assert_eq!(new_at(&mixed(-2560), &mut [(-117, 306)].into(), (-50, 311)), (0, 294));
    }

    #[test]
    fn displaced_icon_finds_a_free_cell_in_the_cells_of_each_monitor() {
        for l in [1920, -2560] {
            let g = mixed(l);
            let cell = (l + 4 * 117, 12 + 2 * 147);
            // its cell on the 150 % monitor is taken: the nearest free one there, counted in that monitor's cells
            assert_eq!(displaced(&g, &mut [cell].into(), cell), (cell.0 - 117, cell.1), "monitor at {l}");
            // that monitor is full: the nearest free cell of all, which is the primary's column next to it
            let mut full: HashSet<_> = g.cells.iter().copied().filter(|c| (l..l + 2560).contains(&c.0)).collect();
            assert_eq!(displaced(&g, &mut full, cell), (if l > 0 { 1794 } else { 0 }, 294), "monitor at {l}");
            // saved on a monitor that is gone, 900 px beyond the far edge of this one: the nearest free cell of all, in
            // this monitor's last or first column and in its own rows
            let (gone, to) = if l > 0 { ((l + 2560 + 900, 500), (l + 2560 - 117, 453)) } else { ((l - 900, 500), (l, 453)) };
            assert_eq!(displaced(&g, &mut HashSet::new(), gone), to, "monitor at {l}");
        }
        // where a new item would go to the primary (the test above), a saved icon stays on its monitor: a diagonal step
        let c = (1920, 12 + 2 * 147);
        assert_eq!(displaced(&mixed(1920), &mut [c, (c.0, c.1 - 147), (c.0, c.1 + 147), (c.0 + 117, c.1)].into(), c), (c.0 + 117, c.1 - 147));
        // and on the primary it takes the free cell nearest to its saved place, not the first free one of the desktop
        assert_eq!(displaced(&mixed(1920), &mut [(780, 490)].into(), (790, 480)), (702, 490));
        // an icon of the primary stays on the primary too, though a cell of the monitor left of it is nearer
        assert_eq!(displaced(&mixed(-2560), &mut [(0, 294), (0, 196), (0, 392), (78, 294)].into(), (0, 294)), (78, 196));
    }

    #[test]
    fn every_placement_is_a_free_cell_of_a_monitor_at_any_scale() {
        for (l, scale) in [1920, -2560].into_iter().flat_map(|l| [2.0 / 3.0, 1.25, 1.5, 2.0].map(|s| (l, s))) {
            let g = Grid::new((0, 0), 48, vec![Area::new((0, 0, 1920, 1040), (78, 98), 1.0, 0), Area::new((l, 0, l + 2560, 1552), (78, 98), scale, 8)]);
            let on = |(x, y): (i32, i32)| [(0, 1920, 1040), (l, l + 2560, 1552)].iter().position(|&(left, r, b)| (left..r).contains(&x) && (0..b).contains(&y));
            // two cells of three are taken
            let mut taken: HashSet<_> = g.cells.iter().copied().enumerate().filter(|(i, _)| i % 3 != 0).map(|(_, c)| c).collect();
            for p in (-2900..4800).step_by(331).flat_map(|x| (-300..1800).step_by(283).map(move |y| (x, y))) {
                let (new, old, under) = (new_at(&g, &mut taken, p), displaced(&g, &mut taken, p), click_cell(&g, p));
                for c in [new, old] {
                    // a cell wholly on a monitor, free, and an icon saved there comes back to it
                    assert!(g.cells.contains(&c) && !taken.contains(&c) && g.cell(c) == Some(c), "{c:?} for {p:?}: second monitor at {scale} from {l}");
                }
                // a click in a free cell gives that cell, and a saved icon stays on the monitor its place is on
                assert!(new == under || taken.contains(&under) || !g.cells.contains(&under), "{new:?} for a click at {p:?}: second monitor at {scale} from {l}");
                assert!(on(p).is_none() || on(old) == on(p), "{old:?} for an icon saved at {p:?}: second monitor at {scale} from {l}");
            }
        }
    }
}
