use super::codec::replace_all;
use super::print::print;
use super::session::{enabled as session_enabled, on_session_sync, persist_session, schedule_save, toggle_restore_session};
use super::state::*;
use super::tabs::{WM_SHOW_ME, close_all, close_tab, new_tab, open, open_request, save, switch};
use crate::{gui::*, richedit::*};
use std::path::PathBuf;
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::{
        Controls::Dialogs::*,
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
    },
};
use winrust_common::{t, tf};

pub(super) fn find_next() -> bool {
    let needle = w(&FIND.with_borrow(|f| f.0.clone()));
    if needle.len() < 2 {
        return false;
    }
    let e = edit();
    let mut sel: CHARRANGE = unsafe { std::mem::zeroed() };
    send(e, EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
    for from in [sel.cpMax, 0] {
        let mut f: FINDTEXTEXW = unsafe { std::mem::zeroed() };
        f.chrg = CHARRANGE { cpMin: from, cpMax: -1 };
        f.lpstrText = needle.as_ptr();
        if send(e, EM_FINDTEXTEXW, FR_DOWN as usize, &mut f as *mut _ as isize) >= 0 {
            send(e, EM_EXSETSEL, 0, &f.chrgText as *const _ as isize);
            send(e, EM_SCROLLCARET, 0, 0);
            unsafe { SetFocus(e) };
            return true;
        }
    }
    false
}

pub(super) fn ask_find() -> bool {
    let last = FIND.with_borrow(|f| f.0.clone());
    let Some(s) = prompt(main_h(), t!("Найти", "Find", tw: "尋找", uk: "Знайти", es: "Buscar"), &last) else { return false };
    FIND.with_borrow_mut(|f| f.0 = s);
    true
}

pub(super) fn replace() {
    if !ask_find() {
        return;
    }
    let last = FIND.with_borrow(|f| f.1.clone());
    let Some(with) = prompt(main_h(), t!("Заменить на", "Replace with", tw: "取代為", uk: "Замінити на", es: "Reemplazar por"), &last) else { return };
    FIND.with_borrow_mut(|f| f.1 = with.clone());
    let e = edit();
    let old = text(e).replace("\r\n", "\n").replace('\r', "\n");
    let (new, n) = replace_all(&old, &FIND.with_borrow(|f| f.0.clone()), &with);
    if n == 0 {
        return info(main_h(), t!("Не найдено", "Not found", tw: "找不到", uk: "Не знайдено", es: "No encontrado"));
    }
    if confirm(main_h(), &tf!("Заменить совпадений: {n}?", "Replace {n} matches?", tw: "要取代 {n} 個符合項目嗎？", uk: "Замінити збігів: {n}?", es: "¿Reemplazar las {n} coincidencias?")) {
        // one replacement of everything, so one Ctrl+Z takes it all back
        send(e, EM_SETSEL, 0, -1);
        send(e, EM_REPLACESEL, 1, w(&new).as_ptr() as isize);
        titles();
    }
}

pub(super) fn choose_font() {
    let mut lf: LOGFONTW = FACE.with_borrow(|f| *f).unwrap_or_else(|| {
        let mut lf: LOGFONTW = unsafe { std::mem::zeroed() };
        unsafe { GetObjectW(crate::gui::font("Consolas", 11), size_of::<LOGFONTW>() as i32, (&mut lf as *mut LOGFONTW).cast()) };
        lf
    });
    let mut c: CHOOSEFONTW = unsafe { std::mem::zeroed() };
    c.lStructSize = size_of::<CHOOSEFONTW>() as u32;
    c.hwndOwner = main_h();
    c.lpLogFont = &mut lf;
    c.Flags = CF_SCREENFONTS | CF_INITTOLOGFONTSTRUCT;
    if unsafe { ChooseFontW(&mut c) } != 0 {
        FACE.set(Some(lf));
        for d in DOCS.with_borrow(Clone::clone) {
            apply_font(d.edit as HWND);
        }
    }
}

pub(super) fn zoom(step: i32) {
    ZOOM.set(if step == 0 { 100 } else { (ZOOM.get() as i32 + step).clamp(20, 500) as u32 });
    for d in DOCS.with_borrow(Clone::clone) {
        send(d.edit as HWND, EM_SETZOOM, ZOOM.get() as usize, 100);
    }
    status_redraw();
}

fn sync_restore_menu() {
    let flag = if session_enabled() { MF_CHECKED } else { MF_UNCHECKED };
    unsafe { CheckMenuItem(BAR.get() as HMENU, 19, MF_BYCOMMAND | flag) };
}

pub(super) fn command(id: usize) {
    match id {
        1 => new_tab(),
        2 => {
            if let Some(p) = open_file(main_h(), "*.txt|*.txt|*.*|*.*|") {
                open(p);
            }
        }
        3 => {
            save(false);
        }
        4 => {
            save(true);
        }
        5 => close_all(),
        6 => {
            if ask_find() && !find_next() {
                info(main_h(), t!("Не найдено", "Not found", tw: "找不到", uk: "Не знайдено", es: "No encontrado"));
            }
        }
        7 => {
            if !find_next() {
                info(main_h(), t!("Не найдено", "Not found", tw: "找不到", uk: "Не знайдено", es: "No encontrado"));
            }
        }
        8 => {
            send(edit(), EM_SETSEL, 0, -1);
        }
        9 => print(),
        10 => close_tab(),
        11 => {
            send(edit(), EM_UNDO, 0, 0);
        }
        12 => {
            send(edit(), EM_REDO, 0, 0);
        }
        13 => replace(),
        14 => choose_font(),
        15 => zoom(10),
        16 => zoom(-10),
        17 => zoom(0),
        18 => {
            let n = DOCS.with_borrow(Vec::len);
            switch((CUR.get() + 1) % n);
        }
        19 => {
            toggle_restore_session();
            sync_restore_menu();
        }
        _ => {}
    }
}

pub(super) unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            MAIN_H.set(h as isize);
            set_kind(ctl(h, "BUTTON", "+", BS_PUSHBUTTON as u32, 0, 90), KIND_FLAT_STRIP);
            unsafe { SetPropW(h, w("wr-strip").as_ptr(), 1 as HANDLE) };
            menu(h, &[
                (t!("Файл", "File", tw: "檔案", uk: "Файл", es: "Archivo"), &[(1, t!("Новая вкладка\tCtrl+N", "New tab\tCtrl+N", tw: "新增索引標籤\tCtrl+N", uk: "Нова вкладка\tCtrl+N", es: "Nueva pestaña\tCtrl+N")), (2, t!("Открыть…\tCtrl+O", "Open…\tCtrl+O", tw: "開啟…\tCtrl+O", uk: "Відкрити…\tCtrl+O", es: "Abrir…\tCtrl+O")), (3, t!("Сохранить\tCtrl+S", "Save\tCtrl+S", tw: "儲存\tCtrl+S", uk: "Зберегти\tCtrl+S", es: "Guardar\tCtrl+S")), (4, t!("Сохранить как…", "Save as…", tw: "另存新檔…", uk: "Зберегти як…", es: "Guardar como…")), (9, t!("Печать…\tCtrl+P", "Print…\tCtrl+P", tw: "列印…\tCtrl+P", uk: "Друк…\tCtrl+P", es: "Imprimir…\tCtrl+P")), (0, ""), (10, t!("Закрыть вкладку\tCtrl+W", "Close tab\tCtrl+W", tw: "關閉索引標籤\tCtrl+W", uk: "Закрити вкладку\tCtrl+W", es: "Cerrar pestaña\tCtrl+W")), (5, t!("Выход", "Exit", tw: "結束", uk: "Вихід", es: "Salir"))]),
                (t!("Правка", "Edit", tw: "編輯", uk: "Редагування", es: "Editar"), &[(11, t!("Отменить\tCtrl+Z", "Undo\tCtrl+Z", tw: "復原\tCtrl+Z", uk: "Скасувати\tCtrl+Z", es: "Deshacer\tCtrl+Z")), (12, t!("Повторить\tCtrl+Y", "Redo\tCtrl+Y", tw: "重做\tCtrl+Y", uk: "Повторити\tCtrl+Y", es: "Rehacer\tCtrl+Y")), (0, ""), (6, t!("Найти…\tCtrl+F", "Find…\tCtrl+F", tw: "尋找…\tCtrl+F", uk: "Знайти…\tCtrl+F", es: "Buscar…\tCtrl+F")), (7, t!("Найти далее\tF3", "Find next\tF3", tw: "找下一個\tF3", uk: "Знайти далі\tF3", es: "Buscar siguiente\tF3")), (13, t!("Заменить…\tCtrl+H", "Replace…\tCtrl+H", tw: "取代…\tCtrl+H", uk: "Замінити…\tCtrl+H", es: "Reemplazar…\tCtrl+H")), (8, t!("Выделить всё\tCtrl+A", "Select all\tCtrl+A", tw: "全選\tCtrl+A", uk: "Виділити все\tCtrl+A", es: "Seleccionar todo\tCtrl+A"))]),
                (t!("Вид", "View", tw: "檢視", uk: "Вигляд", es: "Ver"), &[(14, t!("Шрифт…", "Font…", tw: "字型…", uk: "Шрифт…", es: "Fuente…")), (15, t!("Крупнее\tCtrl++", "Zoom in\tCtrl++", tw: "放大\tCtrl++", uk: "Збільшити\tCtrl++", es: "Acercar\tCtrl++")), (16, t!("Мельче\tCtrl+-", "Zoom out\tCtrl+-", tw: "縮小\tCtrl+-", uk: "Зменшити\tCtrl+-", es: "Alejar\tCtrl+-")), (17, t!("Обычный размер\tCtrl+0", "Reset zoom\tCtrl+0", tw: "重設縮放\tCtrl+0", uk: "Звичайний розмір\tCtrl+0", es: "Restablecer zoom\tCtrl+0")), (0, ""), (19, t!("Восстанавливать предыдущую сессию", "Restore previous session", tw: "還原上一次的工作階段", uk: "Відновлювати попередню сесію", es: "Restaurar sesión anterior"))]),
            ]);
            // the menus open from buttons under the tabs, not from a bar above them
            unsafe {
                BAR.set(GetMenu(h) as isize);
                crate::theme::mark_checkable_menu(GetSubMenu(BAR.get() as HMENU, 2));
                SetMenu(h, std::ptr::null_mut());
            }
            sync_restore_menu();
            for (i, name) in [t!("Файл", "File", tw: "檔案", uk: "Файл", es: "Archivo"), t!("Правка", "Edit", tw: "編輯", uk: "Редагування", es: "Editar"), t!("Вид", "View", tw: "檢視", uk: "Вигляд", es: "Ver")].into_iter().enumerate() {
                set_kind(ctl(h, "BUTTON", name, BS_PUSHBUTTON as u32, 0, MENUS + i), KIND_FLAT);
            }
            unsafe { DragAcceptFiles(h, 1) };
        }
        WM_SIZE => layout(),
        WM_PAINT => paint(h),
        WM_NOTIFY if unsafe { (*(lp as *const NMHDR)).code } == RE_SELCHANGE => status_redraw(),
        WM_SETFOCUS if DOCS.with_borrow(|d| !d.is_empty()) => {
            unsafe { SetFocus(edit()) };
        }
        WM_COMMAND if lp != 0 => {
            let (id, code) = (wp & 0xffff, (wp >> 16) as u32);
            if code == EN_CHANGE && id == 1 {
                DOCS.with_borrow_mut(|all| if let Some(d) = all.iter_mut().find(|d| d.edit == lp) { d.text_id = 0; });
                titles();
                schedule_save();
            } else if code == BN_CLICKED && id == 90 {
                new_tab();
            } else if code == BN_CLICKED && (MENUS..MENUS + 3).contains(&id) {
                if id == MENUS + 2 {
                    sync_restore_menu();
                }
                drop_menu(id - MENUS);
            } else if code == BN_CLICKED {
                if let Some(i) = DOCS.with_borrow(|d| d.iter().position(|d| d.tab == lp)) {
                    // the cross at the tab's right end closes it
                    let mut at = POINT { x: 0, y: 0 };
                    unsafe {
                        GetCursorPos(&mut at);
                        ScreenToClient(lp as HWND, &mut at);
                    }
                    switch(i);
                    if at.x > client(lp as HWND).0 - px(30) {
                        close_tab();
                    }
                }
            }
        }
        WM_COMMAND => command(wp & 0xffff),
        WM_COPYDATA => return open_request(h, lp),
        WM_SHOW_ME => unsafe { winrust_common::fg::force_restore(h) },
        WM_SESSION_SYNC => on_session_sync(wp != 0),
        WM_DROPFILES => {
            let mut b = vec![0u16; 32768];
            let drop = wp as HDROP;
            let count = unsafe { DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0) };
            let files: Vec<PathBuf> = (0..count)
                .filter_map(|i| (unsafe { DragQueryFileW(drop, i, b.as_mut_ptr(), b.len() as u32) } > 0).then(|| from_w(&b).into()))
                .collect();
            unsafe { DragFinish(drop) };
            files.into_iter().for_each(open);
        }
        WM_TIMER if wp == SAVE_TIMER => {
            unsafe { KillTimer(h, SAVE_TIMER) };
            persist_session();
        }
        WM_CLOSE => close_all(),
        WM_QUERYENDSESSION => {
            if OWNS_SESSION.get() && session_enabled() {
                unsafe { KillTimer(h, SAVE_TIMER) };
                if persist_session() {
                    return 1;
                }
            }
            return DOCS.with_borrow(|d| d.clone()).iter().all(|d| !modified(d.edit as HWND)) as LRESULT;
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
    0
}
