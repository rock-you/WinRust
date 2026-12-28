//! The text fields of the window: the search on the Apps page, and the key handling every field shares.

use super::*;

// Keep the search box in the fixed title area when the list scrolls.
pub(super) fn search_rect(cw: i32, dpi: i32) -> (RECT, RECT) {
    let p = |n: i32| n * dpi / 96;
    let (l, right) = col(cw, dpi);
    let width = ((right - l) / 2).min(p(320));
    let r = RECT { left: right - width, top: p(52), right, bottom: p(84) };
    (r, RECT { left: r.left + p(34), top: p(58), right: right - p(8), bottom: p(79) })
}

pub(super) unsafe fn open_app_search(hwnd: HWND) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (dpi, font) = APP.with_borrow(|a| (a.dpi, a.fonts[0]));
        let (_, e) = search_rect(rc.right, dpi);
        let style = WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32;
        let ed = CreateWindowExW(0, wide("EDIT").as_ptr(), null(), style, e.left, e.top, e.right - e.left, e.bottom - e.top, hwnd, APP_SEARCH as HMENU, GetModuleHandleW(null()), null());
        if ed.is_null() { return; }
        SendMessageW(ed, WM_SETFONT, font as usize, 0);
        SendMessageW(ed, EM_LIMITTEXT, 256, 0);
        EDIT_PROC.store(SetWindowLongPtrW(ed, GWLP_WNDPROC, edit_proc as *const () as isize), std::sync::atomic::Ordering::Relaxed);
        SetFocus(ed);
    }
}

pub(super) static EDIT_PROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

thread_local! {
    static SETTING_APP_SEARCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct SearchGuard(bool);
impl Drop for SearchGuard {
    fn drop(&mut self) { SETTING_APP_SEARCH.set(self.0); }
}

pub(crate) fn setting_app_search() -> bool { SETTING_APP_SEARCH.get() }

/// Updates the Apps search box text without triggering a user-edit `EN_CHANGE` cycle.
pub(crate) unsafe fn set_app_search_text(hwnd: HWND, text: &str) {
    unsafe {
        let ed = GetDlgItem(hwnd, APP_SEARCH);
        if ed.is_null() { return; }
        let _guard = SearchGuard(SETTING_APP_SEARCH.replace(true));
        SetWindowTextW(ed, wide(text).as_ptr());
        let n = text.encode_utf16().count();
        SendMessageW(ed, EM_SETSEL, n, n as isize);
    }
}

/// Pre-fills the Installed apps search box from a CLI or reopen request and refreshes the page.
pub(crate) unsafe fn apply_app_query(hwnd: HWND, query: &str) {
    let q = normalize_app_query(query);
    if q.is_empty() { return; }
    APP.with_borrow_mut(|a| {
        filter_apps(a, &q);
        a.app_query_auto = true;
    });
    unsafe {
        set_app_search_text(hwnd, &q);
        refresh_page(hwnd);
    }
}

/// Ctrl without Alt: AltGr is Ctrl+Alt and types letters.
fn ctrl() -> bool { unsafe { GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0 } }

/// The field's own procedure, which keeps Enter and Esc (a single-line edit only beeps at them) for the window.
pub(super) unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if GetDlgCtrlID(h) == sidebar::NAV_SEARCH {
            match (msg, wp as u16) {
                (WM_KEYDOWN, VK_RETURN | VK_ESCAPE | VK_UP | VK_DOWN) => { PostMessageW(GetParent(h), WM_NAV_KEY, wp, 0); return 0; }
                (WM_KEYDOWN, VK_K | VK_F | VK_A) if ctrl() => { SendMessageW(h, EM_SETSEL, 0, -1); return 0; }
                (WM_KEYDOWN, VK_TAB) => { SetFocus(GetParent(h)); PostMessageW(GetParent(h), msg, wp, lp); return 0; } // on to the page
                (WM_CHAR, 1 | 6 | 9 | 11 | 13 | 27) => return 0, // what those keys would type (or beep at)
                _ => {}
            }
        }
        if msg == WM_KEYDOWN && GetDlgCtrlID(h) == APP_SEARCH {
            match wp as u16 {
                VK_ESCAPE if GetWindowTextLengthW(h) > 0 => { SetWindowTextW(h, wide("").as_ptr()); return 0; }
                VK_RETURN => { SetFocus(GetParent(h)); return 0; }
                VK_TAB => { SetFocus(GetParent(h)); PostMessageW(GetParent(h), msg, wp, lp); return 0; }
                VK_ESCAPE | VK_UP | VK_DOWN => { PostMessageW(GetParent(h), msg, wp, lp); return 0; }
                VK_K if ctrl() => { PostMessageW(GetParent(h), msg, wp, lp); return 0; }
                VK_F | VK_A if ctrl() => { SendMessageW(h, EM_SETSEL, 0, -1); return 0; }
                _ => {}
            }
        }
        match msg {
            WM_SYSKEYDOWN if wp == VK_LEFT as usize => { PostMessageW(GetParent(h), msg, wp, lp); 0 } // back
            WM_KEYDOWN if wp == VK_RETURN as usize || wp == VK_ESCAPE as usize => {
                PostMessageW(GetParent(h), WM_EDIT_KEY, wp, 0); // posted: the field is destroyed there
                0
            }
            WM_CHAR if wp == 13 || wp == 27 || (matches!(wp, 1 | 6 | 9 | 11) && GetDlgCtrlID(h) == APP_SEARCH) => 0,
            WM_CHAR if wp == 1 => { SendMessageW(h, EM_SETSEL, 0, -1); 0 } // Ctrl+A in a prompt
            WM_CHAR if wp == winrust_common::edits::CTRL_BACKSPACE => { winrust_common::edits::delete_word(h); 0 }
            _ => CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(EDIT_PROC.load(std::sync::atomic::Ordering::Relaxed)), h, msg, wp, lp),
        }
    }
}

/// Moves the edit fields (the prompt's field, the Apps search and the sidebar search) to where the layout at `dpi` draws them.
pub(crate) unsafe fn place_edits(hwnd: HWND, dpi: i32) {
    unsafe {
        let ed = APP.with_borrow(|a| a.edit);
        let search = GetDlgItem(hwnd, APP_SEARCH);
        let nav = GetDlgItem(hwnd, sidebar::NAV_SEARCH);
        if ed != 0 || !search.is_null() || !nav.is_null() {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            if ed != 0 {
                let e = bar(rc.right, rc.bottom, dpi).1;
                MoveWindow(ed as HWND, e.left, e.top, e.right - e.left, e.bottom - e.top, 1);
            }
            if !search.is_null() {
                let e = search_rect(rc.right, dpi).1;
                MoveWindow(search, e.left, e.top, e.right - e.left, e.bottom - e.top, 1);
            }
            if !nav.is_null() {
                let e = sidebar::field(dpi);
                MoveWindow(nav, e.left, e.top, e.right - e.left, e.bottom - e.top, 1);
            }
        }
    }
}

#[test]
fn ctrl_a_selects_the_custom_dns_text() {
    unsafe {
        open_prompt(HWND_MESSAGE, Prompt::Dns("192.0.2.1, 192.0.2.2".into()));
        let h = APP.with_borrow(|a| a.edit as HWND);
        assert!(!h.is_null());
        SendMessageW(h, EM_SETSEL, 4, 4); // move the caret off the initial selection
        SendMessageW(h, WM_CHAR, 1, 1); // Ctrl+A
        SendMessageW(h, WM_CHAR, b'9' as usize, 1);
        let text = edit_text(h as isize);
        close_prompt(HWND_MESSAGE);
        assert_eq!(text, "9");
    }
}
