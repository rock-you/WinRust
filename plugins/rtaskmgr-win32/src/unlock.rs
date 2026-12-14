//! Zero-resident File Locksmith dialog (`rtaskmgr-win32 --unlock <paths...>`).
//! Uses `winrust_common::locksmith` (Restart Manager L1 + on-demand UAC relaunch L2) and exits immediately on close.
#![allow(unsafe_op_in_unsafe_fn)]
use std::{cell::RefCell, path::PathBuf, ptr::{null, null_mut}};
use winapi::shared::windef::{HWND, POINT, RECT};
use winapi::um::{libloaderapi::GetModuleHandleW, wingdi::*, winuser::*};
use winrust_common::{locksmith::{self, LockingProc}, style, t, tf};

const WIN_W: i32 = 640;
const WIN_H: i32 = 440;
const ROW_H: i32 = 44;
const LIST_TOP: i32 = 64;
const FTR_H: i32 = 54;

struct State {
    hwnd: HWND,
    targets: Vec<PathBuf>,
    lockers: Vec<LockingProc>,
    sel: Option<usize>,
    scroll: i32,
    status: String,
    btn_rects: Vec<(usize, RECT)>,
    row_rects: Vec<(usize, RECT)>,
    font: winapi::shared::windef::HFONT,
    font_sm: winapi::shared::windef::HFONT,
}

thread_local! {
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn refresh() {
    ST.with_borrow_mut(|slot| {
        let Some(st) = slot.as_mut() else { return };
        match locksmith::find_lockers(&st.targets) {
            Ok(list) => {
                st.lockers = list;
                st.sel = (!st.lockers.is_empty()).then_some(0);
                st.status = if st.lockers.is_empty() {
                    t!(
                        "Блокирующих процессов не найдено (возможно, файл занят системой — попробуйте сканировать с правами администратора).",
                        "No locking processes found (if still locked by system/elevated app, try Elevate & Rescan).",
                        zh: "未检测到普通用户态占用进程（若仍无法删除，可尝试右侧“提权深度扫描”）。"
                    ).into()
                } else {
                    tf!("Найдено процессов: {}", "Found {} locking process(es)", zh: "发现 {} 个占用进程", st.lockers.len())
                };
            }
            Err(e) => {
                st.status = tf!("Ошибка: {e}", "Error: {e}", zh: "查询失败：{e}");
            }
        }
        let hw = st.hwnd;
        unsafe { InvalidateRect(hw, null(), 0) };
    });
}

unsafe fn paint(hw: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hw, &mut cr);
    let (w, h) = (cr.right.max(1), cr.bottom.max(1));
    let dc = CreateCompatibleDC(wdc);
    let bmp = CreateCompatibleBitmap(wdc, w, h);
    let old = SelectObject(dc, bmp as _);

    let pal = style::pal();
    let fill = |r: &RECT, col: u32| {
        let b = CreateSolidBrush(col);
        FillRect(dc, r, b);
        DeleteObject(b as _);
    };
    fill(&cr, pal.bg);
    SetBkMode(dc, TRANSPARENT as i32);

    ST.with_borrow_mut(|slot| {
        let Some(st) = slot.as_mut() else { return };
        st.btn_rects.clear();
        st.row_rects.clear();

        // Header: target summary + status
        SelectObject(dc, st.font as _);
        SetTextColor(dc, pal.text);
        let tgt = st.targets.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("; ");
        let mut tr = RECT { left: 16, top: 10, right: w - 16, bottom: 34 };
        let mut wt = wide(&tgt);
        DrawTextW(dc, wt.as_mut_ptr(), -1, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        SelectObject(dc, st.font_sm as _);
        SetTextColor(dc, pal.dim);
        let mut sr = RECT { left: 16, top: 34, right: w - 16, bottom: 56 };
        let mut ws = wide(&st.status);
        DrawTextW(dc, ws.as_mut_ptr(), -1, &mut sr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        // Process list
        let body_bot = h - FTR_H;
        let rgn = CreateRectRgn(8, LIST_TOP, w - 8, body_bot);
        SelectClipRgn(dc, rgn);
        for (i, p) in st.lockers.iter().enumerate() {
            let y = LIST_TOP + i as i32 * ROW_H - st.scroll;
            if y + ROW_H < LIST_TOP || y > body_bot {
                continue;
            }
            let r = RECT { left: 14, top: y + 2, right: w - 14, bottom: y + ROW_H - 2 };
            let is_sel = st.sel == Some(i);
            fill(&r, if is_sel { pal.active } else { pal.hover });
            if is_sel {
                let ab = CreateSolidBrush(pal.accent);
                let ind = RECT { left: r.left, top: r.top + 6, right: r.left + 3, bottom: r.bottom - 6 };
                FillRect(dc, &ind, ab);
                DeleteObject(ab as _);
            }

            SelectObject(dc, st.font as _);
            SetTextColor(dc, pal.text);
            let title = if p.service_name.is_empty() {
                format!("{}  (PID {})", p.app_name, p.pid)
            } else {
                format!("{} [{}]  (PID {})", p.app_name, p.service_name, p.pid)
            };
            let mut lr = RECT { left: r.left + 12, top: r.top + 4, right: r.right - 12, bottom: r.top + 22 };
            let mut wl = wide(&title);
            DrawTextW(dc, wl.as_mut_ptr(), -1, &mut lr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

            SelectObject(dc, st.font_sm as _);
            SetTextColor(dc, pal.dim);
            let mut pr = RECT { left: r.left + 12, top: r.top + 22, right: r.right - 12, bottom: r.bottom - 4 };
            let mut wp = wide(&p.exe_path);
            DrawTextW(dc, wp.as_mut_ptr(), -1, &mut pr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            st.row_rects.push((i, r));
        }
        SelectClipRgn(dc, null_mut());
        DeleteObject(rgn as _);

        // Footer action buttons
        let mut btns: Vec<(usize, &str, bool)> = vec![
            (1, t!("Обновить", "Refresh", zh: "刷新"), false),
            (2, t!("Закрыть мягко", "Gentle Close", zh: "安全关闭窗口"), false),
            (3, t!("Завершить", "End Process", zh: "强制结束进程"), true),
        ];
        if !locksmith::is_elevated() {
            btns.push((4, t!("От имени админа", "Elevate & Rescan", zh: "提权深度扫描"), false));
        }
        btns.push((5, t!("Выход", "Close", zh: "关闭"), false));

        let mut x = 14;
        let by = h - 40;
        SelectObject(dc, st.font_sm as _);
        for (id, label, danger) in btns {
            let bw = if id == 4 || id == 2 || id == 3 { 126 } else { 88 };
            let r = RECT { left: x, top: by, right: x + bw, bottom: by + 28 };
            fill(&r, if danger { 0x002B_2048 } else { pal.hover });
            let brd = CreateSolidBrush(pal.line);
            FrameRect(dc, &r, brd);
            DeleteObject(brd as _);
            SetTextColor(dc, pal.text);
            let mut tr = r;
            let mut wl = wide(label);
            DrawTextW(dc, wl.as_mut_ptr(), -1, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            st.btn_rects.push((id, r));
            x += bw + 8;
        }
    });

    BitBlt(wdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp as _);
    DeleteDC(dc);
    EndPaint(hw, &mut ps);
}

unsafe extern "system" fn proc_wnd(hw: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hw);
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT { x: (lp as i16) as i32, y: ((lp >> 16) as i16) as i32 };
            let row = ST.with_borrow(|s| s.as_ref().and_then(|st| st.row_rects.iter().find(|(_, r)| PtInRect(r, pt) != 0).map(|(i, _)| *i)));
            if let Some(i) = row {
                ST.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.sel = Some(i); });
                InvalidateRect(hw, null(), 0);
                return 0;
            }
            let btn = ST.with_borrow(|s| s.as_ref().and_then(|st| st.btn_rects.iter().find(|(_, r)| PtInRect(r, pt) != 0).map(|(id, _)| *id)));
            match btn {
                Some(1) => refresh(),
                Some(2) => {
                    let pid = ST.with_borrow(|s| s.as_ref().and_then(|st| st.lockers.get(st.sel?).map(|p| p.pid)));
                    if let Some(pid) = pid {
                        locksmith::gentle_close_pid(pid);
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        refresh();
                    }
                }
                Some(3) => {
                    let pid = ST.with_borrow(|s| s.as_ref().and_then(|st| st.lockers.get(st.sel?).map(|p| p.pid)));
                    if let Some(pid) = pid {
                        match locksmith::force_kill_pid(pid) {
                            Ok(()) => {
                                std::thread::sleep(std::time::Duration::from_millis(120));
                                refresh();
                            }
                            Err(e) => {
                                ST.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.status = e; });
                                InvalidateRect(hw, null(), 0);
                            }
                        }
                    }
                }
                Some(4) => {
                    let targets = ST.with_borrow(|s| s.as_ref().map(|st| st.targets.clone()).unwrap_or_default());
                    if let Ok(exe) = std::env::current_exe() {
                        if locksmith::relaunch_elevated_unlock(&exe, &targets).is_ok() {
                            DestroyWindow(hw);
                        }
                    }
                }
                Some(5) => {
                    DestroyWindow(hw);
                }
                _ => {}
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            ST.with_borrow_mut(|s| {
                if let Some(st) = s.as_mut() {
                    let max_s = ((st.lockers.len() as i32 * ROW_H) - (WIN_H - LIST_TOP - FTR_H)).max(0);
                    st.scroll = (st.scroll - delta / 3).clamp(0, max_s);
                }
            });
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE as u16 => {
            DestroyWindow(hw);
            0
        }
        WM_KEYDOWN if wp as u16 == VK_F5 as u16 => {
            refresh();
            0
        }
        WM_CLOSE => {
            DestroyWindow(hw);
            0
        }
        WM_DESTROY => {
            ST.with_borrow_mut(|s| {
                if let Some(st) = s.take() {
                    DeleteObject(st.font as _);
                    DeleteObject(st.font_sm as _);
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

pub fn run(paths: Vec<PathBuf>) {
    unsafe {
        let hi = GetModuleHandleW(null());
        let cls = wide("WinRustLocksmithWnd");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc_wnd);
        wc.hInstance = hi;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpszClassName = cls.as_ptr();
        RegisterClassW(&wc);

        let title = t!("Разблокировка файлов (WinRust)", "File Locksmith (WinRust)", zh: "文件占用解锁 (WinRust)");
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let hw = CreateWindowExW(
            0,
            cls.as_ptr(),
            wide(title).as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            (sw - WIN_W) / 2,
            (sh - WIN_H) / 2,
            WIN_W,
            WIN_H,
            null_mut(),
            null_mut(),
            hi,
            null_mut(),
        );
        if hw.is_null() {
            return;
        }
        let font = CreateFontW(-15, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
        let font_sm = CreateFontW(-12, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
        ST.with_borrow_mut(|s| {
            *s = Some(State {
                hwnd: hw,
                targets: paths,
                lockers: Vec::new(),
                sel: None,
                scroll: 0,
                status: String::new(),
                btn_rects: Vec::new(),
                row_rects: Vec::new(),
                font,
                font_sm,
            });
        });
        refresh();
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
