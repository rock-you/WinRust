//! rust-explorer: reading a folder into rows, sorting and grouping them.
//! (split out of main.rs; shares its items through `super::*`).
#[cfg(test)]
pub(super) use icon_groups::fill_icon_groups;
pub(super) use icon_groups::fill_icon_groups_at;
#[cfg(test)]
pub(super) use rows::rows_of;

mod folder_path;
mod group;
mod icon_groups;
mod load;
mod locked;
pub(super) mod pictures;
mod poll;
mod reader;
mod refresh;
mod rows;
mod select;
pub(crate) mod size_watch;

use super::*;
pub(super) use group::{
    bucket, bucket_refresh, group_titles, insert_headers, number_types, sort_and_regroup, toggle_collapse,
    toggle_icon_group,
};
#[cfg(test)]
pub(super) use group::{bucket_of_day, BCTX, BucketCtx};
pub(super) use icon_groups::{icon_group_label, sync_group_state};
pub(crate) use icon_groups::has_visible_group_outside;
pub(super) use load::{load, relist};
pub(super) use reader::{Answer, answered, go, go_tab, front, go_then, loading, on_worker, start, reload, reload_kept, reload_then, reopen};
pub(super) use refresh::{in_use, refresh_if_changed};
pub(super) use rows::{
    calc_dir_folder_sizes, changed_at, date_text, desk_rows_changed, folder_names_for,
    maybe_auto_calc_folder_sizes, resort_by_column, size_text, sort_column,
    type_text,
};
pub(super) use select::{apply_selection, list_view, select_paths, selected, set_selection};
pub(crate) use select::{chosen, rename_row, small_columns};
pub(super) use winrust_common::files::name_key;

/// Sorts by a key made once per item; equal ones keep their order, both ways.
pub(super) fn sort_by<T, K: Ord>(v: &mut [T], asc: bool, key: impl Fn(&T) -> K) {
    if asc { v.sort_by_cached_key(key) } else { v.sort_by_cached_key(|x| std::cmp::Reverse(key(x))) }
}

/// Key of the Type column, as Explorer orders it: the localized type name ("Папка с файлами", "Файл TXT"), then
/// the extension (case-blind, so .txt and .TXT are one type), then the name in Windows' logical order.
pub(super) fn type_key(name: &str, dir: bool) -> (String, String, Vec<u8>) {
    let file = name.rsplit('\\').next().unwrap_or(name);
    let ext = match file.rsplit_once('.') {
        Some((stem, e)) if !stem.is_empty() && !e.is_empty() => e.to_uppercase(),
        _ => String::new(),
    };
    (type_text(name, dir), ext, name_key(file))
}

/// Column of `sort_rows` for the desktop "Sort icons by" menu item: 8 name, 9 date, 10 size, 12 type.
/// 11 ("Arrange icons") has none: it keeps the order the icons have now.
pub(super) fn desk_sort_col(id: i32) -> Option<usize> {
    match id {
        8 => Some(0),
        9 => Some(1),
        10 => Some(3),
        12 => Some(2),
        _ => None,
    }
}

/// Folders first (unless "Folders first" is off in the folder's menu, #162); inside each group by the column (0 name, 1 modified, 2 type, 3 size, 4 availability), ties by name.
/// With `by` the rows are then ordered by date bucket or by type, so each heading is followed by its files.
pub(crate) fn sort_rows(rows: &mut [Row], col: usize, asc: bool, by: Option<Group>) {
    fn key(r: &Row) -> &str { r.name.rsplit('\\').next().unwrap_or("") }
    let mixed = !desk() && (mixed_marker().exists() || (col == 3 && winrust_common::reg::get_dword(r"HKCU\Software\WinRust\Enhancements", "MixedBySize").unwrap_or(0) != 0));
    // by name first: each later sort keeps the order of the rows that are equal for it
    if col != 2 { sort_by(rows, asc || (1..=4).contains(&col), |r| name_key(key(r))); } // the type key has the name in it
    match col {
        1 => sort_by(rows, asc, |r| r.shown_time()),
        2 => sort_by(rows, asc, |r| type_key(&r.name, r.dir)),
        3 => sort_by(rows, asc, |r| if r.size == SIZE_UNKNOWN { 0 } else { r.size }),
        4 => sort_by(rows, asc, |r| r.avail),
        _ => {}
    }
    if !mixed { rows.sort_by_key(|r| !r.dir); }

    // the groups are contiguous (the stable sort keeps the order above inside each one)
    match by {
        Some(Group::Date) => {
            bucket_refresh();
            rows.sort_by(|a, b| bucket(a.shown_time()).cmp(&bucket(b.shown_time())));
            for r in rows { r.grp = bucket(r.shown_time()); }
        }
        Some(Group::Type) => {
            rows.sort_by_cached_key(|r| (!mixed && !r.dir, type_text(&r.name, r.dir)));
            number_types(rows);
        }
        None => for r in rows { r.grp = -1; }
    }
}

/// The file is there = the option is on.
pub(super) fn flip_marker(k: &Path) {
    if k.exists() { let _ = fs::remove_file(k); } else { if let Some(d) = k.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(k, "1"); }
}

/// One window, every folder a tab of it (#313).
pub(super) fn single_marker() -> PathBuf { mixed_marker().with_file_name("single-window") }

pub(super) fn auto_sizes_marker() -> PathBuf { mixed_marker().with_file_name("auto-folder-sizes") }

pub(super) fn mixed_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("rust-explorer").join("folders-mixed") }

/// "Open .zip files with the default app" (the folder menu switch, #1788): the marker is absent by default, so a .zip opens like a folder.
pub(super) fn zip_default_marker() -> PathBuf { mixed_marker().with_file_name("zip-default-app") }

pub(super) fn zip_default_app() -> bool { zip_default_marker().exists() }

/// "Show the full Windows menu on right-click" (#1425): the marker is absent by default, so the short menu comes first.
pub(super) fn full_menu_marker() -> PathBuf { mixed_marker().with_file_name("full-menu") }

pub(super) fn group_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\group-by-date") }

/// The user turned date grouping off in Downloads (the menu switch there): without this Downloads is grouped like Explorer's.
pub(super) fn group_off_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\group-by-date-off") }

/// Present: the folders are grouped by type (#1349); Downloads has a marker of its own, as for the date.
pub(super) fn group_type_marker(downloads: bool) -> PathBuf { group_marker().with_file_name(if downloads { "group-by-type-downloads" } else { "group-by-type" }) }

/// What the rows of a folder window are gathered by: one of these or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group { Date, Type }

/// The grouping the markers stand for. `date`: the date marker is there ("off" in Downloads, "on" elsewhere).
pub(super) fn group_of_markers(downloads: bool, date: bool, by_type: bool) -> Option<Group> {
    if by_type { Some(Group::Type) } else if downloads != date { Some(Group::Date) } else { None }
}

/// The other way round: which of the two markers (date, type) have to exist for `by`.
#[cfg(test)]
pub(super) fn markers_of_group(downloads: bool, by: Option<Group>) -> (bool, bool) {
    (downloads != (by == Some(Group::Date)), by == Some(Group::Type))
}

pub(super) fn downloads_dir() -> Option<PathBuf> {
    thread_local!(static DIR: std::cell::OnceCell<Option<PathBuf>> = const { std::cell::OnceCell::new() });
    DIR.with(|d| d.get_or_init(|| sh::known_dir(&windows::Win32::UI::Shell::FOLDERID_Downloads)).clone())
}

pub(super) fn same_path(a: &str, b: &str) -> bool { a.trim_end_matches(['\\', '/']).to_lowercase() == b.trim_end_matches(['\\', '/']).to_lowercase() }

fn norm_group_key(dir: &Path) -> String {
    dir.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase()
}

fn folder_groups_file() -> PathBuf {
    mixed_marker().with_file_name("folder-groups.txt")
}

struct GroupCache {
    map: std::collections::HashMap<String, Option<Group>>,
    stamp: Option<(u64, u64)>,
}

static GROUP_CACHE: std::sync::OnceLock<std::sync::Mutex<GroupCache>> = std::sync::OnceLock::new();

fn group_file_stamp(f: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(f).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64))
}

fn parse_folder_groups(text: &str) -> std::collections::HashMap<String, Option<Group>> {
    let mut map = std::collections::HashMap::new();
    for line in text.lines() {
        let Some((kind, path)) = line.split_once('\t') else { continue };
        let val = match kind.trim() {
            "date" => Some(Group::Date),
            "type" => Some(Group::Type),
            "none" => None,
            _ => continue,
        };
        let key = path.trim().trim_end_matches(['\\', '/']).to_lowercase();
        if !key.is_empty() { map.insert(key, val); }
    }
    map
}

fn format_folder_groups(map: &std::collections::HashMap<String, Option<Group>>) -> String {
    let mut items: Vec<(&String, &Option<Group>)> = map.iter().collect();
    items.sort_by(|a, b| a.0.cmp(b.0));
    let mut out = String::new();
    for (k, v) in items {
        let tag = match v { Some(Group::Date) => "date", Some(Group::Type) => "type", None => "none" };
        out.push_str(tag);
        out.push('\t');
        out.push_str(k);
        out.push('\n');
    }
    out
}

fn saved_folder_group(dir: &Path) -> Option<Option<Group>> {
    let cache = GROUP_CACHE.get_or_init(|| std::sync::Mutex::new(GroupCache { map: Default::default(), stamp: None }));
    let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
    let f = folder_groups_file();
    let s = group_file_stamp(&f);
    if g.stamp != s {
        let text = fs::read_to_string(&f).unwrap_or_default();
        g.map = parse_folder_groups(&text);
        g.stamp = s;
    }
    g.map.get(&norm_group_key(dir)).copied()
}

/// The headings the rows of `dir` are shown under: per-folder override first, then Windows ShellBags,
/// else Downloads grouped by date and global markers as fallback.
pub(super) fn group_by(dir: &Path) -> Option<Group> {
    if cfg!(test) || desk() || this_pc(dir) || ui::searching() { return None; }
    if sh::is_portable(&dir.to_path_buf()) { return None; }
    if let Some(saved) = saved_folder_group(dir) { return saved; }
    if let Some(bag_grp) = shellbags::for_dir(dir).and_then(|b| b.group) { return bag_grp; }
    let downloads = is_downloads(dir);
    group_of_markers(downloads, if downloads { group_off_marker() } else { group_marker() }.exists(), group_type_marker(downloads).exists())
}

pub(super) fn is_downloads(dir: &Path) -> bool {
    downloads_dir().is_some_and(|d| same_path(&dir.to_string_lossy(), &d.to_string_lossy()))
}

/// The "Group by date" and "Group by type" switches of the folder menu: picks `by` for this folder,
/// or turns grouping off when it is on already (saved per-folder in `folder-groups.txt`).
pub(super) fn flip_group(dir: &Path, by: Group) {
    let next = (group_by(dir) != Some(by)).then_some(by);
    let cache = GROUP_CACHE.get_or_init(|| std::sync::Mutex::new(GroupCache { map: Default::default(), stamp: None }));
    let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
    let f = folder_groups_file();
    let s = group_file_stamp(&f);
    if g.stamp != s {
        g.map = parse_folder_groups(&fs::read_to_string(&f).unwrap_or_default());
        g.stamp = s;
    }
    g.map.insert(norm_group_key(dir), next);
    if let Some(p) = f.parent() { let _ = fs::create_dir_all(p); }
    let tmp = f.with_file_name(format!("folder-groups.{}.tmp", std::process::id()));
    if fs::write(&tmp, format_folder_groups(&g.map)).and_then(|_| fs::rename(&tmp, &f)).is_ok() {
        g.stamp = group_file_stamp(&f);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}
