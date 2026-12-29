//! Small native rename dialog. The worker owns its message loop, so the bar stays responsive.
use super::*;
use winrust_common::audio::{Endpoint, name};
use windows_sys::Win32::{
    System::SystemServices::{SS_ENDELLIPSIS, SS_NOPREFIX},
    UI::{Controls::{EM_SETLIMITTEXT, EM_SETSEL}, HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI}},
};

const EDIT: i32 = 101;
const STYLE: u32 = WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME as u32;

struct Prompt<'a> {
    device: &'a str,
    original: &'a str,
    at: POINT,
    font: Cell<HFONT>,
    result: RefCell<Option<String>>,
}

unsafe fn init(h: HWND, prompt: &Prompt<'_>) -> bool {
    let monitor = MonitorFromPoint(prompt.at, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..zeroed() };
    if GetMonitorInfoW(monitor, &mut info) == 0 { return false; }
    let (mut dpi, mut dy) = (96, 96);
    GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
    let px = |n| (n * dpi as i32 + 48) / 96;
    let mut rc = RECT { left: 0, top: 0, right: px(382), bottom: px(146) };
    AdjustWindowRectExForDpi(&mut rc, STYLE, 0, WS_EX_TOPMOST, dpi);
    let (w, height) = (rc.right - rc.left, rc.bottom - rc.top);
    let work = info.rcWork;
    let x = (prompt.at.x - w / 2).min(work.right - w).max(work.left);
    let y = (prompt.at.y - height / 2).min(work.bottom - height).max(work.top);
    SetWindowPos(h, HWND_TOPMOST, x, y, w, height, SWP_NOACTIVATE);
    SetWindowTextW(h, wide(labels::rename()).as_ptr());
    prompt.font.set(CreateFontW(-px(14), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr()));
    for (class, title, id, style, [l, t, width, height]) in [
        ("STATIC", prompt.device, 100, SS_NOPREFIX | SS_ENDELLIPSIS, [18, 16, 346, 22]),
        ("EDIT", prompt.original, EDIT, WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32, [18, 43, 346, 26]),
        ("BUTTON", labels::rename(), IDOK, WS_TABSTOP | BS_DEFPUSHBUTTON as u32, [102, 94, 126, 32]),
        ("BUTTON", power_cancel(), IDCANCEL, WS_TABSTOP, [238, 94, 126, 32]),
    ] {
        let child = CreateWindowExW(0, wide(class).as_ptr(), wide(title).as_ptr(), WS_CHILD | WS_VISIBLE | style,
            px(l), px(t), px(width), px(height), h, id as HMENU, GetModuleHandleW(null()), null());
        if child.is_null() { return false; }
        SendMessageW(child, WM_SETFONT, prompt.font.get() as usize, 1);
    }
    let edit = GetDlgItem(h, EDIT);
    SendMessageW(edit, EM_SETLIMITTEXT, name::LIMIT, 0);
    SendMessageW(edit, EM_SETSEL, 0, -1);
    EnableWindow(GetDlgItem(h, IDOK), 0);
    SetForegroundWindow(h);
    SetFocus(edit);
    true
}

fn proposed(original: &str, text: &str) -> Option<String> {
    let text = text.trim();
    (text != original && name::valid(text)).then(|| text.to_string())
}

unsafe fn entry(h: HWND, original: &str) -> Option<String> {
    let mut buf = [0u16; name::LIMIT + 1];
    let n = GetDlgItemTextW(h, EDIT, buf.as_mut_ptr(), buf.len() as i32);
    proposed(original, &String::from_utf16(&buf[..n as usize]).ok()?)
}

unsafe extern "system" fn dialog(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, lp);
        if !init(h, &*(lp as *const Prompt)) { EndDialog(h, -1); }
        return 0; // focus was set explicitly
    }
    if msg == WM_CLOSE { EndDialog(h, IDCANCEL as isize); return 1; }
    if msg != WM_COMMAND { return 0; }
    let Some(prompt) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Prompt).as_ref() else { return 0 };
    match ((wp & 0xffff) as i32, (wp >> 16) as u32) {
        (EDIT, EN_CHANGE) => { EnableWindow(GetDlgItem(h, IDOK), entry(h, prompt.original).is_some() as i32); }
        (IDOK, 0) => {
            if let Some(name) = entry(h, prompt.original) {
                prompt.result.replace(Some(name));
                EndDialog(h, IDOK as isize);
            }
        }
        (IDCANCEL, 0) => { EndDialog(h, IDCANCEL as isize); }
        _ => return 0,
    }
    1
}

unsafe fn run(prompt: &Prompt<'_>, callback: DLGPROC) -> i32 {
    // The empty DWORD-aligned template and prompt live until the modal call returns.
    let template = [STYLE, WS_EX_TOPMOST, 0, 0, 0, 0];
    let answer = DialogBoxIndirectParamW(GetModuleHandleW(null()), template.as_ptr().cast(), null_mut(),
        callback, prompt as *const Prompt as isize) as i32;
    if !prompt.font.get().is_null() { DeleteObject(prompt.font.get()); }
    answer
}

pub(super) unsafe fn ask(dev: &Endpoint, at: POINT) -> bool {
    let Some(original) = name::get(&dev.id) else { return false };
    let prompt = Prompt { device: &dev.name, original: &original, at, font: Cell::new(null_mut()), result: RefCell::new(None) };
    match run(&prompt, Some(dialog)) {
        IDOK => prompt.result.into_inner().is_some_and(|s| name::rename(&dev.id, &original, &s)),
        IDCANCEL => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The real dialog manager, edit and buttons, but no audio backend. Do not assert through a Win32 callback.
    unsafe extern "system" fn exercise(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
        if msg == WM_INITDIALOG {
            let result = dialog(h, msg, wp, lp);
            PostMessageW(h, WM_APP, 0, 0);
            return result;
        }
        if msg != WM_APP { return dialog(h, msg, wp, lp); }
        let edit = GetDlgItem(h, EDIT);
        let save = GetDlgItem(h, IDOK);
        let original = (*(GetWindowLongPtrW(h, GWLP_USERDATA) as *const Prompt)).original;
        let selected = SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_GETSEL, 0, 0) as usize;
        let initial = selected == original.encode_utf16().count() << 16 && IsWindowEnabled(save) == 0;
        SetWindowTextW(edit, wide("   ").as_ptr());
        let empty = IsWindowEnabled(save) == 0;
        SetWindowTextW(edit, wide("  Studio 🎧  ").as_ptr());
        if initial && empty && IsWindowEnabled(save) != 0 {
            let id = if original == "Mic" { IDOK } else { IDCANCEL };
            SendMessageW(h, WM_COMMAND, id as usize, 0);
        } else { EndDialog(h, -2); }
        1
    }

    #[test]
    #[ignore = "briefly opens two native dialogs on an unlocked desktop; no device writes"]
    fn live_rename_dialog_accept_and_cancel() {
        for (original, expected, answer) in [("Mic", Some("Studio 🎧"), IDOK), ("A&B 🎧", None, IDCANCEL)] {
            let prompt = Prompt { device: "USB", original, at: POINT { x: 420, y: 310 },
                font: Cell::new(null_mut()), result: RefCell::new(None) };
            let code = unsafe { run(&prompt, Some(exercise)) };
            assert_eq!(code, answer);
            assert_eq!(prompt.result.borrow().as_deref(), expected);
        }
    }

    #[test]
    fn submit_requires_a_real_name_change() {
        for text in ["", "   ", "  Mic ", "Mic", "a\0b"] { assert_eq!(proposed("Mic", text), None); }
        assert_eq!(proposed("Mic", "  USB 🎙  ").as_deref(), Some("USB 🎙"));
    }
}
