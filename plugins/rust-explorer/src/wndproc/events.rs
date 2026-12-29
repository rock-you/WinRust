//! Extracted window-message and message-loop helpers for `wndproc`.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;

pub(crate) unsafe fn dispatch_loop_key(msg: &MSG, list: HWND) -> bool {
    if desk() && desk::context_key(msg) { return true; }
    // Shift+F10 arrives as WM_SYSKEYDOWN, which the list never reports as LVN_KEYDOWN: open the same menu as VK_APPS.
    // Only the list or the window itself: while an edit has focus its own menu must stay untouched (#670).
    if !desk() && (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN) && msg.wParam == 0x79 /* VK_F10 */
        && msg.lParam & (1 << 30) == 0
    {
        let mods = winrust_common::shortcuts::current_mods();
        let shift_f10_free = !winrust_common::shortcuts::ALL.iter().any(|&a| {
            a.tool() == winrust_common::shortcuts::Tool::Explorer
                && winrust_common::shortcuts::get(a).matches(winrust_common::shortcuts::MOD_SHIFT, 0x79)
        });
        let root = GetAncestor(msg.hwnd, GA_ROOT);
        if mods == winrust_common::shortcuts::MOD_SHIFT && shift_f10_free && (msg.hwnd == list || msg.hwnd == root) {
            keyboard_menu(root, list);
            return true;
        }
    }
    if (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN) && msg.hwnd == list {
        let mods = winrust_common::shortcuts::current_mods();
        if handlers::handle_list_key(GetAncestor(msg.hwnd, GA_ROOT), msg.wParam as u32, mods) {
            return true;
        }
        if msg.message == WM_SYSKEYDOWN && !desk() && msg.wParam == 0x26 {
            use winrust_common::shortcuts::{ALL, get, Action, Tool, MOD_ALT};
            let alt_up_free = !ALL.iter().any(|&a| a.tool() == Tool::Explorer && get(a).matches(MOD_ALT, 0x26));
            if !get(Action::ExplorerParent).is_none() && mods == MOD_ALT && alt_up_free {
                PostMessageW(GetAncestor(msg.hwnd, GA_ROOT), WM_NAV, 4, 0);
                return true;
            }
        }
    } else if msg.message == WM_SYSKEYDOWN && !desk() {
        // Alt+Left / Right / Up / Enter / D arrive as WM_SYSKEYDOWN at the list, which never reports them: handle them here
        use winrust_common::shortcuts::{ALL, current_mods, get, Action, Tool, MOD_ALT};
        let (vk, mods) = (msg.wParam as u32, current_mods());
        let alt_d_free = !ALL.iter().any(|&a| a.tool() == Tool::Explorer && get(a).matches(MOD_ALT, 0x44));
        let alt_up_free = !ALL.iter().any(|&a| a.tool() == Tool::Explorer && get(a).matches(MOD_ALT, 0x26));
        let act = if get(Action::ExplorerBack).matches(mods, vk) {
            1
        } else if get(Action::ExplorerForward).matches(mods, vk) {
            2
        } else if get(Action::ExplorerProperties).matches(mods, vk) {
            3
        } else if vk == 0x26 && mods == MOD_ALT && !get(Action::ExplorerParent).is_none() && alt_up_free {
            4
        } else if vk == 0x44 && mods == MOD_ALT && alt_d_free {
            5
        } else {
            0
        };
        if act != 0 { PostMessageW(GetAncestor(msg.hwnd, GA_ROOT), WM_NAV, act, 0); return true; }
    }
    false
}

pub(super) unsafe fn on_nav(h: HWND, wp: WPARAM) -> LRESULT {
    match wp {
        1 | 2 => nav(h, wp == 1),
        3 if showing_drives() => {
            let list = ST.with_borrow(|s| s.list);
            if let Some(drive) = drive_at(put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize)) { properties(&drive); }
        }
        3 => { let (_, dir, sel) = selected(); if sel.is_empty() { properties(&dir) } else { properties_many(h, &sel) } }
        5 => address_focus(),
        _ => if let Some(p) = up_target(&cur_dir()) { go(h, p) },
    }
    0
}

pub(super) unsafe fn on_dirsize(h: HWND, wp: WPARAM) -> LRESULT {
    let (era, name, walked_time, n) = wm::DIRSIZE.take(wp);
    if !ui::searching() && era == dir_size_era() {
        let (list, main, row, known) = ST.with_borrow_mut(|st| {
            let dir = st.dir.clone();
            let mut row = None;
            let mut time = None;
            for (i, r) in st.rows.iter_mut().enumerate() {
                if r.dir && r.name == name {
                    if r.time == walked_time {
                        r.size = n;
                        row = Some(i);
                        time = Some(r.time);
                    }
                    break;
                }
            }
            if row.is_none() && time.is_none() { // a folder of a collapsed date group is not in the list right now
                for r in st.hidden.iter_mut().flatten() {
                    if r.dir && r.name == name {
                        if r.time == walked_time {
                            r.size = n;
                            time = Some(r.time);
                        }
                        break;
                    }
                }
            }
            (st.list, st.main_list, row, time.map(|t| (dir.join(&name), t)))
        });
        if let Some((path, time)) = known {
            remember_size(&path, time, n); ui::status_dirty(h);
            if let Some(i) = row { put(list, LVM_REDRAWITEMS, i, i as isize); }
            if !desk() && !ui::searching() {
                ui::folder_size_fits(main, n);
                // sorted by Size: sort again once the burst of sizes settles, with the same items selected
                if SORT_COL.load(Relaxed) == 3 { SetTimer(h, RESORT_TIMER, 120, None); }
            }
            details::refresh();
        }
    }
    0
}

pub(super) unsafe fn on_go(h: HWND, wp: WPARAM) -> LRESULT {
    let (edit, list) = ST.with_borrow(|st| (st.edit, st.list));
    if wp == 13 {
        let mut buf = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
        let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32) as usize;
        let text = String::from_utf16_lossy(&buf[..n]);
        let text = text.trim().trim_matches('"');
        let query = if ui::asking() { Some(text.trim_start_matches('?')) } else { text.strip_prefix('?') };
        if let Some(q) = query {
            if !q.trim().is_empty() { search(h, q.trim()); SetFocus(list); return 0; } // keep the query in the bar
        } else if is_this_pc_address(text) || text.eq_ignore_ascii_case(pc_label()) {
            load(h, THIS_PC.into());
        } else if is_home_address(text) || text.eq_ignore_ascii_case(home_label()) {
            go(h, HOME.into());
        } else {
            open_path(h, typed_path(text, &cur_dir()));
        }
    }
    SetWindowTextW(edit, w(&address_text(&cur_dir())).as_ptr()); // also undoes a bad path / Esc
    SetFocus(list);
    0
}

pub(super) unsafe fn on_gesture(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(steps) = winrust_common::touch::vertical_pan_steps(h, lp, 24) {
        if steps != 0 {
            let list = ST.with_borrow(|st| st.list);
            if !list.is_null() {
                let delta = (-steps).saturating_mul(40).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                SendMessageW(list, WM_MOUSEWHEEL, (delta as u16 as usize) << 16, 0);
            }
        }
        0
    } else {
        DefWindowProcW(h, m, wp, lp)
    }
}

pub(super) unsafe fn on_timer(h: HWND, wp: WPARAM) -> Option<LRESULT> {
    if wp == CLOSE_TIMER { finish_close(h); return Some(0); }
    if !desk() {
        match wp {
            9 => {
                KillTimer(h, 9);
                jobs::clear_seek_cache();
                ui::nav_refresh();
                let dir = cur_dir();
                if showing_drives() {
                    reload_kept(h);
                } else if sh::is_portable(&dir) {
                    if ui::has_device(&dir) { reload_kept(h); } else { load(h, THIS_PC.into()); }
                }
                return Some(0);
            }
            11 => {
                if listing::pictures::has_pending() { listing::pictures::drain(h); }
                if thumbicons::has_pending() { thumbicons::drain(h); }
                if rowicons::has_pending() { rowicons::drain(h); }
                refresh_if_changed(h);
                return Some(0);
            }
            w if w == listing::pictures::DRAIN_TIMER => { listing::pictures::drain(h); return Some(0); }
            w if w == thumbicons::DRAIN_TIMER => { thumbicons::drain(h); return Some(0); }
            w if w == rowicons::DRAIN_TIMER => { rowicons::drain(h); return Some(0); }
            w if w == navigate::ejected::EJECT_TIMER => { navigate::ejected::close(h); return Some(0); }
            w if w == navigate::zoom::ZOOM_TIMER => { navigate::zoom::commit_zoom(h); return Some(0); }
            w if w == navigate::zoom::ZOOM_SAVE_TIMER => { navigate::zoom::flush_zoom_save(h); return Some(0); }
            w if w == RESORT_TIMER => {
                KillTimer(h, RESORT_TIMER);
                let col = SORT_COL.load(Relaxed);
                // a name box was open: try again shortly
                if matches!(col, 3 | 4) && !resort_by_column(ST.with_borrow(|st| st.list), col) { SetTimer(h, RESORT_TIMER, 300, None); }
                return Some(0);
            }
            _ => {}
        }
    } else {
        match wp {
            // waits out a drag or an open name box
            8 => {
                if !RENAMING.load(Relaxed) && !desk::dragging() && put(ST.with_borrow(|st| st.list), LVM_GETEDITCONTROL, 0, 0) == 0 {
                    KillTimer(h, 8);
                    if listing::desk_rows_changed() { reload(h); }
                }
                return Some(0);
            }
            9 => { KillTimer(h, 9); desk::check_live(h, ST.with_borrow(|st| st.list)); return Some(0); }
            w if w == classic::TIMER => { if !classic::tick() { KillTimer(h, classic::TIMER); } return Some(0); }
            7 => {
                follow_wallpaper(h);
                let list = ST.with_borrow(|st| st.list);
                if set_desktop_spacing(list) { reload(h); }
                desk::check_work_area(list);
                desk::check_live(h, list);
                follow_bin(list); fences::refresh_look();
                follow_sysicons(h); // the desktop icon checkboxes of Personalization -> Themes drive our rows
                return Some(0);
            }
            _ => {}
        }
    }
    None
}
