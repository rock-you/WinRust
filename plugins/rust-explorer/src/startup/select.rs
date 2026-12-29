//! External file locate (`SHOpenFolderAndSelectItems` / `/select`), deferred selection, and viewport centering.

use crate::*;

thread_local! {
    /// File waiting to be selected once an in-flight folder load completes (e.g. `SHOpenFolderAndSelectItems`
    /// arriving while a slow folder is still reading on a worker thread).
    static PENDING_SELECT: RefCell<Option<(PathBuf, String)>> = const { RefCell::new(None) };
}

fn norm_dir_eq(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches(['\\', '/']))
}

/// Drains and selects any pending `SHOpenFolderAndSelectItems` target for the folder now shown.
pub(crate) fn drain_pending_select(h: HWND) {
    if listing::loading() { return; }
    let cur = cur_dir();
    let name = PENDING_SELECT.with_borrow_mut(|slot| {
        slot.as_ref().is_some_and(|(d, _)| norm_dir_eq(d, &cur)).then(|| slot.take().unwrap().1)
    });
    if let Some(name) = name {
        select_row_or_reload(h, &name);
    }
}

/// Handles `WM_TAB` hand-off from another process: restores a minimized window first, focuses the list,
/// and reuses the active tab when already showing `dir` instead of opening a duplicate tab.
pub(crate) unsafe fn on_tab_select(h: HWND, raw: &str) {
    let Some((dir, name)) = super::parse_tab(raw.strip_suffix('\0').unwrap_or(raw)) else { return };
    unsafe {
        if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
        winrust_common::fg::force(h); // a plain SetForegroundWindow is refused when the asking app is not in front (#272)
        let list = ST.with_borrow(|st| st.list);
        if !list.is_null() { SetFocus(list); }
    }
    if !ui::searching() && norm_dir_eq(&cur_dir(), &dir) {
        if let Some(n) = name { select_row_or_reload(h, &n); }
    } else {
        tab_open_front(h, dir, move || if let Some(n) = name { select_row_or_reload(h, &n); });
    }
}

/// Handles `WM_SELECT`: focuses the list when active and selects/reloads `name`.
pub(crate) unsafe fn on_select_msg(h: HWND, name: &str) {
    unsafe {
        if GetForegroundWindow() == h {
            let list = ST.with_borrow(|st| st.list);
            if !list.is_null() { SetFocus(list); }
        }
    }
    select_row_or_reload(h, name);
}

/// Another app asked the shell to show `p` in a folder window (`SHOpenFolderAndSelectItems`):
/// open its folder here, select it, and bring the window to front.
pub(crate) fn shell_select(h: isize, p: PathBuf) {
    let h = h as HWND;
    let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { return };
    // Restore minimized windows BEFORE selecting/scrolling so the list has a real non-zero client rect.
    unsafe {
        if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
        winrust_common::fg::force(h); // a plain SetForegroundWindow is refused when the asking app is not in front (#272)
        let list = ST.with_borrow(|st| st.list);
        if !list.is_null() { SetFocus(list); }
    }
    let dir = dir.to_path_buf();
    let name = name.to_string_lossy().into_owned();
    // Search results list other rows than the folder itself.
    if ui::searching() || !norm_dir_eq(&cur_dir(), &dir) {
        PENDING_SELECT.set(None);
        go_then(h, dir, move || { select_row_or_reload(h, &name); });
    } else if listing::loading() {
        // The target folder is already being read on a worker thread: select as soon as rows arrive.
        PENDING_SELECT.set(Some((dir, name)));
    } else {
        select_row_or_reload(h, &name);
    }
}

/// Selects `name` in the current folder; if not yet present in `st.rows` (e.g. a chat app or browser just
/// finished downloading/renaming the file before the poll timer fired), reloads the folder once and selects it.
pub(crate) fn select_row_or_reload(h: HWND, name: &str) {
    if !select_row(name) && !listing::loading() && !desk() && !ui::searching() {
        let wanted = name.to_owned();
        reload_then(h, move || { select_row(&wanted); });
    }
}

/// Selects and scrolls to the row called `name` in the current folder. Returns true if the row was found.
pub(crate) fn select_row(name: &str) -> bool {
    let found = ST.with_borrow(|st| {
        let i = st.rows.iter().position(|r| !r.hdr && r.name.eq_ignore_ascii_case(name))?;
        Some((st.list, i, st.grouped_icons, st.rows[i].grp))
    });
    let Some((list, i, grouped_icons, grp)) = found else { return false };
    if list.is_null() { return false; }
    unsafe {
        if grouped_icons && grp >= 0 {
            let mut g: LVGROUP = std::mem::zeroed();
            g.cbSize = size_of::<LVGROUP>() as u32;
            g.mask = LVGF_STATE;
            g.iGroupId = grp + 1;
            g.stateMask = LVGS_COLLAPSED;
            if put(list, LVM_GETGROUPINFO, (grp + 1) as usize, &mut g as *mut _ as isize) >= 0 && (g.state & LVGS_COLLAPSED) != 0 {
                g.state = 0;
                put(list, LVM_SETGROUPINFO, (grp + 1) as usize, &g as *const _ as isize);
                ui::invalidate_heading_cache();
            }
        }
        let mut it: LVITEMW = std::mem::zeroed();
        it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize); // the shell selects it alone
        it.state = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, i, &it as *const _ as isize);
        put(list, LVM_SETSELECTIONMARK, 0, i as isize);
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(list, &mut cr);
        if cr.right > 0 && cr.bottom > 0 {
            put(list, LVM_ENSUREVISIBLE, i, 0);
            center_row(list, i);
        } else {
            // Defer scrolling until WM_SIZE / ShowWindow gives the list a non-zero viewport;
            // do not repost WM_SELECT here or a minimized/0x0 window would spin in a tight loop.
            PENDING_SELECT.set(Some((cur_dir(), name.to_owned())));
        }
        let parent = GetParent(list);
        if !parent.is_null() && !desk() {
            details::refresh();
            ui::status_dirty(parent);
        }
    }
    true
}

/// Computes the vertical `LVM_SCROLL` pixel delta needed to center `[item_top, item_bottom]` inside the
/// visible viewport `[view_top, view_bottom]`. Positive scrolls down, negative scrolls up.
fn center_scroll_delta(item_top: i32, item_bottom: i32, view_top: i32, view_bottom: i32) -> i32 {
    if view_bottom <= view_top || item_bottom <= item_top { return 0; }
    let item_cy = (item_top + item_bottom) / 2;
    let view_cy = (view_top + view_bottom) / 2;
    item_cy - view_cy
}

/// Brings the selected item near the vertical center of the visible list viewport.
/// Works identically across Details, List, Small Icons, Large/Medium/Extra-Large Icons, and Grouped Icon views.
fn center_row(list: HWND, i: usize) {
    unsafe {
        let mut cr: RECT = std::mem::zeroed();
        if GetClientRect(list, &mut cr) == 0 || cr.bottom <= cr.top { return; }
        let view = put(list, LVM_GETVIEW, 0, 0) as u32;
        if view == LV_VIEW_LIST { return; } // List view scrolls horizontally, not vertically
        let mut view_top = cr.top;
        if view == LV_VIEW_DETAILS {
            let hdr = put(list, LVM_GETHEADER, 0, 0) as HWND;
            let mut hr: RECT = std::mem::zeroed();
            if !hdr.is_null() && GetClientRect(hdr, &mut hr) != 0 {
                view_top = hr.bottom.max(0);
            }
        }
        let mut ir = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
        if put(list, LVM_GETITEMRECT, i, &mut ir as *mut _ as isize) == 0 { return; }
        let dy = center_scroll_delta(ir.top, ir.bottom, view_top, cr.bottom);
        if dy.abs() > 4 {
            put(list, LVM_SCROLL, 0, dy as isize);
            put(list, LVM_ENSUREVISIBLE, i, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_scroll_delta_moves_item_toward_viewport_center_in_both_directions() {
        assert_eq!(center_scroll_delta(700, 900, 0, 1000), 300);
        assert_eq!(center_scroll_delta(100, 200, 40, 1000), -370);
        assert_eq!(center_scroll_delta(400, 600, 0, 1000), 0);
        assert_eq!(center_scroll_delta(100, 200, 0, 0), 0);
    }

    #[test]
    fn norm_dir_eq_ignores_case_and_trailing_separators() {
        assert!(norm_dir_eq(Path::new(r"C:\Users\Test\Downloads\"), Path::new(r"c:\users\test\downloads")));
        assert!(!norm_dir_eq(Path::new(r"C:\Users\Test"), Path::new(r"C:\Users\Other")));
    }
}
