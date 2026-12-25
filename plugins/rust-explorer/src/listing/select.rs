//! rust-explorer: list view mode setup, columns, and selection helpers.

use super::load::load;
use crate::*;

pub(crate) fn list_view(list: HWND, drives: bool) {
    let icons = if viewmode::small() { LV_VIEW_SMALLICON } else { LV_VIEW_ICON };
    if ST.with_borrow(|st| st.grouped_icons) {
        if put(list, LVM_GETVIEW, 0, 0) != icons as isize { put(list, LVM_SETVIEW, icons as usize, 0); }
        small_columns(list);
        unsafe { ui::thumb_spacing(list); }
        return;
    }
    ui::drive_columns(list, drives);
    let thumbs = ST.with_borrow(|st| st.thumbs) && !drives;
    let mode = if thumbs { icons } else { LV_VIEW_DETAILS };
    if put(list, LVM_GETVIEW, 0, 0) != mode as isize {
        ui::row_height(list, !thumbs);
        put(list, LVM_SETVIEW, mode as usize, 0);
    }
    if thumbs { small_columns(list); }
    if thumbs { unsafe { ui::thumb_spacing(list) }; } // labels and cell height follow this folder's names
}

/// "Small icons" stand in columns as wide as Explorer's. The list view goes back to its own guess, which cuts every name after a
/// few letters, when it gets a new size or row count: `list_sub` calls this again before it paints.
pub(crate) fn small_columns(list: HWND) {
    thread_local!(static BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    let wide = ui::sc(232) as isize;
    if put(list, LVM_GETVIEW, 0, 0) != LV_VIEW_SMALLICON as isize || put(list, LVM_GETITEMSPACING, 1, 0) & 0xFFFF == wide || BUSY.replace(true) { return; }
    put(list, LVM_SETCOLUMNWIDTH, usize::MAX, wide); // -1: the columns of this view
    // only a fresh count makes the virtual list place its rows by the new width: it drew a few of them, some astray
    if list == ST.with_borrow(|st| st.main_list) { put(list, LVM_SETITEMCOUNT, put(list, LVM_GETITEMCOUNT, 0, 0) as usize, 0); }
    unsafe { InvalidateRect(list, ptr::null(), 0) };
    BUSY.set(false);
}

pub(crate) fn reload(h: HWND) { load(h, cur_dir()); }

/// (list, current dir, full paths of the selected rows)
pub(crate) fn selected() -> (HWND, PathBuf, Vec<PathBuf>) {
    ST.with_borrow(|st| {
        // Drive roots are destinations, not ordinary rows you can cut, rename or delete.
        if this_pc(&st.dir) && !ui::searching() { return (st.list, st.dir.clone(), Vec::new()); }
        let (mut sel, mut i) = (vec![], -1isize);
        loop {
            i = put(st.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            let Some(r) = usize::try_from(i).ok().and_then(|i| st.rows.get(i)) else { break };
            if !r.hdr && r.name != BIN { sel.push(crate::exact::row_path(&st.dir, &r.name)); } // the bin is no file: not deleted, copied or dragged
        }
        (st.list, st.dir.clone(), sel)
    })
}

/// Preserve display order, including the first selected row that F5 scrolls into view.
pub(super) fn selection_indices(dir: &Path, rows: &[Row], paths: &[PathBuf]) -> Vec<usize> {
    if paths.is_empty() { return Vec::new(); }
    let wanted: std::collections::HashSet<_> = paths.iter().map(PathBuf::as_path).collect();
    rows.iter().enumerate().filter(|(_, r)| !r.hdr && wanted.contains(crate::exact::row_path(dir, &r.name).as_path())).map(|(i, _)| i).collect()
}

/// Selects the rows whose full paths are in `paths` (as after a reload that cleared the selection) and scrolls the first
/// into view: F5 keeps a renamed file selected on screen.
pub(crate) unsafe fn select_paths(paths: &[PathBuf]) {
    unsafe { apply_selection(paths, false); }
}

/// Tab restoration is exact even if no selected path survives; ordinary refresh keeps its fallback.
pub(crate) unsafe fn apply_selection(paths: &[PathBuf], clear_on_miss: bool) {
    let (list, first) = unsafe { set_selection(paths, clear_on_miss) };
    if let Some(first) = first { put(list, LVM_ENSUREVISIBLE, first, 0); }
}

/// The selection alone, without scrolling to it: (list, first selected row).
pub(crate) unsafe fn set_selection(paths: &[PathBuf], clear_on_miss: bool) -> (HWND, Option<usize>) {
    let (list, hits) = ST.with_borrow(|st| (st.list, selection_indices(&st.dir, &st.rows, paths)));
    if hits.is_empty() && !clear_on_miss { return (list, None); }
    unsafe {
        let mut none: LVITEMW = std::mem::zeroed();
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &none as *const _ as isize);
        for (n, &i) in hits.iter().enumerate() {
            let mut it: LVITEMW = std::mem::zeroed();
            it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
            it.state = LVIS_SELECTED | if n == 0 { LVIS_FOCUSED } else { 0 };
            put(list, LVM_SETITEMSTATE, i, &it as *const _ as isize);
        }
    }
    (list, hits.first().copied())
}

#[test]
fn restoring_selection_uses_row_order_and_ignores_headers_and_missing_paths() {
    let dir = Path::new(r"C:\folder");
    let row = |name: &str, hdr| Row { name: name.into(), dir: false, size: 0, time: 0, icon: -1, thumb: -2, hdr, grp: 0 };
    let rows = [row("a", true), row("b", false), row("a", false), row("c", false)];
    let paths = ["a", "gone", "a", "b"].map(|name| dir.join(name));
    assert_eq!(selection_indices(dir, &rows, &paths), vec![1, 2]);
    assert!(selection_indices(dir, &rows, &[]).is_empty());
    assert!(selection_indices(Path::new(r"C:\other"), &rows, &paths).is_empty());
}
