//! Dynamic desktop auto-sort. A sorted queue can be appended to at its tail; after the first such append the
//! queue is an ordinary sequence until the user runs a Sort by command again. Outliers (pinned icons) keep
//! their own cells and never take part in the queue order. State lives in desktop-autosort.txt.

use super::{Grid, names, pos, pos_file, save, set_pos, snapshot};
use crate::*;
use std::{collections::{HashMap, HashSet}, fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rule { pub col: usize, pub asc: bool }
impl Default for Rule { fn default() -> Self { Self { col: 0, asc: true } } }

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Prefs { pub enabled: bool, pub rule: Rule, pub pins: HashMap<String, (i32, i32)>, pub manual: bool }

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
    for (name, &(x, y)) in pins { s.push_str(&format!("pin\t{x}\t{y}\t{name}\n")); }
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
            Some("pin") => {
                let x = f.next().and_then(|s| s.parse::<i32>().ok());
                let y = f.next().and_then(|s| s.parse::<i32>().ok());
                if let (Some(x), Some(y), Some(name)) = (x, y, f.next()) {
                    if !name.is_empty() { p.pins.insert(name.to_owned(), (x, y)); }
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
        .filter_map(|(i, name)| grid.cell(pos(list, i)).and_then(|c| grid.cells.iter().position(|x| x == &c)).map(|slot| (slot, name.clone())))
        .collect();
    v.sort_by_key(|(slot, _)| *slot);
    v.into_iter().map(|(_, name)| name).collect()
}

/// Fixed cells do not take part in the queue: system icons (their current slot) and outliers.
fn fixed_cells(list: HWND, names: &[String], grid: &Grid, pins: &HashMap<String, (i32, i32)>) -> HashSet<(i32, i32)> {
    let mut out = HashSet::new();
    for (i, name) in names.iter().enumerate() {
        if special(name) { if let Some(cell) = grid.cell(pos(list, i)) { out.insert(cell); } }
    }
    for (name, cell) in pins { if names.contains(name) && grid.cells.contains(cell) { out.insert(*cell); } }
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
    for (i, name) in names.iter().enumerate() { if let Some(&cell) = targets.get(name) { set_pos(list, i, grid.at(cell)); } }
    snapshot(list).0 != before
}

/// After a desktop refresh: in rule mode the queue is sorted again; in ordinary sequence mode only its current order is kept.
pub(crate) fn after_reload(list: HWND) {
    let p = load();
    if !p.enabled { return; }
    let names = names();
    if names.is_empty() || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != names.len() { return; }
    let grid = Grid::of(list);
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
    let mut occupied = vec![false; grid.cells.len()];
    for i in 0..n {
        if let Some(slot) = grid.cell(pos(list, i)).and_then(|c| grid.cells.iter().position(|x| x == &c)) { occupied[slot] = true; }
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

/// Hovering the blank strip between two vertically adjacent queue icons gives an insertion state:
/// boundary index i means insert before queue[i], plus a line rectangle in desktop coordinates.
pub(super) fn insertion_mark(list: HWND, pointer: (i32, i32)) -> Option<(usize, [i32; 4])> {
    let p = load();
    if !p.enabled { return None; }
    let names = names();
    let grid = Grid::of(list);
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
        if let Some(cell) = grid.cell(pos(list, i)) { cells.insert(name.as_str(), cell); }
    }
    let mut best: Option<(i32, usize, i32, i32)> = None;
    for i in 1..queue.len() {
        if chosen.contains(&queue[i - 1]) || chosen.contains(&queue[i]) { continue; }
        let (Some(&a), Some(&b)) = (cells.get(queue[i - 1].as_str()), cells.get(queue[i].as_str())) else { continue; };
        if a.0 != b.0 || b.1 != a.1 + 1 { continue; }
        let (x, y) = (grid.at(a).0 + grid.cx / 2, grid.at(b).1);
        let dy = (pointer.1 - y).abs();
        if (pointer.0 - x).abs() <= grid.cx / 2 && dy <= (grid.cy / 4).max(8) && best.is_none_or(|(d, ..)| dy < d) {
            best = Some((dy, i, x, y));
        }
    }
    let (_, boundary, x, y) = best?;
    let (hw, hh) = ((grid.cx / 3).max(12), (grid.cy / 30).max(2));
    Some((boundary, [x - hw, y - hh, x + hw, y + hh]))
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
    use super::*;

    fn names(s: &str) -> Vec<String> { s.split_whitespace().map(str::to_owned).collect() }
    fn grid() -> Grid { Grid::new(100, 90, &[(0, 0, 300, 270)]) }

    #[test]
    fn prefs_round_trip_with_manual_and_outliers() {
        let p = Prefs { enabled: true, rule: Rule { col: 3, asc: false }, manual: true, pins: HashMap::from([("b.txt".into(), (2, 1)), ("a b".into(), (-1, 4))]) };
        assert_eq!(parse(&encode(&p)), p);
        assert_eq!(parse("enabled\t1\nrule\t99\t1\n"), Prefs { enabled: true, ..Prefs::default() });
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
        let g = grid();
        let occupied = HashSet::from([(0, 0), (1, 1)]);
        let got = queue_targets(&g, &names("A B C D E F G"), &occupied).unwrap();
        let want = [("A", (0, 1)), ("B", (0, 2)), ("C", (1, 0)), ("D", (1, 2)), ("E", (2, 0)), ("F", (2, 1)), ("G", (2, 2))];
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
