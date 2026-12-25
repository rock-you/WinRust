use super::{client, ctl, from_w, place, px, send, set_text, text, w, window};
use crate::theme;
use std::cell::Cell;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::*,
    UI::{
        Controls::{Dialogs::*, EM_SETEXTENDEDSTYLE, EM_SETLIMITTEXT, EM_SETSEL, ES_EX_CONVERT_EOL_ON_PASTE},
        Input::KeyboardAndMouse::{EnableWindow, GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_TAB},
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

// ---- dialogs ----
fn file_dialog(owner: HWND, save: bool, initial: &str, filter: &str) -> Option<std::path::PathBuf> {
    let mut buf = vec![0u16; 32768];
    for (d, s) in buf.iter_mut().zip(initial.encode_utf16().take(32000)) {
        *d = s;
    }
    // the first filter's extension, added when the typed name has none (else "notes" saves with no .txt)
    let def_ext = filter.split('|').next().and_then(|p| p.strip_prefix("*.")).filter(|e| !e.is_empty() && *e != "*").map(w);
    let filter = w(&filter.replace('|', "\0"));
    let mut o: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    o.hwndOwner = owner;
    o.lpstrFilter = filter.as_ptr();
    o.lpstrFile = buf.as_mut_ptr();
    o.nMaxFile = buf.len() as u32;
    o.lpstrDefExt = def_ext.as_ref().map_or(std::ptr::null(), |e| e.as_ptr());
    o.Flags = OFN_NOCHANGEDIR | OFN_HIDEREADONLY | if save { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST };
    let ok = unsafe { if save { GetSaveFileNameW(&mut o) } else { GetOpenFileNameW(&mut o) } } != 0;
    ok.then(|| from_w(&buf).into())
}

pub fn open_file(owner: HWND, filter: &str) -> Option<std::path::PathBuf> {
    winrust_picker::choose(owner, filter, || file_dialog(owner, false, "", filter))
}

pub fn save_file(owner: HWND, initial: &str, filter: &str) -> Option<std::path::PathBuf> {
    file_dialog(owner, true, initial, filter)
}

thread_local!(static PROMPT: Cell<i32> = const { Cell::new(0) }); // 0 open, 1 OK, 2 cancel

unsafe extern "system" fn prompt_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND if (wp & 0xffff) == IDOK as usize || (wp & 0xffff) == IDCANCEL as usize => {
            PROMPT.set(if (wp & 0xffff) == IDOK as usize { 1 } else { 2 });
            0
        }
        WM_CLOSE => {
            PROMPT.set(2);
            0
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

/// The multi-line box would keep every key: Tab, Esc and Ctrl+Enter go to the dialog, a plain Enter is a new line.
unsafe extern "system" fn lines_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    let code = unsafe { DefSubclassProc(h, msg, wp, lp) };
    if msg != WM_GETDLGCODE || lp == 0 || unsafe { (*(lp as *const MSG)).message } != WM_KEYDOWN {
        return code;
    }
    match wp as u16 {
        VK_TAB | VK_ESCAPE => {}
        VK_RETURN if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => {}
        _ => return code,
    }
    code & !((DLGC_WANTALLKEYS | DLGC_WANTTAB) as LRESULT)
}

/// A modal one-line input box. None = cancelled.
pub fn prompt(owner: HWND, title: &str, initial: &str) -> Option<String> {
    ask(owner, title, initial, false)
}

/// The same with a multi-line box for text of any length; lines end with CRLF. Ctrl+Enter is OK.
pub fn prompt_lines(owner: HWND, title: &str, initial: &str) -> Option<String> {
    ask(owner, title, initial, true)
}

fn ask(owner: HWND, title: &str, initial: &str, lines: bool) -> Option<String> {
    let (width, height) = if lines { (520, 360) } else { (420, 140) };
    let h = window("wintools-prompt", title, width, height, prompt_proc, WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME);
    // not id 1: that is IDOK, and the edit's focus notice would press it
    let many = if lines { WS_VSCROLL | WS_HSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32 } else { 0 };
    let edit = ctl(h, "EDIT", if lines { "" } else { initial }, WS_TABSTOP | ES_AUTOHSCROLL as u32 | many, WS_EX_CLIENTEDGE, 100);
    send(edit, EM_SETLIMITTEXT, if lines { 0 } else { 0x10000 }, 0); // 0 = as much as the control can hold
    if lines {
        send(edit, EM_SETEXTENDEDSTYLE, ES_EX_CONVERT_EOL_ON_PASTE as usize, ES_EX_CONVERT_EOL_ON_PASTE as isize);
        unsafe { SetWindowSubclass(edit, Some(lines_proc), 1, 0) };
        set_text(edit, initial); // after the limit is lifted
    }
    let ok = ctl(h, "BUTTON", "OK", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 0, IDOK as usize);
    let no = ctl(h, "BUTTON", winrust_common::t!("Отмена", "Cancel", tw: "取消", uk: "Скасувати", es: "Cancelar"), WS_TABSTOP, 0, IDCANCEL as usize);
    let (cx, cy) = client(h);
    place(edit, px(12), px(16), cx - px(24), if lines { cy - px(68) } else { px(24) });
    place(ok, cx - px(196), cy - px(40), px(90), px(28));
    place(no, cx - px(100), cy - px(40), px(90), px(28));
    theme::attach(h);
    PROMPT.set(0);
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(owner, &mut r);
        SetWindowPos(h, null_mut(), r.left + px(80), r.top + px(80), 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        EnableWindow(owner, 0);
        crate::anim::open(h);
        ShowWindow(h, SW_SHOW);
        SetFocus(edit);
        send(edit, EM_SETSEL, 0, if lines { 0 } else { -1 }); // many lines: a stray key must not replace them all
        let mut m: MSG = std::mem::zeroed();
        while PROMPT.get() == 0 && winrust_common::msg::next(&mut m) {
            if IsDialogMessageW(h, &m) == 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        let r = (PROMPT.get() == 1).then(|| text(edit));
        EnableWindow(owner, 1);
        DestroyWindow(h);
        SetForegroundWindow(owner);
        r
    }
}

