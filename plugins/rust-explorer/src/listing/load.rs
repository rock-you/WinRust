//! rust-explorer: loading folder rows, and row-diff tests.

use super::rows::{changed_at, maybe_auto_calc_folder_sizes, rows_of};
use super::select::list_view;
use super::{fill_icon_groups_at, folder_path, group_by, group_titles, insert_headers, pictures, sync_group_state};
use crate::*;
#[cfg(test)]
use super::rows::{folder_names_for, rows_changed_from, rows_differ};

/// Reads `dir` here and now and shows it.
pub(crate) fn load(h: HWND, dir: PathBuf) { load_with(h, folder_path::normalize(dir), None); }

/// `load` with the rows a worker read, in the order `sort`.
pub(super) fn load_read(h: HWND, dir: PathBuf, seen: Option<std::time::SystemTime>, sort: (usize, bool), rows: Vec<Row>) {
    load_with(h, dir, Some((seen, sort, rows)));
}

/// Another view of the folder or the search results on screen: the rows are laid out anew, the disk is not read.
pub(crate) fn relist(h: HWND) {
    if ui::searching() { return relist_hits(h); }
    let dir = cur_dir();
    if desk() || this_pc(&dir) || is_home(&dir) || dir.as_os_str().is_empty() { return load(h, dir); }
    let mut rows: Vec<Row> = ST.with_borrow_mut(|st| {
        let State { rows, hidden, .. } = st;
        rows.drain(..).chain(hidden.iter_mut().flat_map(std::mem::take)).filter(|r| !r.hdr).collect()
    });
    for r in &mut rows {
        if r.thumb == -1 { r.thumb = -2; } // in-flight asks belonged to old indices; completed slots (>= 0) survive same-list relists
        r.icon = r.icon.max(-1);
    }
    sort_rows(&mut rows, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed), group_by(&dir)); // the folded ones too
    load_rows(h, dir, SEEN_CHANGE.get(), rows, false);
}

thread_local! {
    /// Last directory published to `shellwin::navigated` for this window; prevents `show_loading` from suppressing
    /// registration when real rows arrive while still skipping redundant Shell IPC on same-dir relists/zooms.
    static SHELL_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn notify_shell_if_needed(network_refresh: bool, dir: &Path, notify: impl FnOnce() -> bool) -> bool {
    if network_refresh { return false; }
    if SHELL_DIR.with_borrow(|last| last.as_deref() == Some(dir)) { return false; }
    if notify() {
        SHELL_DIR.with_borrow_mut(|last| *last = Some(dir.to_path_buf()));
        true
    } else {
        SHELL_DIR.with_borrow_mut(|last| *last = None);
        false
    }
}

type Ready = (Option<std::time::SystemTime>, (usize, bool), Vec<Row>);

fn load_with(h: HWND, dir: PathBuf, ready: Option<Ready>) {
    let moved = ST.with_borrow(|st| st.dir != dir);
    if moved || ui::searching() { wm::NETWORK_NAV.bump(); } // hits still on their way must not take the folder's place
    let seen = ready.as_ref().map_or_else(|| changed_at(&dir), |r| r.0); // taken before reading, so a change in between is not missed
    let sort = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
    let set_sort = |(col, asc)| { SORT_COL.store(col, Relaxed); SORT_ASC.store(asc, Relaxed); };
    let view_before = { let (t, s) = viewmode::current_view(); (s, t) };
    if !desk() {
        let (folder_sort, folder_view) = folders::for_dir(&dir); // each folder has its own sort and view
        set_sort(folder_sort);
        // a view picked in an archive is not remembered: it stays until the window goes elsewhere
        if moved || !in_zip() {
            apply_folder_view(folder_view.1, folder_view.0);
        }
        if moved { remember_scroll(); }
        clear_search_live();
        ui::set_search(None); // a folder again: the pill shows its path, and rows group again
        ui::place_edit(ST.with_borrow(|st| st.tab));
    }
    let rows = match ready {
        Some((_, sort, mut rows)) => {
            let now = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
            if now != sort && !is_home(&dir) { sort_rows(&mut rows, now.0, now.1, group_by(&dir)); } // a header was clicked meanwhile
            Some(rows)
        }
        None => rows_of(&dir),
    };
    let Some(rows) = rows else {
        set_sort(sort);
        apply_folder_view(view_before.0, view_before.1);
        return
    };
    if moved && !desk() { folders::visited(&dir); }
    load_rows(h, dir, seen, rows, false);
}

/// Shows `rows` of another folder, sorted by `sort`: the second half of `load`, for rows read on a worker.
pub(super) fn show_folder(h: HWND, dir: PathBuf, seen: Option<std::time::SystemTime>, rows: Vec<Row>, sort: (usize, bool)) {
    folders::visited(&dir);
    show(h, dir, seen, rows, sort, false);
}

/// An empty list in place of `dir`, whose rows are still being read; the disk is not asked for anything.
pub(super) fn show_loading(h: HWND, dir: PathBuf) {
    let sort = folders::for_dir(&dir).0;
    show(h, dir, None, vec![], sort, true);
}

fn show(h: HWND, dir: PathBuf, seen: Option<std::time::SystemTime>, rows: Vec<Row>, sort: (usize, bool), quiet: bool) {
    SORT_COL.store(sort.0, Relaxed);
    SORT_ASC.store(sort.1, Relaxed);
    remember_scroll();
    clear_search_live();
    ui::set_search(None);
    ui::place_edit(ST.with_borrow(|st| st.tab));
    let (thumbs, size) = folders::for_dir(&dir).1; // each folder has its own view
    apply_folder_view(size, thumbs);
    load_rows(h, dir, seen, rows, quiet);
}

pub(super) fn load_rows(h: HWND, dir: PathBuf, seen: Option<std::time::SystemTime>, mut rows: Vec<Row>, network_refresh: bool) {
    super::reader::loaded();
    ui::smooth_scroll::cancel_all();
    let from = cur_dir(); // going up from it selects the folder we were in (#879)
    sync_group_state(); // the icon list's own folds are about to be rebuilt or hidden
    let (same, thumbs, prev_collapsed, old_active) = ST.with_borrow(|st| (st.dir == dir, st.thumbs, st.collapsed.clone(), st.list));
    if !same { navigate::zoom::cancel_pending(h); }
    let collapsed = if same { prev_collapsed } else { Default::default() };
    let home_page = is_home(&dir);
    let by = if home_page { None } else { group_by(&dir) };
    let list_mode = thumbs && viewmode::list() && !this_pc(&dir);
    let grouped_icons = thumbs && !list_mode && (by.is_some() || home_page);
    let smart_sizes = smart::enabled() && can_calc_folder_sizes(&dir);
    // A background read could have filled these from the timestamp cache just before Enable.
    if smart_sizes {
        for row in rows.iter_mut().filter(|r| r.dir && !r.hdr) { row.size = SIZE_UNKNOWN; }
    }
    let groups = if home_page { home::group_titles() } else { group_titles(&rows, by) };
    let _frozen = (!same && !desk()).then(|| ui::freeze(h)).flatten(); // another folder comes up in one piece
    let mut hidden = if grouped_icons || list_mode { vec![] } else { insert_headers(&mut rows, &groups, &collapsed) };
    SEEN_CHANGE.set(seen);
    if !desk() { before_load(same); } else { crate::shell_badges::forget_answers(); }
    ABSORB_POLLS.set(0);
    if !desk() { unsafe { SetWindowTextW(h, w(&address_text(&dir)).as_ptr()) }; }
    // Capture grouped icon scroll origin BEFORE list_view/LVM_SETVIEW can reset it (#3611).
    let keep_group_y = if !desk() && same && grouped_icons && old_active == ST.with_borrow(|st| st.glist) {
        let mut p = POINT { x: 0, y: 0 };
        (put(old_active, LVM_GETORIGIN, 0, &mut p as *mut _ as isize) != 0).then_some(p.y)
    } else {
        None
    };
    // before the rows change: anything below may repaint the list, and a picture asked for then under the old
    // listing's number was dropped on arrival while its row stayed "asked", blank until Refresh
    let (target_list, target_himl) = ST.with_borrow(|st| {
        if grouped_icons { (st.glist, st.ghiml) } else { (st.main_list, st.himl) }
    });
    let img_count = if target_himl != 0 { unsafe { ImageList_GetImageCount(target_himl as _) } } else { 0 };
    let keep_slots = same && thumbs && !viewmode::compact_icon() && !desk() && old_active == target_list && img_count > 0;
    if keep_slots {
        pictures::keep(&mut rows);
        for r in rows.iter_mut().chain(hidden.iter_mut().flatten()) {
            if r.thumb >= img_count { r.thumb = -2; }
        }
    } else {
        reset_thumbs();
        for r in rows.iter_mut().chain(hidden.iter_mut().flatten()) { r.thumb = -2; }
    }
    if !same || smart_sizes { cancel_dir_sizes(); }
    let (list, main_list, glist, tab, edit, active, n) = ST.with_borrow_mut(|st| {
        if let Some(t) = st.tabs.get_mut(st.active) { t.set_dir(dir.clone()); }
        st.dir = dir.clone(); st.rows = rows; st.labels.clear(); st.groups = groups; st.hidden = hidden; st.collapsed = collapsed;
        st.grouped_icons = grouped_icons;
        st.list = if grouped_icons { st.glist } else { st.main_list };
        if !NAV.load(Relaxed) { st.hist.visit(dir.clone()); }
        (st.list, st.main_list, st.glist, st.tab, st.edit, st.active, st.rows.len())
    });
    ui::reset_hover();
    let _guard_main = ui::layout_guard(main_list);
    let _guard_group = ui::layout_guard(glist);
    if !desk() {
        unsafe {
            if grouped_icons { ShowWindow(main_list, SW_HIDE); ShowWindow(glist, SW_SHOW); }
            else { ShowWindow(glist, SW_HIDE); ShowWindow(main_list, SW_SHOW); }
            if old_active != list && GetFocus() == old_active { SetFocus(list); }
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(h, &mut cr);
            ui::layout_children(cr.right, cr.bottom);
        }
    }
    unsafe { SetWindowTextW(edit, w(&address_text(&dir)).as_ptr()) };
    if !desk() { list_view(list, this_pc(&dir)); if !thumbs { unsafe { ui::measure_columns(main_list, same) }; } ui::place_edit(tab); }
    tab_text(tab, active, &label(&dir), false);
    ui::nav_follow();
    ui::nav_dirty(); // the pane highlights where we are
    if desk() {
        put(list, LVM_DELETEALLITEMS, 0, 0);
        desk::fill(list, n);
        desk::autosort::after_reload(list);
    } else if grouped_icons {
        unsafe { fill_icon_groups_at(list, keep_group_y); }
    } else if same {
        let mut none: LVITEMW = unsafe { std::mem::zeroed() };
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &none as *const _ as isize); // rows moved: selection would hit others
        put(list, LVM_SETSELECTIONMARK, 0, -1);
        put(list, LVM_SETITEMCOUNT, n, 2); // LVSICF_NOSCROLL
    } else {
        put(list, LVM_DELETEALLITEMS, 0, 0);
        put(list, LVM_SETITEMCOUNT, n, 0);
    }
    drop(_guard_group);
    drop(_guard_main);
    drop(_frozen); // re-enable redraw before registering with Shell or scrolling to a selected item
    // Publish to IShellWindows only AFTER the list items are populated so `SHOpenFolderAndSelectItems`
    // (`SelectItem`) never races an empty list view.
    notify_shell_if_needed(network_refresh, &dir, || shellwin::navigated(h as isize, &dir));
    unsafe { InvalidateRect(list, ptr::null(), 0) }; // one full repaint: no row of the folder or tab we left stays on screen
    if let Some(child) = (!desk()).then(|| came_from(&from, &dir)).flatten() {
        select_row(&child);
    }
    if !desk() {
        if !network_refresh { maybe_auto_calc_folder_sizes(h, &dir); }
        details::refresh(); // a new folder or a new selection: the details pane follows
        unsafe { ui::status_dirty(h) }; // and so does the item count
    }
}

/// The folder directly inside `dir` that leads to `from`; None when `from` is not below `dir`.
fn came_from(from: &std::path::Path, dir: &std::path::Path) -> Option<String> {
    Some(from.strip_prefix(dir).ok()?.components().next()?.as_os_str().to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn came_from_names_the_child_we_left() {
        use std::path::Path;
        let of = |f: &str, d: &str| came_from(Path::new(f), Path::new(d));
        assert_eq!(of(r"C:\a\b\c", r"C:\a").as_deref(), Some("b"));
        assert_eq!(of(r"C:\a", r"C:\a"), None);
        assert_eq!(of(r"C:\a", r"C:\a\b"), None);
    }

    #[test]
    fn identical_desktop_rows_do_not_need_a_reload() {
        let row = |name: &str, time: u64| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 10, time, icon: -1, thumb: -2, hdr: false, grp: 0 };
        let old = [row("one.txt", 5), row("two.txt", 6)];
        let same = [row("one.txt", 5), row("two.txt", 6)];
        let shown: Vec<&Row> = old.iter().collect();
        assert!(!rows_differ(&shown, &same));
        assert!(rows_differ(&shown, &[row("one.txt", 5), row("two.txt", 7)]));
        assert!(rows_differ(&shown, &[row("one.txt", 5)]));
        assert!(rows_differ(&shown, &[row("one.txt", 5), row("three.txt", 6)]));
    }

    #[test]
    fn rows_changed_from_skips_unchanged_and_catches_dir_mismatch_or_size_change() {
        let dir = PathBuf::from(r"C:\__rx_test_dir__");
        let row = |name: &str, size: u64, time: u64| Row { avail: 0, display_date: None, name: name.into(), dir: false, size, time, icon: -1, thumb: -2, hdr: false, grp: 0 };
        let old = ST.with_borrow_mut(|st| {
            (std::mem::replace(&mut st.dir, dir.clone()), std::mem::replace(&mut st.rows, vec![row("a.txt", 10, 5)]))
        });
        assert!(!rows_changed_from(&dir, &[row("a.txt", 10, 5)]));
        assert!(rows_changed_from(&dir, &[row("a.txt", 11, 5)]));
        assert!(rows_changed_from(&PathBuf::from(r"C:\__other__"), &[row("a.txt", 10, 5)]));
        ST.with_borrow_mut(|st| { st.dir = old.0; st.rows = old.1; });
    }

    #[test]
    fn rows_changed_from_includes_folded_group_rows() {
        let dir = PathBuf::from(r"C:\__rx_folded_dir__");
        let file = |name: &str, grp: i32| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 10, time: 5, icon: -1, thumb: -2, hdr: false, grp };
        let hdr = |grp: i32| Row { avail: 0, display_date: None, name: String::new(), dir: false, size: 0, time: 0, icon: -1, thumb: -2, hdr: true, grp };
        let hidden = vec![vec![], vec![file("folded.txt", 1)]];
        let old = ST.with_borrow_mut(|st| (
            std::mem::replace(&mut st.dir, dir.clone()),
            std::mem::replace(&mut st.rows, vec![hdr(0), file("open.txt", 0), hdr(1)]),
            std::mem::replace(&mut st.hidden, hidden),
        ));
        assert!(!rows_changed_from(&dir, &[file("open.txt", 0), file("folded.txt", 1)]));
        assert!(rows_changed_from(&dir, &[file("open.txt", 0), file("changed.txt", 1)]));
        ST.with_borrow_mut(|st| { st.dir = old.0; st.rows = old.1; st.hidden = old.2; });
    }

    #[test]
    fn folder_names_for_selects_only_matching_folders() {
        let dir = Path::new(r"C:\work");
        let rows = vec![
            Row { avail: 0, display_date: None, name: "src".into(), dir: true, size: SIZE_UNKNOWN, time: 0, icon: -1, thumb: -2, hdr: false, grp: 0 },
            Row { avail: 0, display_date: None, name: "readme.md".into(), dir: false, size: 42, time: 0, icon: -1, thumb: -2, hdr: false, grp: 0 },
            Row { avail: 0, display_date: None, name: "target".into(), dir: true, size: 100, time: 0, icon: -1, thumb: -2, hdr: false, grp: 0 },
        ];
        let picked = vec![PathBuf::from(r"C:\work\src"), PathBuf::from(r"C:\work\readme.md")];
        assert_eq!(folder_names_for(dir, &rows, &picked), vec![("src".to_string(), 0)]);
        let picked = [dir.join("target"), dir.join("src"), dir.join("target")];
        assert_eq!(folder_names_for(dir, &rows, &picked), vec![("src".to_string(), 0), ("target".to_string(), 0)]);
        assert!(folder_names_for(dir, &rows, &[]).is_empty());
    }

    #[test]
    fn load_rows_clears_stale_thumbnail_labels_on_folder_change() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _nav_lock = wm::NAV_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _exclusive = finding::SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let row = |name: &str| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time: 1, icon: -1, thumb: -2, hdr: false, grp: -1 };
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), std::mem::take(&mut st.labels), st.list, st.main_list, st.thumbs);
            st.dir = PathBuf::from(r"C:\OldDir");
            st.list = ptr::null_mut();
            st.main_list = ptr::null_mut();
            st.thumbs = true;
            st.rows = vec![row("Old_000"), row("Old_001"), row("Old_002")];
            st.labels = vec!["Old_000".into(), "Old_001".into(), "Old_002".into()];
            old
        });
        load_rows(ptr::null_mut(), PathBuf::from(r"C:\NewDir"), None, vec![row("fresh_a"), row("fresh_b")], false);
        ST.with_borrow(|st| {
            assert_eq!(st.rows.len(), 2);
            assert!(st.labels.is_empty(), "cached labels from old folder must be cleared on load_rows");
        });
        ST.with_borrow_mut(|st| {
            st.dir = prev.0; st.rows = prev.1; st.labels = prev.2;
            st.list = prev.3; st.main_list = prev.4; st.thumbs = prev.5;
        });
    }

    #[test]
    fn relist_to_details_or_emptied_imagelist_resets_incoming_thumb_slots() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _nav_lock = wm::NAV_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _exclusive = finding::SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = PathBuf::from(r"C:\RelistSlotTest");
        let himl = unsafe { ImageList_Create(32, 32, ILC_COLOR32, 4, 4) as isize };
        let bmp = unsafe { desk_icons::pixels_to_hbitmap(&[0xFF11_2233; 32 * 32], 32) };
        let slot = unsafe { ImageList_Add(himl as _, bmp as _, ptr::null_mut()) };
        unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _); }
        assert_eq!(slot, 0);
        let mk = |name: &str, thumb: i32| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time: 1, icon: -1, thumb, hdr: false, grp: -1 };
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), std::mem::take(&mut st.hidden), st.himl, st.list, st.main_list, st.thumbs, st.grouped_icons);
            st.dir = dir.clone();
            st.himl = himl;
            st.list = ptr::null_mut();
            st.main_list = ptr::null_mut();
            st.thumbs = false; // switched Large Icons -> Details
            st.grouped_icons = false;
            st.rows = vec![mk("a.png", 0), mk("b.png", 0)];
            st.hidden = vec![];
            old
        });
        relist(ptr::null_mut());
        assert_eq!(unsafe { ImageList_GetImageCount(himl as _) }, 0);
        ST.with_borrow(|st| {
            assert_eq!(st.rows.iter().map(|r| r.thumb).collect::<Vec<_>>(), [-2, -2], "emptied himl must reset incoming rows");
        });
        ST.with_borrow_mut(|st| {
            st.dir = prev.0; st.rows = prev.1; st.hidden = prev.2; st.himl = prev.3;
            st.list = prev.4; st.main_list = prev.5; st.thumbs = prev.6; st.grouped_icons = prev.7;
        });
        unsafe { ImageList_Destroy(himl as _); }
    }

    #[test]
    fn shell_notify_publishes_after_loading_placeholder_retries_failures_and_skips_same_dir_relist() {
        SHELL_DIR.with_borrow_mut(|d| *d = None);
        let dir = Path::new(r"C:\SlowShare\Folder");
        assert!(!notify_shell_if_needed(true, dir, || true), "show_loading quiet pass does not publish");
        assert!(!notify_shell_if_needed(false, dir, || false), "failed registration must not become sticky");
        assert!(notify_shell_if_needed(false, dir, || true), "retry succeeds and publishes once");
        assert!(!notify_shell_if_needed(false, dir, || true), "subsequent same-dir relist/zoom skips IPC");
        assert!(!notify_shell_if_needed(false, Path::new(r"C:\Broken"), || false), "failed nav B clears memoized A");
        assert!(notify_shell_if_needed(false, dir, || true), "returning to A after failed B must re-notify shell");
        assert!(notify_shell_if_needed(false, Path::new(r"C:\Other"), || true), "different dir publishes");
        SHELL_DIR.with_borrow_mut(|d| *d = None);
    }
}
