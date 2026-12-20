//! `#32770` Common File Open/Save Dialog Jump Assistant & Ctrl+G DIR_ONLY Quick Jump (#ProductivitySuite).
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(dead_code)] // fork WIP: no caller routes this subsystem from main() yet (fork HEAD state, kept for the upcoming wiring)
use serde::Deserialize;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicIsize, Ordering::Relaxed},
};
use windows::{
    Win32::{
        System::{
            Com::{CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
            Variant::VARIANT,
        },
        UI::Shell::{IShellWindows, IWebBrowserApp, ShellWindows},
    },
    core::Interface,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        Input::KeyboardAndMouse::{SetFocus, VK_RETURN},
        WindowsAndMessaging::*,
    },
};

const MSG_OPEN_SEARCH: u32 = WM_APP + 55;
const MSG_SEARCH_ENTER: u32 = WM_APP + 56;

#[derive(Deserialize)]
struct ActiveTabsFile {
    #[serde(default)]
    active: String,
    #[serde(default)]
    tabs: Vec<String>,
}

static EVENT_HOOK: AtomicIsize = AtomicIsize::new(0);
static LAST_DLG: AtomicIsize = AtomicIsize::new(0);
static BAR_HWND: AtomicIsize = AtomicIsize::new(0);
static SEARCH_POPUP: AtomicIsize = AtomicIsize::new(0);
static SEARCH_EDIT: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone)]
struct JumpEntry {
    label: String,
    path: String,
    rect: RECT,
}

thread_local! {
    static BAR_ENTRIES: RefCell<Vec<JumpEntry>> = const { RefCell::new(Vec::new()) };
    static BAR_HOVER: RefCell<Option<usize>> = const { RefCell::new(None) };
    static SEARCH_BTN_RECT: RefCell<RECT> = const { RefCell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static SEARCH_RESULTS: RefCell<Vec<(String, RECT)>> = const { RefCell::new(Vec::new()) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn class_name(hw: HWND) -> String {
    if hw.is_null() {
        return String::new();
    }
    let mut b = [0u16; 64];
    let n = GetClassNameW(hw, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

/// Decides whether an existing filename field text should be preserved across folder navigation.
pub fn should_restore_filename(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty() && !t.contains(['\\', '/', ':'])
}

/// Parses a `file:///C:/foo%20bar` URL into a local `PathBuf`.
pub fn decode_file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:///")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let b = rest.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&rest[i + 1..i + 3], 16) {
                bytes.push(v);
                i += 3;
                continue;
            }
        }
        bytes.push(if b[i] == b'/' { b'\\' } else { b[i] });
        i += 1;
    }
    let s = String::from_utf8(bytes).ok()?;
    let p = PathBuf::from(s);
    p.is_dir().then_some(p)
}

/// Finds the filename Edit control inside a `#32770` common Open/Save dialog.
unsafe fn find_filename_edit(dlg: HWND) -> Option<HWND> {
    let cmb = GetDlgItem(dlg, 1148); // cmb13 (ComboBoxEx32)
    if !cmb.is_null() {
        let edit = FindWindowExW(cmb, null_mut(), wide("Edit").as_ptr(), null());
        if !edit.is_null() {
            return Some(edit);
        }
        let inner_cb = FindWindowExW(cmb, null_mut(), wide("ComboBox").as_ptr(), null());
        if !inner_cb.is_null() {
            let edit2 = FindWindowExW(inner_cb, null_mut(), wide("Edit").as_ptr(), null());
            if !edit2.is_null() {
                return Some(edit2);
            }
        }
    }
    let edt1 = GetDlgItem(dlg, 1152); // edt1 legacy Edit
    if !edt1.is_null() && class_name(edt1) == "Edit" {
        return Some(edt1);
    }
    None
}

unsafe fn is_file_dialog(hw: HWND) -> bool {
    !hw.is_null()
        && IsWindowVisible(hw) != 0
        && class_name(hw) == "#32770"
        && find_filename_edit(hw).is_some()
        && !GetDlgItem(hw, 1).is_null()
}

unsafe fn read_window_text(hw: HWND) -> String {
    let len = GetWindowTextLengthW(hw).max(0) as usize;
    let mut b = vec![0u16; len + 1];
    let n = GetWindowTextW(hw, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

/// Navigates `#32770` `dlg` to `target_dir` while strictly preserving any typed Save-As filename.
pub unsafe fn navigate_dialog(dlg: HWND, target_dir: &str) {
    if dlg.is_null() || IsWindow(dlg) == 0 || target_dir.trim().is_empty() {
        return;
    }
    let Some(edit) = find_filename_edit(dlg) else { return };
    let prev_name = read_window_text(edit);
    let preserve = should_restore_filename(&prev_name);

    let wdir = wide(target_dir);
    SendMessageW(edit, WM_SETTEXT, 0, wdir.as_ptr() as isize);
    PostMessageW(dlg, WM_COMMAND, 1 /* IDOK */, GetDlgItem(dlg, 1) as isize);

    if preserve {
        let dlg_id = dlg as isize;
        let edit_id = edit as isize;
        let saved_dir = target_dir.to_string();
        std::thread::spawn(move || unsafe {
            std::thread::sleep(std::time::Duration::from_millis(90));
            let d = dlg_id as HWND;
            let e = edit_id as HWND;
            if IsWindow(d) != 0 && IsWindow(e) != 0 {
                let cur = read_window_text(e);
                if cur.is_empty() || cur.eq_ignore_ascii_case(&saved_dir) {
                    let wn = wide(&prev_name);
                    SendMessageW(e, WM_SETTEXT, 0, wn.as_ptr() as isize);
                }
            }
        });
    }

    // Record into MRU recent_dirs
    let mut cfg = winrust_common::config::load();
    cfg.dialog_assistant.recent_dirs.retain(|d| !d.eq_ignore_ascii_case(target_dir));
    cfg.dialog_assistant.recent_dirs.insert(0, target_dir.to_string());
    cfg.dialog_assistant.recent_dirs.truncate(8);
    let _ = winrust_common::config::save(&cfg);
}

fn gather_explorer_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(sw) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_LOCAL_SERVER) {
            if let Ok(count) = sw.Count() {
                for i in 0..count {
                    let v = VARIANT::from(i);
                    let Ok(item) = sw.Item(&v) else { continue };
                    let Ok(wb) = item.cast::<IWebBrowserApp>() else { continue };
                    if let Ok(url) = wb.LocationURL() {
                        if let Some(p) = decode_file_url(&url.to_string()) {
                            out.push(p);
                        }
                    }
                }
            }
        }
        CoUninitialize();
    }
    out
}

fn gather_jump_folders() -> Vec<(String, String)> {
    let mut res: Vec<(String, String)> = Vec::new();
    let mut push = |tag: &str, path_str: &str| {
        let p = Path::new(path_str);
        if !p.is_dir() {
            return;
        }
        if res.iter().any(|(_, e)| e.eq_ignore_ascii_case(path_str)) {
            return;
        }
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| path_str.to_string());
        res.push((format!("{tag}: {name}"), path_str.to_string()));
    };

    // 1. rust-explorer active tabs
    let tabs_file = winrust_common::config::data_dir().join("active-tabs.json");
    if let Ok(raw) = std::fs::read_to_string(tabs_file) {
        if let Ok(parsed) = serde_json::from_str::<ActiveTabsFile>(&raw) {
            if !parsed.active.is_empty() {
                push("Tab", &parsed.active);
            }
            for t in parsed.tabs {
                push("Tab", &t);
            }
        }
    }

    // 2. Open Explorer windows
    for p in gather_explorer_dirs() {
        push("Exp", &p.to_string_lossy());
    }

    // 3. Recent dialog jumps
    let cfg = winrust_common::config::load();
    for r in cfg.dialog_assistant.recent_dirs {
        push("Recent", &r);
    }

    res.truncate(7);
    res
}

unsafe fn paint_bar(hw: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hw, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hw, &mut cr);
    let (mem, bmp) = (CreateCompatibleDC(dc), CreateCompatibleBitmap(dc, cr.right, cr.bottom));
    let ob = SelectObject(mem, bmp);

    let pal = winrust_common::style::pal();
    let bg = CreateSolidBrush(pal.bg);
    FillRect(mem, &cr, bg);
    DeleteObject(bg);
    let border = CreateSolidBrush(pal.line);
    FrameRect(mem, &cr, border);
    DeleteObject(border);

    let f = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::ui_face()).as_ptr());
    let of = SelectObject(mem, f);
    SetBkMode(mem, TRANSPARENT as i32);

    let hov = BAR_HOVER.with_borrow(|h| *h);
    let entries = BAR_ENTRIES.with_borrow(|v| v.clone());
    for (idx, ent) in entries.iter().enumerate() {
        let b = CreateSolidBrush(if hov == Some(idx) { pal.active } else { pal.hover });
        FillRect(mem, &ent.rect, b);
        DeleteObject(b);
        SetTextColor(mem, pal.text);
        let mut r = RECT { left: ent.rect.left + 8, top: ent.rect.top, right: ent.rect.right - 8, bottom: ent.rect.bottom };
        let w = wide(&ent.label);
        DrawTextW(mem, w.as_ptr(), -1, &mut r, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
    }

    let sr = SEARCH_BTN_RECT.with_borrow(|r| *r);
    if sr.right > sr.left {
        let b = CreateSolidBrush(pal.accent);
        FillRect(mem, &sr, b);
        DeleteObject(b);
        SetTextColor(mem, winrust_common::style::on_accent());
        let mut r = sr;
        let w = wide("Ctrl+G");
        DrawTextW(mem, w.as_ptr(), -1, &mut r, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }

    SelectObject(mem, of);
    DeleteObject(f);
    BitBlt(dc, 0, 0, cr.right, cr.bottom, mem, 0, 0, SRCCOPY);
    SelectObject(mem, ob);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hw, &ps);
}

unsafe fn layout_and_show_bar(dlg: HWND) {
    let folders = gather_jump_folders();
    if folders.is_empty() && winrust_common::config::load().hotkeys.dialog_jump.is_empty() {
        return;
    }
    let mut dr: RECT = std::mem::zeroed();
    if GetWindowRect(dlg, &mut dr) == 0 {
        return;
    }
    let bar_w = (dr.right - dr.left).max(360);
    let bar_h = 34;
    let bar_y = if dr.top >= bar_h + 6 { dr.top - bar_h - 4 } else { dr.bottom + 4 };

    let mut x = 8;
    let mut entries = Vec::new();
    let search_w = 68;
    let avail = bar_w - search_w - 16;
    for (lbl, path) in folders {
        let chip_w = (lbl.chars().count() as i32 * 8 + 20).clamp(76, 170);
        if x + chip_w > avail {
            break;
        }
        entries.push(JumpEntry {
            label: lbl,
            path,
            rect: RECT { left: x, top: 5, right: x + chip_w, bottom: bar_h - 5 },
        });
        x += chip_w + 6;
    }
    BAR_ENTRIES.set(entries);
    SEARCH_BTN_RECT.set(RECT { left: bar_w - search_w - 8, top: 5, right: bar_w - 8, bottom: bar_h - 5 });

    let bw = ensure_bar_hwnd();
    if !bw.is_null() {
        LAST_DLG.store(dlg as isize, Relaxed);
        SetWindowPos(bw, HWND_TOPMOST, dr.left, bar_y, bar_w, bar_h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(bw, null(), 0);
    }
}

unsafe extern "system" fn bar_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { bar_proc_body(hw, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hw, msg, wp, lp) })
}

unsafe fn bar_proc_body(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            paint_bar(hw);
            return 0;
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
            let hit = BAR_ENTRIES.with_borrow(|v| {
                v.iter().position(|e| x >= e.rect.left && x < e.rect.right && y >= e.rect.top && y < e.rect.bottom)
            });
            let changed = BAR_HOVER.with_borrow_mut(|h| {
                let c = *h != hit;
                *h = hit;
                c
            });
            if changed {
                InvalidateRect(hw, null(), 0);
            }
            return 0;
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
            let sr = SEARCH_BTN_RECT.with_borrow(|r| *r);
            let dlg = LAST_DLG.load(Relaxed) as HWND;
            if x >= sr.left && x < sr.right && y >= sr.top && y < sr.bottom {
                open_search_popup(dlg);
                return 0;
            }
            let picked = BAR_ENTRIES.with_borrow(|v| {
                v.iter().find(|e| x >= e.rect.left && x < e.rect.right && y >= e.rect.top && y < e.rect.bottom).map(|e| e.path.clone())
            });
            if let Some(path) = picked {
                navigate_dialog(dlg, &path);
            }
            return 0;
        }
        MSG_OPEN_SEARCH => {
            open_search_popup(wp as HWND);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hw, msg, wp, lp)
}

unsafe fn ensure_bar_hwnd() -> HWND {
    let cur = BAR_HWND.load(Relaxed) as HWND;
    if !cur.is_null() && IsWindow(cur) != 0 {
        return cur;
    }
    let inst = GetModuleHandleW(null());
    let cls = wide("WinRustDialogBar");
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(bar_proc),
        hInstance: inst,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: cls.as_ptr(),
        ..std::mem::zeroed()
    });
    let hw = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        cls.as_ptr(),
        wide("WinRustDialogBar").as_ptr(),
        WS_POPUP,
        0,
        0,
        400,
        34,
        null_mut(),
        null_mut(),
        inst,
        null(),
    );
    BAR_HWND.store(hw as isize, Relaxed);
    hw
}

unsafe extern "system" fn search_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { search_proc_body(hw, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hw, msg, wp, lp) })
}

unsafe fn search_proc_body(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND if (wp >> 16) as u32 == 0x0300 /* EN_CHANGE */ => {
            let edit = SEARCH_EDIT.load(Relaxed) as HWND;
            if !edit.is_null() {
                let q = read_window_text(edit);
                let dirs: Vec<String> = if q.trim().is_empty() {
                    gather_jump_folders().into_iter().map(|(_, p)| p).collect()
                } else {
                    winrust_common::search::ask_all(&format!("DIR_ONLY {}", q.trim()))
                        .into_iter()
                        .take(8)
                        .collect()
                };
                let rows: Vec<(String, RECT)> = dirs
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| (p, RECT { left: 8, top: 44 + i as i32 * 28, right: 512, bottom: 70 + i as i32 * 28 }))
                    .collect();
                SEARCH_RESULTS.set(rows);
                InvalidateRect(hw, null(), 0);
            }
            return 0;
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hw, &mut ps);
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(hw, &mut cr);
            let pal = winrust_common::style::pal();
            let bg = CreateSolidBrush(pal.bg);
            FillRect(dc, &cr, bg);
            DeleteObject(bg);
            let border = CreateSolidBrush(pal.accent);
            FrameRect(dc, &cr, border);
            DeleteObject(border);

            let f = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::ui_face()).as_ptr());
            let of = SelectObject(dc, f);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, pal.text);

            let res = SEARCH_RESULTS.with_borrow(|v| v.clone());
            for (path, rect) in res {
                let hb = CreateSolidBrush(pal.hover);
                FillRect(dc, &rect, hb);
                DeleteObject(hb);
                let mut r = RECT { left: rect.left + 8, top: rect.top, right: rect.right - 8, bottom: rect.bottom };
                let w = wide(&path);
                DrawTextW(dc, w.as_ptr(), -1, &mut r, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
            }
            SelectObject(dc, of);
            DeleteObject(f);
            EndPaint(hw, &ps);
            return 0;
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
            let picked = SEARCH_RESULTS.with_borrow(|v| {
                v.iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|(p, _)| p.clone())
            });
            if let Some(p) = picked {
                ShowWindow(hw, SW_HIDE);
                navigate_dialog(LAST_DLG.load(Relaxed) as HWND, &p);
            }
            return 0;
        }
        WM_ACTIVATE if (wp & 0xffff) == 0 => {
            ShowWindow(hw, SW_HIDE);
            return 0;
        }
        MSG_SEARCH_ENTER => {
            let first = SEARCH_RESULTS.with_borrow(|v| v.first().map(|(p, _)| p.clone()));
            if let Some(p) = first {
                ShowWindow(hw, SW_HIDE);
                navigate_dialog(LAST_DLG.load(Relaxed) as HWND, &p);
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hw, msg, wp, lp)
}

pub fn handle_search_enter(hwnd: HWND, msg: u32, vk: WPARAM) -> bool {
    if msg == WM_KEYDOWN && vk == VK_RETURN as usize && hwnd as isize == SEARCH_EDIT.load(Relaxed) && hwnd as isize != 0 {
        let pop = SEARCH_POPUP.load(Relaxed) as HWND;
        if !pop.is_null() {
            unsafe { PostMessageW(pop, MSG_SEARCH_ENTER, 0, 0) };
        }
        return true;
    }
    false
}

pub unsafe fn open_search_popup(dlg: HWND) {
    if dlg.is_null() || IsWindow(dlg) == 0 {
        return;
    }
    LAST_DLG.store(dlg as isize, Relaxed);
    let mut pop = SEARCH_POPUP.load(Relaxed) as HWND;
    if pop.is_null() || IsWindow(pop) == 0 {
        let inst = GetModuleHandleW(null());
        let cls = wide("WinRustDialogSearch");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(search_proc),
            hInstance: inst,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: cls.as_ptr(),
            ..std::mem::zeroed()
        });
        pop = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            cls.as_ptr(),
            wide("Jump to Folder").as_ptr(),
            WS_POPUP,
            0,
            0,
            520,
            280,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | 0x0080 /* ES_AUTOHSCROLL */,
            8,
            8,
            504,
            28,
            pop,
            101 as HMENU,
            inst,
            null(),
        );
        SEARCH_POPUP.store(pop as isize, Relaxed);
        SEARCH_EDIT.store(edit as isize, Relaxed);
    }
    let edit = SEARCH_EDIT.load(Relaxed) as HWND;
    if !edit.is_null() {
        SendMessageW(edit, WM_SETTEXT, 0, wide("").as_ptr() as isize);
    }
    let initial: Vec<(String, RECT)> = gather_jump_folders()
        .into_iter()
        .enumerate()
        .map(|(i, (_, p))| (p, RECT { left: 8, top: 44 + i as i32 * 28, right: 512, bottom: 70 + i as i32 * 28 }))
        .collect();
    SEARCH_RESULTS.set(initial);

    let mut dr: RECT = std::mem::zeroed();
    GetWindowRect(dlg, &mut dr);
    SetWindowPos(pop, HWND_TOPMOST, dr.left + 16, dr.top + 36, 520, 280, SWP_SHOWWINDOW);
    SetForegroundWindow(pop);
    if !edit.is_null() {
        SetFocus(edit);
    }
}

unsafe extern "system" fn win_event_proc(_: HWINEVENTHOOK, _ev: u32, hw: HWND, id_obj: i32, id_child: i32, _tid: u32, _ms: u32) {
    // the net: a dropped foreground event self-heals on the next one, an aborted reshell does not
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { win_event_body(hw, id_obj, id_child) }));
}

unsafe fn win_event_body(hw: HWND, id_obj: i32, id_child: i32) {
    if id_obj != 0 || id_child != 0 {
        return;
    }
    let cfg = winrust_common::config::load();
    if !cfg.dialog_assistant.enabled {
        return;
    }
    let fg = GetForegroundWindow();
    if is_file_dialog(fg) {
        layout_and_show_bar(fg);
    } else if is_file_dialog(hw) {
        layout_and_show_bar(hw);
    } else {
        let bw = BAR_HWND.load(Relaxed) as HWND;
        let pop = SEARCH_POPUP.load(Relaxed) as HWND;
        if fg != bw && fg != pop && !bw.is_null() && IsWindowVisible(bw) != 0 {
            ShowWindow(bw, SW_HIDE);
        }
    }
}

/// Checks if `Ctrl+G` (or configured `dialog_jump`) was pressed while a `#32770` file dialog is active.
pub unsafe fn handle_hotkey(vk: u32, down: bool, ctrl: bool, alt: bool, shift: bool, win: bool) -> bool {
    if !down {
        return false;
    }
    let cfg = winrust_common::config::load();
    if !cfg.dialog_assistant.enabled {
        return false;
    }
    let Some((mods, hvk)) = winrust_common::config::parse_hotkey(&cfg.hotkeys.dialog_jump) else {
        return false;
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
    if vk != hvk
        || ctrl != (mods & MOD_CONTROL != 0)
        || alt != (mods & MOD_ALT != 0)
        || shift != (mods & MOD_SHIFT != 0)
        || win != (mods & MOD_WIN != 0)
    {
        return false;
    }
    let fg = GetForegroundWindow();
    if !is_file_dialog(fg) {
        return false;
    }
    let fg_raw = fg as isize;
    std::thread::spawn(move || unsafe {
        let bw = BAR_HWND.load(Relaxed) as HWND;
        if !bw.is_null() {
            PostMessageW(bw, MSG_OPEN_SEARCH, fg_raw as usize, 0);
        } else {
            open_search_popup(fg_raw as HWND);
        }
    });
    true
}

/// Installs or removes `#32770` WinEvent hook based on `Config.dialog_assistant.enabled`.
pub fn sync() {
    let want = winrust_common::config::load().dialog_assistant.enabled;
    let cur = EVENT_HOOK.load(Relaxed);
    if want && cur == 0 {
        let h = unsafe { SetWinEventHook(0x0003 /* EVENT_SYSTEM_FOREGROUND */, 0x8002 /* EVENT_OBJECT_SHOW */, null_mut(), Some(win_event_proc), 0, 0, 2) };
        if !h.is_null() {
            EVENT_HOOK.store(h as isize, Relaxed);
        }
    } else if !want && cur != 0 {
        unsafe { UnhookWinEvent(cur as _) };
        EVENT_HOOK.store(0, Relaxed);
        let bw = BAR_HWND.load(Relaxed) as HWND;
        if !bw.is_null() {
            unsafe { ShowWindow(bw, SW_HIDE) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_as_filename_preservation_ignores_paths() {
        assert!(should_restore_filename("report_final.pdf"));
        assert!(should_restore_filename("新建文档.txt"));
        assert!(!should_restore_filename(""));
        assert!(!should_restore_filename("C:\\Users\\a\\b.txt"));
        assert!(!should_restore_filename("sub/file.txt"));
    }

    #[test]
    fn file_url_decoding_handles_spaces() {
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let url = format!("file:///{}", sys.replace('\\', "/"));
        assert_eq!(decode_file_url(&url), Some(PathBuf::from(sys)));
        assert_eq!(decode_file_url("http://example.com"), None);
    }
}
