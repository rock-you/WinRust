//! rust-explorer: the main window's message handlers
//! (one function per arm of `proc`; shares the parent's items through `super::*`).
#![allow(unsafe_op_in_unsafe_fn)] // the arms sat inside an unsafe block

mod keys;
mod notify;

use super::*;
pub(super) use keys::{allow_close_tab_globally, allow_fullscreen_key, handle_list_key};
pub(super) use notify::{keyboard_menu, on_notify};

thread_local! { static LOOKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; } // a WM_LOOK is on its way

/// A row drawn without its picture: the rows on screen are looked up once this drawing is over.
fn look_soon(list: HWND, row: usize) {
    if !LOOKING.replace(true) && unsafe { PostMessageW(GetParent(list), WM_LOOK, row, 0) } == 0 { LOOKING.set(false); }
}

/// WM_LOOK: the pictures of the rows on screen (`row` is one of them) are made first; their neighbours' come after them, so
/// that they are there when the list is scrolled.
pub(super) unsafe fn look(row: usize) {
    LOOKING.set(false);
    let (list, n) = ST.with_borrow(|st| (st.list, st.rows.len()));
    let on_screen = |i: usize| i < n && put(list, LVM_ISITEMVISIBLE, i, 0) != 0;
    if !on_screen(row) { return; }
    let first = (0..row).rev().take_while(|&i| on_screen(i)).last().unwrap_or(row);
    let last = (row + 1..n).take_while(|&i| on_screen(i)).last().unwrap_or(row);
    thumbq::THUMBS.look_at(first, last);
    ST.with_borrow_mut(|st| if st.thumbs && !viewmode::small() {
        let State { dir, rows, .. } = st;
        for i in thumbq::neighbours(first, last, n) { ask_picture(dir, &mut rows[i], i); }
    });
}

/// Has the picture of row `i` made, unless it was asked for already.
fn ask_picture(dir: &Path, r: &mut Row, i: usize) {
    if r.thumb != -2 || r.hdr { return; }
    r.thumb = -1;
    thumbq::THUMBS.push(thumbq::Ask { era: wm::LISTING.current(), row: i, path: crate::exact::row_path(dir, &r.name), make: false });
}

thread_local! { static RETRY: std::cell::RefCell<Option<(usize, String, String)>> = const { std::cell::RefCell::new(None) }; } // a rename refused for bad characters: (row, name it was for, typed text) to reopen the editor on (#683)

pub(super) unsafe fn on_create(h: HWND) -> LRESULT {
        ui::set_dpi(GetDpiForWindow(h));
        let inst = GetModuleHandleW(ptr::null());
        // desktop mode has no tab bar / address bar: the null handles are harmless to every SendMessage below
        let (mut tab, mut edit) = (0 as HWND, 0 as HWND);
        if !desk() {
            ui::dark_title(h);
            // the chrome (tabs, toolbar, address pill) is one painted window; the address box is a real edit inside its pill
            tab = CreateWindowExW(0, w("RxChrome").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
            ui::nav_init(CreateWindowExW(0, w("RxNav").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, h, 0 as _, inst, ptr::null()));
            edit = CreateWindowExW(0, w("EDIT").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32, 0, 0, 0, 0, tab, 0 as _, inst, ptr::null());
            EDIT_OLD.store(SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize), std::sync::atomic::Ordering::Relaxed);
        }
        let view = if desk() { desk::LIST_VIEW } else { LVS_REPORT };
        let mut glist: HWND = ptr::null_mut();
        let mut ghiml: isize = 0;
        let list = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | view | if desk() { 0 } else { LVS_OWNERDATA } | LVS_EDITLABELS | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
        put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        let il = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
        put(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il as isize);
        if desk() {
            SetWindowTheme(list, w("Explorer").as_ptr(), ptr::null()); // modern translucent selection instead of classic solid blue
            apply_icon_size(list);
            // transparent background (the desktop paints it) and shadowed labels, readable on light wallpapers too
            let ex = LVS_EX_TRANSPARENTBKGND | 0x0080_0000; // LVS_EX_TRANSPARENTSHADOWTEXT
            put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
            for msg in [LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR] { put(list, msg, 0, CLR_NONE); }
            put(list, LVM_SETTEXTCOLOR, 0, 0x00FF_FFFF);
            desk_alpha::attach(list);
            reload_wall();
            // like explorer's desktop: wallpaper apps look for a SHELLDLL_DefView under Progman
            CreateWindowExW(WS_EX_LAYERED, w("SHELLDLL_DefView").as_ptr(), ptr::null(), WS_CHILD, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
            watch_desktop(h as isize);
            slideshow::start();
            SetTimer(h, 7, 2000, None); // live wallpaper on / off (desk::check_live)
        } else {
            SetTimer(h, 11, 1500, None); // refresh_if_changed
            let (thumbs, size) = folders::default_view();
            VIEW_SIZE.store(size, Relaxed);
            THUMB_PX.store(ui::sc(size), Relaxed);
            viewmode::size_set(size);
            let himl = ImageList_Create(thumb(), thumb(), ILC_COLOR32, 64, 64);
            put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl as isize);
            sh::start_thumbs(h as isize);
            THUMBS.store(thumbs, Relaxed);
            compact::set(compact_marker().exists());
            load_show_hidden();
            ST.with_borrow_mut(|st| { st.himl = himl as isize; st.thumbs = thumbs; });
            // the same columns, in the same order, as Explorer's details view
            col(list, 0, t!("Имя", "Name", ja: "名前", pt: "Nome", zh: "名称", es: "Nombre", fr: "Nom", tr: "Ad", tw: "名稱", ko: "이름", uk: "Ім'я"), ui::sc(360));
            col(list, 1, t!("Дата изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期", es: "Fecha de modificación", de: "Änderungsdatum", fr: "Date de modification", tr: "Değiştirilme tarihi", tw: "修改日期", uk: "Дата змінення"), ui::sc(160));
            col(list, 2, t!("Тип", "Type", ja: "種類", pt: "Tipo", zh: "类型", es: "Tipo", de: "Typ", tr: "Tür", tw: "類型", ko: "유형", uk: "Тип"), ui::sc(140));
            col(list, 3, t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小", es: "Tamaño", de: "Größe", fr: "Taille", tr: "Boyut", tw: "大小", ko: "크기", uk: "Розмір"), ui::sc(96));
            ui::style_browser_list(list, edit);
            if single_click() { put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_ONECLICKACTIVATE as usize, LVS_EX_ONECLICKACTIVATE as isize); }
            preview::attach(list);
            // the grouped icon view: a real list view (not LVS_OWNERDATA) because only that draws, folds and unfolds the
            // system's own groups; it is shown instead of `list` while the folder is grouped by date in the icon view
            glist = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | LVS_ICON | LVS_EDITLABELS | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
            put(glist, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
            // own image list with `GROUP_HEAD_PAD` blank pixels above each picture (see pad_group)
            let gl = ImageList_Create(thumb(), thumb() + ui::sc(GROUP_HEAD_PAD), ILC_COLOR32, 64, 64);
            ghiml = gl as isize;
            put(glist, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, gl as isize);
            put(glist, LVM_SETIMAGELIST, LVSIL_SMALL as usize, ui::small_icons()); // the system's own list, for "Small icons"
            ui::style_browser_list(glist, edit);
            if single_click() { put(glist, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_ONECLICKACTIVATE as usize, LVS_EX_ONECLICKACTIVATE as isize); }
            preview::attach(glist);
        }
        ST.with_borrow_mut(|st| { st.list = list; st.main_list = list; st.glist = glist; st.ghiml = ghiml; st.tab = tab; st.edit = edit; st.tabs = vec![Tab::new(PathBuf::new())]; });
        if !desk() { details::init(h); }
        if !desk() { ui::place_edit(tab); }
        clipcue::listen(h); // cut / copied files wait with a cue (#681)
        let _ = sh::register_drop(list as _, h as isize);
        if !glist.is_null() { let _ = sh::register_drop(glist as _, h as isize); }
        if !desk() { let _ = sh::register_drop(ui::nav_window() as _, h as isize); } // drops onto the left pane's folders
        if !desk() { let _ = sh::register_tab_drop(tab as _, h as isize); } // files dropped onto a tab go to its folder
        if desk() && icons_hidden() { ShowWindow(list, SW_HIDE); }
        // live wallpaper: the list is see-through (colour key), so over empty desktop OLE finds the wallpaper window under it,
        // and walks up from there to the desktop window: it must accept the drop too
        if desk() { let _ = sh::register_drop(h as _, h as isize); }
        let (start, pick) = if desk() { (sh::desktop_dirs().into_iter().next().unwrap_or_default(), None) } else { window_target() };
        load(h, start);
        // the list is still 0x0 here, so scrolling to the row now is lost: select it once the window is shown and sized
        if let Some(name) = pick { let _ = wm::SELECT.post(h as isize, name); }
        if desk() {
            use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos};
            let mut dirs: Vec<PathBuf> = [&FOLDERID_Desktop, &FOLDERID_Downloads, &FOLDERID_Documents, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos].iter().filter_map(|id| sh::known_dir(id)).collect();
            dirs.extend(pins::load(&[]));
            shellwin::register_resident(&dirs);
            classic::start(h);
        } else {
            shellwin::navigated(&cur_dir());
            shellwin::register(h as isize);
        }
        0
}

pub(super) unsafe fn on_ui(h: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match wp {
            1 => { let n = ST.with_borrow(|st| st.tabs.len()); if (lp as usize) < n { tab_select(h, lp as usize); } }
            2 => tab_close_at(h, lp as usize),
            3 => tab_new(),
            4 => nav(h, true),
            5 => nav(h, false),
            6 => { if let Some(p) = up_target(&cur_dir()) { go(h, p) } }
            7 => { clear_shares(); ui::nav_refresh(); if ui::recent() { show_recent(h) } else { reload(h) } }
            8 => viewmode::drop_down(h),
            9 => search_focus(),
            10..=14 => {
                let (list, dir, paths) = selected();
                match wp {
                    10 | 11 if !paths.is_empty() => match real_paths(&paths) { Ok(p) => { let _ = sh::clip_set(h, &p, wp == 10 && !in_zip()); } Err(e) => warn(h, &e) },
                    12 if !this_pc(&dir) => { paste(h, &dir); reload(h); }
                    13 if !this_pc(&dir) && !in_zip() => {
                        let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                        if i >= 0 { SetFocus(list); put(list, LVM_EDITLABELW, i as usize, 0); }
                    }
                    14 if !paths.is_empty() && !in_zip() => { delete_in_background(h, &paths); }
                    _ => {}
                }
            }
            15 | 16 => {
                let dir = cur_dir();
                if console_dir(&dir) { if wp == 15 { open_ps(h, &dir) } else { open_admin(h, &dir, true) } }
            }
            20 if ui::nav_path(lp as usize).is_some_and(|p| p.as_os_str() == ui::MAPDRIVE) => {
                // the dialog is the shell's wizard and stays open as long as the user likes: on a worker, then refresh the pane
                let hw = h as usize; // HWND is not Send
                std::thread::spawn(move || {
                    map_drive_dialog(hw as HWND);
                    unsafe { PostMessageW(hw as HWND, wm::WM_UI, 7, 0) };
                });
            }
            20 if ui::nav_path(lp as usize).is_some_and(|p| p.as_os_str() == ui::RECENT) => show_recent(h),
            20 => { if let Some(p) = ui::nav_path(lp as usize) { if is_bin(&p) { activate(h, p, true); } else { open_path(h, p); } } } // a folder in the left pane
            23 => bg_menu(h, None), // the folder menu: a long list leaves no empty spot to right-click (#320)
            24 => new_menu(h, ui::new_menu_anchor()), // the New button's drop-down
            25 => {
                let dir = cur_dir();
                let next = next_scope(effective_scope(ui::search_scope(), &dir), &dir);
                ui::set_search_scope(next);
                let tab = ST.with_borrow(|st| st.tab);
                if ui::asking() {
                    update_search_hint();
                    let edit = ST.with_borrow(|st| st.edit);
                    unsafe { SetFocus(edit); }
                } else if let Some(q) = ui::search_query() {
                    search(h, &q);
                    ui::place_edit(tab);
                }
                unsafe { InvalidateRect(tab, ptr::null(), 0); }
            }
            26 => details::toggle(h), // the toolbar's details pane button
            27 => tab_move((lp as usize) & 0xffff, ((lp as usize) >> 16) & 0xffff), // a tab was dragged to a new place on the bar
            28 => tab_detach(h, lp as usize), // a tab was dragged out of the bar: open it in a new window
            29 => tab_give(h, lp as usize), // a tab was dropped on another explorer window: remove it, or close this window if it was the last
            21 => { if let Some(p) = ui::crumb_path(lp as usize) { go(h, p); } } // a part of the path in the address pill
            _ => {}
        }
        0
}

pub(super) fn bad_name_text() -> &'static str { t!("Имя файла не может содержать ни один из следующих символов:\n\\ / : * ? \" < > |", "A file name can't contain any of the following characters:\n\\ / : * ? \" < > |", ja: "ファイル名に次の文字を含めることはできません:\n\\ / : * ? \" < > |", pt: "Um nome de arquivo não pode conter nenhum dos seguintes caracteres:\n\\ / : * ? \" < > |", zh: "文件名不能包含以下任何字符:\n\\ / : * ? \" < > |", es: "Un nombre de archivo no puede contener ninguno de los siguientes caracteres:\n\\ / : * ? \" < > |", de: "Ein Dateiname darf keines der folgenden Zeichen enthalten:\n\\ / : * ? \" < > |", fr: "Un nom de fichier ne peut contenir aucun des caractères suivants :\n\\ / : * ? \" < > |", tr: "Dosya adı aşağıdaki karakterlerden hiçbirini içeremez:\n\\ / : * ? \" < > |", tw: "檔案名稱不能包含以下任何字元:\n\\ / : * ? \" < > |", uk: "Ім'я файлу не може містити жодного з таких символів:\n\\ / : * ? \" < > |") }

/// A rename typed with bad characters was refused: say why (as Explorer does), then reopen the editor on the same row;
/// LVN_BEGINLABELEDIT puts the typed text back and selects it (#683).
pub(super) unsafe fn retry_rename(h: HWND) {
    let Some((i, _, _)) = RETRY.with_borrow(|r| r.clone()) else { return };
    warn(h, bad_name_text());
    let list = ST.with_borrow(|st| st.list);
    SetFocus(list);
    put(list, LVM_EDITLABELW, i, 0); // LVN_BEGINLABELEDIT consumes RETRY and restores the text
    RETRY.with_borrow_mut(|r| *r = None); // still there: the editor never opened, do not restore it on a later rename
}

/// A rename finished in a folder window: change that row where it stands (name, label, icon), as Explorer does,
/// so the list keeps its order and the selection. Only the row is repainted once the label box is gone (`WM_RENAMED`).
unsafe fn renamed(h: HWND, old: &str, from: &Path, new: &str, dir: &Path, is_dir: bool) {
    // while the shell asks about a taken name, rows can move and another folder can open: go by folder and old name, never by the index
    let row = ST.with_borrow(|st| if st.dir == dir { st.rows.iter().position(|r| !r.hdr && r.name == old) } else { None });
    let Some(i) = row else { PostMessageW(h, WM_APP, 0, 0); return; };
    let stored = if Path::new(old).is_absolute() { from.with_file_name(new).to_string_lossy().into_owned() } else { new.to_string() };
    let ext = |n: &str| Path::new(n).extension().map(|e| e.to_string_lossy().to_lowercase());
    let retype = ext(old) != ext(new);
    let known_size = ST.with_borrow_mut(|st| {
        let r = st.rows.get_mut(i)?;
        r.name = stored.clone();
        r.icon = -1; // another extension is another file type: ask for its icon again
        if retype || r.thumb == -1 { r.thumb = -2; } // a picture asked for under the old path has to be asked for again
        if let Some(l) = st.labels.get_mut(i) { l.clear(); }
        Some((r.time, r.size))
    });
    let Some((time, size)) = known_size else { return };
    SEEN_CHANGE.set(changed_at(dir)); // the folder's own change is this rename: do not reload and re-sort for it
    ABSORB_POLLS.set(2); // the folder's write time can land after the rename returns: take it late without a reload
    if is_dir && size != SIZE_UNKNOWN { remember_size(&dir.join(&stored), time, size); }
    if let Err(payload) = wm::RENAMED.post(h as isize, (i, stored)) { show_renamed(payload); }
}

/// Shows the new name of row `i` after the rename box closed: the grouped icon list keeps its items' text outside
/// the callback, the rest ask for the text themselves on the repaint caused by `LVM_REDRAWITEMS`.
pub(super) unsafe fn show_renamed((i, name): (usize, String)) {
    icon_groups_changed();
    let (list, grouped) = ST.with_borrow(|st| (st.list, st.grouped_icons));
    if !ST.with_borrow(|st| st.rows.get(i).is_some_and(|r| r.name == name)) { return; }
    if grouped {
        let mut text = w(&name);
        let mut it: LVITEMW = std::mem::zeroed();
        it.mask = LVIF_TEXT;
        it.iItem = i as i32;
        it.pszText = text.as_mut_ptr();
        put(list, LVM_SETITEMTEXTW, i, &it as *const _ as isize);
    }
    put(list, LVM_REDRAWITEMS, i, i as isize);
}

thread_local! {
    /// The folder and name the open name box belongs to.
    static EDITING: std::cell::RefCell<Option<(PathBuf, String)>> = const { std::cell::RefCell::new(None) };
}

/// Number of UTF-16 code units of `s` that fit in `limit` without splitting a surrogate pair.
fn utf16_prefix_len(s: &str, limit: usize) -> usize {
    let mut n = 0;
    for ch in s.chars() {
        let need = ch.len_utf16();
        if n + need > limit { break; }
        n += need;
    }
    n
}

#[test]
fn a_rename_lands_on_its_own_row_when_the_rows_moved_meanwhile() {
    let dir = Path::new(r"C:\folder");
    let row = |name: &str| Row { name: name.into(), dir: false, size: 0, time: 0, icon: -1, thumb: -2, hdr: false, grp: 0 };
    ST.with_borrow_mut(|st| { st.dir = dir.into(); st.rows = ["b.txt", "c.txt"].map(row).into(); }); // a.txt above them was deleted while the question was open
    let names = || ST.with_borrow(|st| st.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>());
    unsafe { renamed(ptr::null_mut(), "b.txt", &dir.join("b.txt"), "c (2).txt", dir, false) };
    assert_eq!(names(), ["c (2).txt", "c.txt"]);
    let left = Path::new(r"C:\left"); // the window went on to another folder that has a c.txt too
    unsafe { renamed(ptr::null_mut(), "c.txt", &left.join("c.txt"), "d.txt", left, false) };
    assert_eq!(names(), ["c (2).txt", "c.txt"]);
}
