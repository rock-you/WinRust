use super::{eval::{FUNCS, categories, clean, convert, show, calc}, num::Num};
use crate::gui::*;
use std::cell::{Cell, RefCell};
use winrust_common::t;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Standard,
    Scientific,
    Programmer,
    Converter,
}

pub(super) const BASE: [&str; 24] = ["(", ")", "%", "C", "sqrt", "^", "⌫", "/", "7", "8", "9", "*", "4", "5", "6", "-", "1", "2", "3", "+", "±", "0", ".", "="];
pub(super) const SCI: [&str; 12] = ["sin", "cos", "tan", "asin", "acos", "atan", "ln", "log", "exp", "π", "e", "!"];
pub(super) const PROG: [&str; 12] = ["A", "B", "C ", "D", "E", "F", "and", "or", "xor", "~", "<<", ">>"];
pub(super) const MEMORY: [&str; 4] = ["MC", "MR", "M+", "M−"];
// control ids
pub(super) const FIELD: usize = 1;
pub(super) const HISTORY: usize = 2;
pub(super) const BASES: usize = 3;
pub(super) const CAT: usize = 4;
pub(super) const FROM: usize = 5;
pub(super) const TO: usize = 6;
pub(super) const RESULT: usize = 7;
pub(super) const KEY0: usize = 100; // BASE, then MEMORY
pub(super) const EXTRA0: usize = 200; // SCI or PROG

thread_local! {
    pub(super) static MODE: Cell<Mode> = const { Cell::new(Mode::Standard) };
    pub(super) static STORED: Cell<Num> = Cell::default();
    pub(super) static MAIN_H: Cell<isize> = const { Cell::new(0) };
    pub(super) static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; // results, as the history list shows them
}

pub(super) fn item(id: usize) -> HWND {
    unsafe { GetDlgItem(MAIN_H.get() as HWND, id as i32) }
}

pub(super) fn put(s: &str) {
    let f = item(FIELD);
    set_text(f, s);
    let n = s.encode_utf16().count();
    send(f, EM_SETSEL, n, n as isize);
}

pub(super) fn equals(h: HWND) {
    let s = text(item(FIELD));
    if s.is_empty() {
        return;
    }
    match calc(&s) {
        Some(v) => {
            let r = v.show();
            if r != s {
                let line = format!("{s} = {r}");
                send(item(HISTORY), LB_INSERTSTRING, 0, w(&line).as_ptr() as isize);
                LINES.with_borrow_mut(|l| l.insert(0, r.clone()));
            }
            put(&r);
        }
        None => info(h, t!("Не получается посчитать", "Cannot calculate that", tw: "無法計算此算式", uk: "Не вдається обчислити", es: "No se puede calcular eso")),
    }
}

pub(super) fn update() {
    let v = calc(&text(item(FIELD)));
    if MODE.get() == Mode::Programmer {
        set_text(item(BASES), &v.map_or(String::new(), Num::bases));
    }
    if MODE.get() == Mode::Converter {
        let sel = |id| send(item(id), CB_GETCURSEL, 0, 0).max(0) as usize;
        let out = v.map_or(String::new(), |v| show(convert(sel(CAT), v.v, sel(FROM), sel(TO))));
        set_text(item(RESULT), &out);
    }
}

pub(super) fn fill_units() {
    let c = send(item(CAT), CB_GETCURSEL, 0, 0).max(0) as usize;
    for (id, first) in [(FROM, 0), (TO, 1)] {
        send(item(id), CB_RESETCONTENT, 0, 0);
        for (name, _) in categories()[c].1 {
            send(item(id), CB_ADDSTRING, 0, w(name).as_ptr() as isize);
        }
        send(item(id), CB_SETCURSEL, first, 0);
    }
}

pub(super) fn set_mode(h: HWND, mode: Mode) {
    MODE.set(mode);
    let visible = |id: usize, on: bool| unsafe { ShowWindow(item(id), if on { SW_SHOW } else { SW_HIDE }) };
    let keys = mode != Mode::Converter;
    for i in 0..BASE.len() + MEMORY.len() {
        visible(KEY0 + i, keys);
    }
    let labels: &[&str] = if mode == Mode::Programmer { &PROG } else { &SCI };
    for (i, label) in labels.iter().enumerate() {
        set_text(item(EXTRA0 + i), label.trim());
        visible(EXTRA0 + i, mode == Mode::Scientific || mode == Mode::Programmer);
    }
    visible(HISTORY, keys);
    visible(BASES, mode == Mode::Programmer);
    for id in [CAT, FROM, TO, RESULT] {
        visible(id, !keys);
    }
    let (width, height) = match mode {
        Mode::Standard => (560, 500),
        Mode::Scientific => (760, 500),
        Mode::Programmer => (760, 580),
        Mode::Converter => (440, 260),
    };
    unsafe {
        SetWindowPos(h, std::ptr::null_mut(), 0, 0, px(width), px(height), SWP_NOMOVE | SWP_NOZORDER);
        send(h, WM_SIZE, 0, 0);
        windows_sys::Win32::Graphics::Gdi::InvalidateRect(h, std::ptr::null(), 1);
    }
    update();
}

pub(super) fn layout(h: HWND) {
    let (cx, cy) = client(h);
    let gap = px(4);
    let mode = MODE.get();
    place(item(FIELD), gap, gap, cx - 2 * gap, px(52));
    let mut top = px(60);
    if mode == Mode::Converter {
        place(item(CAT), gap, top, cx - 2 * gap, px(200));
        place(item(FROM), gap, top + px(34), cx / 2 - 2 * gap, px(240));
        place(item(TO), cx / 2 + gap, top + px(34), cx / 2 - 2 * gap, px(240));
        place(item(RESULT), gap, top + px(72), cx - 2 * gap, px(52));
        return;
    }
    if mode == Mode::Programmer {
        place(item(BASES), gap, top, cx - 2 * gap, px(76));
        top += px(80);
    }
    let history = px(170);
    let columns = if mode == Mode::Standard { 4 } else { 7 };
    let area = cx - history - 2 * gap;
    let (kw, kh) = (area / columns, (cy - top - gap) / 7);
    for i in 0..4 {
        place(item(KEY0 + BASE.len() + i as usize), gap + i * (area / 4), top, area / 4 - gap, kh - gap);
    }
    let left = if columns == 4 { 0 } else { 3 };
    for i in 0..24 {
        place(item(KEY0 + i as usize), gap + (left + i % 4) * kw, top + (i / 4 + 1) * kh, kw - gap, kh - gap);
    }
    for i in 0..12 {
        place(item(EXTRA0 + i as usize), gap + (i % 3) * kw, top + (i / 3 + 1) * kh, kw - gap, kh - gap);
    }
    place(item(HISTORY), cx - history, top, history - gap, cy - top - gap);
}

pub(super) fn press(h: HWND, key: &str) {
    let s = text(item(FIELD));
    match key {
        "C" => put(""),
        "=" => equals(h),
        "⌫" => put(&s.chars().take(s.chars().count().saturating_sub(1)).collect::<String>()),
        "±" => put(&s.strip_prefix("-(").and_then(|r| r.strip_suffix(')')).map_or_else(|| format!("-({s})"), str::to_string)),
        "MC" => STORED.set(Num::default()),
        "MR" => put(&format!("{s}{}", STORED.get().show())),
        "M+" | "M−" => {
            if let Some(v) = calc(&s) {
                let m = STORED.get();
                STORED.set(if key == "M+" { m.add(v) } else { m.sub(v) });
            }
        }
        k if FUNCS.contains(&k) || k == "exp" => put(&format!("{s}{k}(")),
        "A" | "B" | "C " | "D" | "E" | "F" => {
            // a hex digit starts a 0x literal when none is open
            let open = s.rfind("0x").is_some_and(|i| s[i + 2..].chars().all(|c| c.is_ascii_hexdigit()));
            put(&format!("{s}{}{}", if open { "" } else { "0x" }, key.trim().to_lowercase()));
        }
        k => put(&format!("{s}{k}")),
    }
}

pub(super) unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            MAIN_H.set(h as isize);
            let e = ctl(h, "EDIT", "", WS_TABSTOP | (ES_RIGHT | ES_AUTOHSCROLL) as u32, WS_EX_CLIENTEDGE, FIELD);
            send(e, WM_SETFONT, font("Segoe UI", 20) as usize, 1);
            ctl(h, "LISTBOX", "", WS_VSCROLL | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32 | WS_HSCROLL, WS_EX_CLIENTEDGE, HISTORY);
            send(item(HISTORY), LB_SETHORIZONTALEXTENT, px(600) as usize, 0);
            let b = ctl(h, "EDIT", "", (ES_MULTILINE | ES_READONLY) as u32, 0, BASES);
            send(b, WM_SETFONT, font("Consolas", 11) as usize, 1);
            for (i, k) in BASE.iter().chain(&MEMORY).enumerate() {
                let b = ctl(h, "BUTTON", k, WS_TABSTOP, 0, KEY0 + i);
                set_kind(b, if *k == "=" { KIND_ACCENT } else if i >= BASE.len() { KIND_FLAT } else { 0 });
            }
            for i in 0..12 {
                ctl(h, "BUTTON", "", WS_TABSTOP, 0, EXTRA0 + i);
            }
            let cat = ctl(h, "COMBOBOX", "", WS_TABSTOP | CBS_DROPDOWNLIST as u32, 0, CAT);
            for (name, _) in categories() {
                send(cat, CB_ADDSTRING, 0, w(name).as_ptr() as isize);
            }
            send(cat, CB_SETCURSEL, 0, 0);
            for id in [FROM, TO] {
                ctl(h, "COMBOBOX", "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32, 0, id);
            }
            let r = ctl(h, "EDIT", "", (ES_RIGHT | ES_READONLY) as u32, WS_EX_CLIENTEDGE, RESULT);
            send(r, WM_SETFONT, font("Segoe UI", 20) as usize, 1);
            fill_units();
            menu(h, &[(t!("Режим", "Mode", tw: "模式", uk: "Режим", es: "Modo"), &[(10, t!("Обычный\tCtrl+1", "Standard\tCtrl+1", tw: "標準\tCtrl+1", uk: "Звичайний\tCtrl+1", es: "Estándar\tCtrl+1")), (11, t!("Инженерный\tCtrl+2", "Scientific\tCtrl+2", tw: "工程\tCtrl+2", uk: "Інженерний\tCtrl+2", es: "Científica\tCtrl+2")), (12, t!("Программист\tCtrl+3", "Programmer\tCtrl+3", tw: "程式設計師\tCtrl+3", uk: "Програміст\tCtrl+3", es: "Programador\tCtrl+3")), (13, t!("Конвертер\tCtrl+4", "Converter\tCtrl+4", tw: "單位轉換器\tCtrl+4", uk: "Конвертер\tCtrl+4", es: "Conversor\tCtrl+4"))])]);
        }
        WM_SIZE => layout(h),
        WM_SETFOCUS => {
            unsafe { SetFocus(item(FIELD)) };
        }
        WM_COMMAND => {
            let (id, code) = (wp & 0xffff, (wp >> 16) as u32);
            match id {
                FIELD if code == EN_CHANGE => {
                    // typed or pasted letters vanish, the caret stays where it was
                    let s = text(item(FIELD));
                    let good = clean(&s, MODE.get() == Mode::Programmer);
                    if good != s {
                        let mut end = 0u32;
                        send(item(FIELD), EM_GETSEL, 0, &mut end as *mut u32 as isize);
                        let at = (end as usize).saturating_sub(s.encode_utf16().count().saturating_sub(good.encode_utf16().count()));
                        set_text(item(FIELD), &good);
                        send(item(FIELD), EM_SETSEL, at, at as isize);
                    }
                    update();
                }
                CAT if code == CBN_SELCHANGE => {
                    fill_units();
                    update();
                }
                FROM | TO if code == CBN_SELCHANGE => update(),
                HISTORY if code == LBN_DBLCLK => {
                    let i = send(item(HISTORY), LB_GETCURSEL, 0, 0);
                    if let Some(r) = LINES.with_borrow(|l| l.get(i.max(0) as usize).cloned()) {
                        put(&r);
                    }
                }
                8 => equals(h),
                9 => put(""),
                10 => set_mode(h, Mode::Standard),
                11 => set_mode(h, Mode::Scientific),
                12 => set_mode(h, Mode::Programmer),
                13 => set_mode(h, Mode::Converter),
                i if i >= KEY0 && code == BN_CLICKED => {
                    let key = if i >= EXTRA0 {
                        if MODE.get() == Mode::Programmer { PROG[i - EXTRA0] } else { SCI[i - EXTRA0] }
                    } else {
                        BASE.iter().chain(&MEMORY).nth(i - KEY0).copied().unwrap_or("")
                    };
                    press(h, key);
                    unsafe { SetFocus(item(FIELD)) };
                    let n = text(item(FIELD)).encode_utf16().count();
                    send(item(FIELD), EM_SETSEL, n, n as isize);
                }
                _ => {}
            }
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
    0
}

