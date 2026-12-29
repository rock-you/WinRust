//! Dynamic desktop auto-sort. A sorted queue can be appended to at its tail; after the first such append the
//! queue is an ordinary sequence until the user runs a Sort by command again. Outliers (pinned icons) keep
//! their own cells and never take part in the queue order. State lives in desktop-autosort.txt.

use super::{Grid, names, pos, pos_file, save, set_pos, snapshot, spacing};
use crate::*;
use std::{collections::{HashMap, HashSet}, fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rule { pub col: usize, pub asc: bool }
impl Default for Rule { fn default() -> Self { Self { col: 0, asc: true } } }

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Prefs {
    pub enabled: bool, pub rule: Rule,
    /// Outliers and their cells: px from the primary monitor's icon area, like the saved icon positions.
    pub pins: HashMap<String, (i32, i32)>,
    pub manual: bool,
    /// The pins are from `pin` lines: columns and rows of the list's cells, from before monitors had cells of their own.
    slots: bool,
}
impl Prefs {
    /// Pins in columns and rows as px, `cell` being the list's cell size.
    fn pins_in_px(&mut self, cell: (i32, i32)) {
        if std::mem::take(&mut self.slots) { for p in self.pins.values_mut() { *p = (p.0.saturating_mul(cell.0), p.1.saturating_mul(cell.1)); } }
    }
}

fn path() -> PathBuf { pos_file().with_file_name("desktop-autosort.txt") }

pub(crate) fn load() -> Prefs { fs::read_to_string(path()).map(|s| parse(&s)).unwrap_or_default() }

fn store(p: &Prefs) {
    let path = path();
    if let Some(d) = path.parent() { let _ = fs::create_dir_all(d); }
    let _ = fs::write(path, encode(p));
}

pub(crate) fn enabled() -> bool { load().enabled }

/// Turn auto-sort on with a fresh full sort (drop old pins and manual order); returns the rule for SORT_COL/SORT_ASC.
pub(crate) fn enable() -> Rule { let mut p = load(); p.enabled = true; p.pins.clear(); p.manual = false; store(&p); p.rule }
pub(crate) fn disable() { let mut p = load(); p.enabled = false; store(&p); }

/// A desktop Sort by command: remember the rule, drop every outlier and leave the ordinary sequence mode.
pub(crate) fn note_sort(col: Option<usize>, asc: bool) {
    let mut p = load();
    if let Some(col) = col { p.rule = Rule { col, asc }; }
    p.pins.clear();
    p.manual = false;
    store(&p);
}

fn encode(p: &Prefs) -> String {
    let mut s = String::from("# desktop-autosort v1\n");
    s.push_str(if p.enabled { "enabled\t1\n" } else { "enabled\t0\n" });
    s.push_str(&format!("rule\t{}\t{}\n", p.rule.col, u8::from(p.rule.asc)));
    s.push_str(if p.manual { "manual\t1\n" } else { "manual\t0\n" });
    let mut pins: Vec<_> = p.pins.iter().collect();
    pins.sort_by(|a, b| a.0.cmp(b.0));
    // px under a word of their own: an older build skips these lines and does not take them for columns and rows
    let word = if p.slots { "pin" } else { "pin-px" };
    for (name, &(x, y)) in pins { s.push_str(&format!("{word}\t{x}\t{y}\t{name}\n")); }
    s
}

fn parse(text: &str) -> Prefs {
    let mut p = Prefs::default();
    for line in text.lines() {
        let mut f = line.splitn(4, '\t');
        match f.next() {
            Some("enabled") => p.enabled = f.next() == Some("1"),
            Some("manual") => p.manual = f.next() == Some("1"),
            Some("rule") => {
                let col = f.next().and_then(|s| s.parse::<usize>().ok());
                let asc = f.next() == Some("1");
                if let Some(col) = col.filter(|c| *c < 4) { p.rule = Rule { col, asc }; }
            }
            Some(word @ ("pin" | "pin-px")) => {
                let x = f.next().and_then(|s| s.parse::<i32>().ok());
                let y = f.next().and_then(|s| s.parse::<i32>().ok());
                if let (Some(x), Some(y), Some(name)) = (x, y, f.next()) {
                    if !name.is_empty() { p.pins.insert(name.to_owned(), (x, y)); p.slots = word == "pin"; }
                }
            }
            _ => {}
        }
    }
    p
}

/// Desktop namespace rows and the user's home folder are not files of the desktop folder; leave their cells alone.
/// Match their names here so auto-sort works on main without depending on a separate system-icons branch.
fn special(name: &str) -> bool {
    name.starts_with("::{") || winrust_common::is_this_pc_address(name)
        || std::env::var_os("USERPROFILE").is_some_and(|home| home.to_string_lossy().as_ref() == name)
}

/// Sort only the managed desktop icons (no system rows, no outliers) by the remembered rule.
fn sorted_queue(rows: &[Row], rule: Rule, pins: &HashMap<String, (i32, i32)>) -> Vec<String> {
    let mut r: Vec<Row> = rows.iter().filter(|r| !special(&r.name) && !pins.contains_key(&r.name)).cloned().collect();
    listing::sort_rows(&mut r, rule.col, rule.asc, None);
    r.into_iter().map(|x| x.name).collect()
}

/// The dragged set is sorted among itself by the last rule before it is appended to the tail.
fn sorted_chosen(rows: &[Row], chosen: &HashSet<String>, rule: Rule) -> Vec<String> {
    let mut r: Vec<Row> = rows.iter().filter(|r| chosen.contains(&r.name)).cloned().collect();
    listing::sort_rows(&mut r, rule.col, rule.asc, None);
    r.into_iter().map(|x| x.name).collect()
}

/// Stable removal + append: the rest keeps exactly the order it had before.
fn tail_order(queue: &[String], chosen_sorted: &[String]) -> Vec<String> {
    let chosen: HashSet<&str> = chosen_sorted.iter().map(String::as_str).collect();
    let mut out: Vec<String> = queue.iter().filter(|name| !chosen.contains(name.as_str())).cloned().collect();
    out.extend(chosen_sorted.iter().cloned());
    out
}

/// The queue order as it is in the layout now (by grid slot), not as the last rule would order it.
fn queue_from_layout(list: HWND, names: &[String], grid: &Grid, pins: &HashMap<String, (i32, i32)>) -> Vec<String> {
    let mut v: Vec<(usize, String)> = names.iter().enumerate()
        .filter(|(_, name)| !special(name) && !pins.contains_key(*name))
        .filter_map(|(i, name)| grid.cell(pos(list, grid, i)).and_then(|c| grid.cells.iter().position(|x| x == &c)).map(|slot| (slot, name.clone())))
        .collect();
    v.sort_by_key(|(slot, _)| *slot);
    v.into_iter().map(|(_, name)| name).collect()
}

/// Fixed cells do not take part in the queue: system icons (their current slot) and outliers.
fn fixed_cells(list: HWND, names: &[String], grid: &Grid, pins: &HashMap<String, (i32, i32)>) -> HashSet<(i32, i32)> {
    let mut out = HashSet::new();
    for (i, name) in names.iter().enumerate() {
        if special(name) { if let Some(cell) = grid.cell(pos(list, grid, i)) { out.insert(cell); } }
    }
    for (name, &at) in pins { if names.contains(name) { out.extend(grid.cell(at)); } }
    out
}

fn queue_targets(grid: &Grid, queue: &[String], fixed: &HashSet<(i32, i32)>) -> Option<HashMap<String, (i32, i32)>> {
    let mut free = grid.cells.iter().copied().filter(|c| !fixed.contains(c));
    let mut out = HashMap::new();
    for name in queue { out.insert(name.clone(), free.next()?); }
    Some(out)
}

fn write_targets(list: HWND, names: &[String], grid: &Grid, targets: &HashMap<String, (i32, i32)>) -> bool {
    let before = snapshot(list).0;
    for (i, name) in names.iter().enumerate() { if let Some(&cell) = targets.get(name) { set_pos(list, grid, i, cell); } }
    snapshot(list).0 != before
}

/// While auto-sort is on, a right-click-created item holds its clicked cell as a pinned outlier: the queue
/// layout in after_reload then leaves it exactly where it was placed, so creating lands like on an
/// auto-sorted-off desktop. The pin drops with the next enable / Sort by, like every outlier mark.
pub(crate) fn pin_new_item(list: HWND, name: &str, cell: (i32, i32)) {
    let mut p = load();
    if !p.enabled { return; }
    p.pins_in_px(spacing(list));
    p.pins.insert(name.to_owned(), cell);
    store(&p);
}

/// The layout_grid hook: pin the right-click-created item of this pass, when there was one.
pub(crate) fn hold_new_at(list: HWND, pending_name: Option<&str>, new_entries: &[(String, (i32, i32))]) {
    let Some(name) = pending_name else { return };
    // Pin under the entry's own spelling: `p.pins` is looked up by the exact list names, so the pending
    // name's casing would silently miss when it differs.
    if let Some((actual, cell)) = new_entries.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        pin_new_item(list, actual, *cell);
    }
}

/// After a desktop refresh: in rule mode the queue is sorted again; in ordinary sequence mode only its current order is kept.
pub(crate) fn after_reload(list: HWND) {
    let mut p = load();
    if !p.enabled { return; }
    let names = names();
    if names.is_empty() || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != names.len() { return; }
    let grid = Grid::of(list);
    p.pins_in_px(spacing(list));
    let queue = if p.manual { queue_from_layout(list, &names, &grid, &p.pins) } else {
        let rows: Vec<Row> = ST.with_borrow(|st| st.rows.clone());
        sorted_queue(&rows, p.rule, &p.pins)
    };
    let fixed = fixed_cells(list, &names, &grid, &p.pins);
    if let Some(targets) = queue_targets(&grid, &queue, &fixed) {
        if write_targets(list, &names, &grid, &targets) { save(list); }
    }
}

/// Finish a drag while auto-sort is on. A drop on the tail appends; any other blank drop pins the selected outliers.
pub(super) fn after_drop(list: HWND, selected: &[usize], targets: &[(i32, i32)]) -> bool {
    let mut p = load();
    if !p.enabled { return false; }
    let names = names();
    let (n, k) = (names.len(), selected.len());
    if n == 0 || k == 0 || k > n || targets.len() != k || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != n { return false; }
    let chosen: Vec<String> = selected.iter().filter_map(|&i| names.get(i)).cloned().collect();
    if chosen.len() != k || chosen.iter().any(|name| special(name)) { return false; }
    let grid = Grid::of(list);
    p.pins_in_px(spacing(list));
    let mut occupied = vec![false; grid.cells.len()];
    for i in 0..n {
        if let Some(slot) = grid.cell(pos(list, &grid, i)).and_then(|c| grid.cells.iter().position(|x| x == &c)) { occupied[slot] = true; }
    }
    let tail_hit = occupied.iter().position(|used| !*used)
        .is_some_and(|tail| targets.iter().any(|c| grid.cells.iter().position(|x| x == c) == Some(tail)));
    let rows: Vec<Row> = ST.with_borrow(|st| st.rows.clone());
    let chosen_set: HashSet<String> = chosen.iter().cloned().collect();
    let mut queue = if p.manual { queue_from_layout(list, &names, &grid, &p.pins) } else { sorted_queue(&rows, p.rule, &p.pins) };
    if tail_hit {
        let sorted = sorted_chosen(&rows, &chosen_set, p.rule);
        if sorted.len() != k { return false; }
        queue = tail_order(&queue, &sorted);
        for name in &chosen { p.pins.remove(name); }
    } else {
        queue.retain(|name| !chosen_set.contains(name));
        for (&i, &cell) in selected.iter().zip(targets) { p.pins.insert(names[i].clone(), cell); }
    }
    let fixed = fixed_cells(list, &names, &grid, &p.pins);
    let Some(mut dest) = queue_targets(&grid, &queue, &fixed) else { return false; };
    if !tail_hit { for (&i, &cell) in selected.iter().zip(targets) { dest.insert(names[i].clone(), cell); } }
    let changed = write_targets(list, &names, &grid, &dest);
    if tail_hit { p.manual = true; }
    store(&p);
    if changed { save(list); }
    true
}

/// The line between the icons on `a` and `b`, one right above the other in the cells of their monitor: how far the pointer
/// is from it, and its rectangle.
fn gap_line(grid: &Grid, a: (i32, i32), b: (i32, i32), pointer: (i32, i32)) -> Option<(i32, [i32; 4])> {
    let (cx, cy) = grid.area(a).cell_size();
    if b != (a.0, a.1 + cy) { return None; }
    let (x, y, dy) = (a.0 + cx / 2, b.1, (pointer.1 - b.1).abs());
    if (pointer.0 - x).abs() > cx / 2 || dy > (cy / 4).max(8) { return None; }
    let (hw, hh) = ((cx / 3).max(12), (cy / 30).max(2));
    Some((dy, [x - hw, y - hh, x + hw, y + hh]))
}

/// Hovering the blank strip between two vertically adjacent queue icons gives an insertion state:
/// boundary index i means insert before queue[i], plus a line rectangle in desktop coordinates.
pub(super) fn insertion_mark(list: HWND, pointer: (i32, i32)) -> Option<(usize, [i32; 4])> {
    let mut p = load();
    if !p.enabled { return None; }
    let names = names();
    let grid = Grid::of(list);
    p.pins_in_px(spacing(list));
    let queue = queue_from_layout(list, &names, &grid, &p.pins);
    if queue.len() < 2 { return None; }
    let mut chosen = HashSet::new();
    let mut i = -1isize;
    loop {
        i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
        if i < 0 { break; }
        if let Some(name) = names.get(i as usize) { chosen.insert(name.clone()); }
    }
    if chosen.is_empty() { return None; }
    let mut cells: HashMap<&str, (i32, i32)> = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        if let Some(cell) = grid.cell(pos(list, &grid, i)) { cells.insert(name.as_str(), cell); }
    }
    let mut best: Option<(i32, usize, [i32; 4])> = None;
    for i in 1..queue.len() {
        if chosen.contains(&queue[i - 1]) || chosen.contains(&queue[i]) { continue; }
        let (Some(&a), Some(&b)) = (cells.get(queue[i - 1].as_str()), cells.get(queue[i].as_str())) else { continue; };
        if let Some((dy, line)) = gap_line(&grid, a, b, pointer).filter(|&(dy, _)| best.is_none_or(|(d, ..)| dy < d)) { best = Some((dy, i, line)); }
    }
    best.map(|(_, boundary, line)| (boundary, line))
}

/// Insert the chosen set (sorted among itself) at boundary, shifting the suffix; the queue becomes an ordinary sequence.
pub(super) fn after_insert(list: HWND, selected: &[usize], boundary: usize) -> bool {
    let mut p = load();
    if !p.enabled { return false; }
    let names = names();
    let (n, k) = (names.len(), selected.len());
    if n == 0 || k == 0 || k > n || boundary == 0 { return false; }
    let chosen: Vec<String> = selected.iter().filter_map(|&i| names.get(i)).cloned().collect();
    if chosen.len() != k || chosen.iter().any(|name| special(name)) { return false; }
    let grid = Grid::of(list);
    p.pins_in_px(spacing(list));
    let mut queue = queue_from_layout(list, &names, &grid, &p.pins);
    if boundary >= queue.len() { return false; }
    let chosen_set: HashSet<String> = chosen.iter().cloned().collect();
    let at = boundary - queue[..boundary].iter().filter(|name| chosen_set.contains(*name)).count();
    queue.retain(|name| !chosen_set.contains(name));
    let rows: Vec<Row> = ST.with_borrow(|st| st.rows.clone());
    let sorted = sorted_chosen(&rows, &chosen_set, p.rule);
    if sorted.len() != k { return false; }
    queue.splice(at..at, sorted);
    for name in &chosen { p.pins.remove(name); }
    let fixed = fixed_cells(list, &names, &grid, &p.pins);
    let Some(dest) = queue_targets(&grid, &queue, &fixed) else { return false; };
    let changed = write_targets(list, &names, &grid, &dest);
    p.manual = true;
    store(&p);
    if changed { save(list); }
    true
}

#[cfg(test)]
mod tests {
    use super::super::Area;
    use super::*;

    fn names(s: &str) -> Vec<String> { s.split_whitespace().map(str::to_owned).collect() }
    /// One monitor of 3x3 cells of 100x90 px, and with `right` a second one right of it at that scale.
    fn grid(right: Option<f32>) -> Grid {
        let areas = [((0, 0, 300, 270), 1.0)].into_iter().chain(right.map(|s| ((300, 0, 700, 400), s)));
        Grid::new((0, 0), 48, areas.map(|(a, s)| Area::new(a, (100, 90), s, 8)).collect())
    }

    #[test]
    fn prefs_round_trip_with_manual_and_outliers() {
        let p = Prefs { enabled: true, rule: Rule { col: 3, asc: false }, manual: true, pins: HashMap::from([("b.txt".into(), (200, 90)), ("a b".into(), (-100, 360))]), slots: false };
        assert_eq!(parse(&encode(&p)), p);
        assert_eq!(parse("enabled\t1\nrule\t99\t1\n"), Prefs { enabled: true, ..Prefs::default() });
    }

    #[test]
    fn pins_in_columns_and_rows_keep_their_cells() {
        // until the pins are converted they are written back as they were
        let mut p = parse("# desktop-autosort v1\nenabled\t1\npin\t2\t1\tb.txt\npin\t-1\t4\ta b\n");
        assert!(p.slots && encode(&p).contains("pin\t2\t1\tb.txt\n"));
        assert_eq!(parse(&encode(&p)), p);
        p.pins_in_px((100, 90));
        assert_eq!(p.pins, HashMap::from([("b.txt".into(), (200, 90)), ("a b".into(), (-100, 360))]));
        let again = p.clone();
        p.pins_in_px((100, 90)); // px already
        assert_eq!((&p, parse(&encode(&p))), (&again, again.clone()));
        assert!(!encode(&p).contains("\npin\t"), "an older build would take px for columns and rows");
        // the last column, moved left to be flush with the edge (#1459), was the next column
        let g = Grid::new((0, 0), 48, vec![Area::new((0, 0, 290, 270), (100, 90), 1.0, 0)]);
        assert_eq!(g.cell((2 * 100, 90)), Some((190, 90)));
    }

    #[test]
    fn the_insertion_line_follows_the_monitors_cells() {
        let g = grid(Some(1.5));
        assert_eq!(gap_line(&g, (0, 0), (0, 90), (60, 95)), Some((5, [50 - 33, 90 - 3, 50 + 33, 90 + 3])));
        // the monitor at 150 %: 150x135 cells from (300, 12)
        assert_eq!(gap_line(&g, (300, 12), (300, 147), (440, 120)), Some((27, [375 - 50, 147 - 4, 375 + 50, 147 + 4])));
        assert_eq!(gap_line(&g, (300, 12), (300, 147), (440, 113)), None); // too far from the line
        assert_eq!(gap_line(&g, (0, 0), (0, 180), (50, 90)), None); // a free cell between them
        assert_eq!(gap_line(&g, (0, 180), (100, 0), (50, 0)), None); // the next column
    }

    #[test]
    fn the_queue_goes_on_in_the_cells_of_the_next_monitor() {
        let got = queue_targets(&grid(Some(1.5)), &names("A B C D E F G H I J K L"), &HashSet::new()).unwrap();
        for (n, c) in [("I", (200, 180)), ("J", (300, 12)), ("K", (300, 147)), ("L", (450, 12))] { assert_eq!(got[n], c); }
    }

    #[test]
    fn tail_drops_append_without_re_sorting_the_queue() {
        let q = names("A B C D E F");
        let first = tail_order(&q, &names("B E"));
        assert_eq!(first, names("A C D F B E"));
        let second = tail_order(&first, &names("C"));
        assert_eq!(second, names("A D F B E C"));
    }

    #[test]
    fn queue_slots_skip_system_and_outlier_cells() {
        let g = grid(None);
        let occupied = HashSet::from([(0, 0), (100, 90)]);
        let got = queue_targets(&g, &names("A B C D E F G"), &occupied).unwrap();
        let want = [("A", (0, 90)), ("B", (0, 180)), ("C", (100, 0)), ("D", (100, 180)), ("E", (200, 0)), ("F", (200, 90)), ("G", (200, 180))];
        for (n, c) in want { assert_eq!(got[n], c); }
    }

    #[test]
    fn outliers_do_not_join_or_shift_with_the_queue_order() {
        let q = names("A B C D E F");
        let rest: Vec<String> = q.iter().filter(|n| *n != "C").cloned().collect();
        assert_eq!(rest, names("A B D E F"));
        assert_eq!(tail_order(&rest, &names("C")), names("A B D E F C"));
    }

    #[test]
    fn system_rows_are_not_part_of_the_queue() {
        assert!(special(BIN));
        assert!(special("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"));
        assert!(special(winrust_common::THIS_PC));
        if let Some(home) = std::env::var_os("USERPROFILE") { assert!(special(&home.to_string_lossy())); }
        assert!(!special("notes.txt"));
    }
}
