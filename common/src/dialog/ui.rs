//! Win32 modal dialog loop and preview surface renderer for `crate::dialog::DialogSpec`.
use super::{BTN_CANCEL, DialogLayout, DialogSpec, DialogTheme, RectPx, answer, compute_layout, scale_px};
use super::glass::{build_backdrop, center_rect, free_backdrop};
use super::paint::{Colors, colors_from_theme, current_colors, measure_txt, paint_button, paint_dialog_surface, wide};
use crate::style::mix;
use std::{mem::zeroed, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*, GdiPlus::*},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext},
        Input::KeyboardAndMouse::{GetFocus, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
        WindowsAndMessaging::*,
    },
};

const BS_OWNERDRAW: u32 = 0x000B;
const ODS_SELECTED: u32 = 0x0001;
const ODS_FOCUS: u32 = 0x0010;
const WM_DRAWITEM: u32 = 0x002B;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_MOUSEMOVE_MSG: u32 = 0x0200;

#[repr(C)]
struct DrawItemStruct {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: HWND,
    hdc: HDC,
    rc_item: RECT,
    item_data: usize,
}

struct State<'a> {
    spec: &'a DialogSpec,
    colors: Colors,
    dpi: i32,
    work: RECT,
    owner: HWND,
    themed: bool,
    lo: Option<DialogLayout>,
    backdrop: Option<(HDC, HBITMAP, HGDIOBJ)>,
    hover: i32,
    prev_btn: WNDPROC,
}

unsafe extern "system" fn btn_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_ERASEBKGND { return 1; }
    unsafe {
        let parent = GetParent(h);
        let Some(st) = (GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut State).as_mut() else {
            return DefWindowProcW(h, msg, wp, lp);
        };
        let id = GetDlgCtrlID(h);
        if msg == WM_MOUSEMOVE_MSG && st.hover != id {
            st.hover = id;
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            InvalidateRect(h, null(), 0);
        } else if msg == WM_MOUSELEAVE && st.hover == id {
            st.hover = 0;
            InvalidateRect(h, null(), 0);
        }
        CallWindowProcW(st.prev_btn, h, msg, wp, lp)
    }
}

unsafe extern "system" fn dlg_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(h, GWLP_USERDATA, lp);
            let st = &mut *(lp as *mut State);
            let dc = GetDC(h);
            let max_w = st.work.right - st.work.left - scale_px(32, st.dpi);
            let lo = compute_layout(st.spec, st.dpi, max_w, |s, mw, sz, wt, m| measure_txt(dc, s, mw, st.dpi, sz, wt, m));
            ReleaseDC(h, dc);
            SetWindowTextW(h, wide(&st.spec.title).as_ptr());
            let mut rc = RECT { left: 0, top: 0, right: lo.width, bottom: lo.height };
            AdjustWindowRectEx(&mut rc, GetWindowLongW(h, GWL_STYLE) as u32, 0, GetWindowLongW(h, GWL_EXSTYLE) as u32);
            let (ww, wh) = (rc.right - rc.left, rc.bottom - rc.top);
            let owner_rc = if st.themed && !st.owner.is_null() && IsWindow(st.owner) != 0 {
                let mut orc = RECT::default();
                (GetWindowRect(st.owner, &mut orc) != 0).then_some(orc)
            } else {
                None
            };
            let (x, y) = center_rect(owner_rc, st.work, ww, wh);
            SetWindowPos(h, null_mut(), x, y, ww, wh, SWP_NOZORDER | SWP_NOACTIVATE);
            let dark: i32 = i32::from(!st.colors.light);
            DwmSetWindowAttribute(h, 20, (&dark as *const i32).cast(), 4);
            let corner: i32 = if st.colors.square { 1 } else { 2 };
            DwmSetWindowAttribute(h, 33, (&corner as *const i32).cast(), 4);
            let border = if st.themed { mix(st.colors.bg, st.colors.text, if st.colors.light { 0.2 } else { 0.32 }) } else { st.colors.line };
            DwmSetWindowAttribute(h, 34, (&border as *const u32).cast(), 4);
            DwmSetWindowAttribute(h, 35, (&st.colors.bg as *const u32).cast(), 4);
            DwmSetWindowAttribute(h, 36, (&st.colors.text as *const u32).cast(), 4);
            if st.themed {
                let (mut small, mut big) = (0usize, 0usize);
                if !st.owner.is_null() && IsWindow(st.owner) != 0 {
                    SendMessageTimeoutW(st.owner, WM_GETICON, ICON_SMALL as usize, 0, SMTO_ABORTIFHUNG, 100, &mut small);
                    SendMessageTimeoutW(st.owner, WM_GETICON, ICON_BIG as usize, 0, SMTO_ABORTIFHUNG, 100, &mut big);
                }
                if small != 0 { SendMessageW(h, WM_SETICON, ICON_SMALL as usize, small as isize); }
                if big != 0 { SendMessageW(h, WM_SETICON, ICON_BIG as usize, big as isize); }
                if small == 0 && big == 0 { crate::icons::apply(h, 1); }
            }
            if st.colors.glass || st.colors.use_style_backdrop {
                let bdc = GetDC(h);
                st.backdrop = build_backdrop(bdc, &lo, st.colors, st.dpi);
                ReleaseDC(h, bdc);
            }
            let inst: HINSTANCE = GetModuleHandleW(null());
            for (id, br) in &lo.buttons {
                let lbl = st.spec.buttons.iter().find(|b| b.id == *id).map_or("", |b| b.label.as_str());
                let bh = CreateWindowExW(
                    0, wide("BUTTON").as_ptr(), wide(lbl).as_ptr(),
                    WS_TABSTOP | WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    br.l, br.t, br.w(), br.h(), h, *id as HMENU, inst, null(),
                );
                if !bh.is_null() {
                    let prev = SetWindowLongPtrW(bh, GWLP_WNDPROC, btn_proc as *const () as isize);
                    if st.prev_btn.is_none() {
                        st.prev_btn = std::mem::transmute::<isize, WNDPROC>(prev);
                    }
                }
            }
            st.lo = Some(lo);
            SetFocus(GetDlgItem(h, st.spec.default_id));
            return 0;
        }
        let Some(st) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *mut State).as_mut() else { return 0 };
        match msg {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(h, &mut ps);
                if let Some(lo) = &st.lo {
                    paint_dialog_surface(dc, st.spec, lo, st.colors, st.dpi, false, 0, 0, st.backdrop.map(|b| b.0));
                }
                EndPaint(h, &ps);
            }
            WM_DRAWITEM if lp != 0 => {
                let d = &*(lp as *const DrawItemStruct);
                let Some(btn) = st.spec.buttons.iter().find(|b| b.id as u32 == d.ctl_id) else { return 1 };
                let mut g = null_mut::<GpGraphics>();
                GdipCreateFromHDC(d.hdc, &mut g);
                GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                let r = RectPx { l: d.rc_item.left, t: d.rc_item.top, r: d.rc_item.right, b: d.rc_item.bottom };
                let bcrop = st.backdrop.zip(st.lo.as_ref().and_then(|lo| lo.buttons.iter().find(|(id, _)| *id == btn.id))).map(|(b, (_, br))| (b.0, br.l, br.t));
                paint_button(d.hdc, g, btn, r, st.colors, st.dpi, d.item_state & ODS_FOCUS != 0, st.hover == btn.id, d.item_state & ODS_SELECTED != 0, bcrop);
                GdipDeleteGraphics(g);
            }
            WM_CLOSE => { EndDialog(h, BTN_CANCEL as isize); }
            WM_COMMAND if wp >> 16 == 0 => {
                EndDialog(h, answer(wp as i32, GetDlgCtrlID(GetFocus()), st.spec.default_id) as isize);
            }
            _ => return 0,
        }
        1
    }
}

/// Shows a themed WinRust modal dialog centered over `owner` and returns the chosen button ID (or `BTN_CANCEL`).
pub fn ask(owner: HWND, spec: &DialogSpec) -> i32 {
    ask_with_theme(owner, spec, None)
}

/// Only pass a live same-thread HWND as modal owner to avoid cross-thread `AttachThreadInput` deadlocks.
pub(super) const fn modal_owner_for(owner_valid: bool, same_thread: bool) -> bool {
    owner_valid && same_thread
}

/// Shows a themed WinRust modal dialog using an explicit appearance override (used by `rust-settings`).
pub fn ask_with_theme(owner: HWND, spec: &DialogSpec, theme: Option<DialogTheme>) -> i32 {
    unsafe {
        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, zeroed());
        inp.GdiplusVersion = 1;
        let gdip = GdiplusStartup(&mut tok, &inp, null_mut()) == 0;
        let ctx = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let owner_valid = !owner.is_null() && IsWindow(owner) != 0;
        let same_thread = owner_valid && GetWindowThreadProcessId(owner, null_mut()) == GetCurrentThreadId();
        let live_owner = if owner_valid { owner } else { null_mut() };
        let modal_owner = if modal_owner_for(owner_valid, same_thread) { owner } else { null_mut() };
        let mon = if owner_valid {
            MonitorFromWindow(live_owner, MONITOR_DEFAULTTONEAREST)
        } else {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        };
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..zeroed() };
        let mut work = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
        if GetMonitorInfoW(mon, &mut mi) != 0 { work = mi.rcWork; }
        let dpi = if owner_valid { (GetDpiForWindow(live_owner) as i32).max(96) } else { 96 };
        let colors = theme.map_or_else(current_colors, colors_from_theme);
        let mut st = State { spec, colors, dpi, work, owner: live_owner, themed: theme.is_some(), lo: None, backdrop: None, hover: 0, prev_btn: None };
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
        let ex = if modal_owner.is_null() { WS_EX_TOPMOST } else { 0 };
        let tpl = [style, ex, 0, 0, 0, 0];
        let id = DialogBoxIndirectParamW(GetModuleHandleW(null()), tpl.as_ptr().cast(), modal_owner, Some(dlg_proc), (&raw mut st) as isize) as i32;
        if let Some(b) = st.backdrop.take() { free_backdrop(b); }
        SetThreadDpiAwarenessContext(ctx);
        if gdip { GdiplusShutdown(tok); }
        if id <= 0 { BTN_CANCEL } else { id }
    }
}

/// Renders `spec` offscreen using the exact dialog painter (returns width, height, BGRA pixels).
pub fn paint_preview(spec: &DialogSpec, dpi: i32, focused_id: i32, hovered_id: i32) -> (i32, i32, Vec<u8>) {
    paint_preview_with_theme(spec, dpi, focused_id, hovered_id, None)
}

/// Renders `spec` offscreen with an optional `DialogTheme` override (returns width, height, BGRA pixels).
pub fn paint_preview_with_theme(spec: &DialogSpec, dpi: i32, focused_id: i32, hovered_id: i32, theme: Option<DialogTheme>) -> (i32, i32, Vec<u8>) {
    unsafe {
        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, zeroed());
        inp.GdiplusVersion = 1;
        let gdip = GdiplusStartup(&mut tok, &inp, null_mut()) == 0;
        let dc = CreateCompatibleDC(null_mut());
        let lo = compute_layout(spec, dpi, 1200, |s, mw, sz, wt, m| measure_txt(dc, s, mw, dpi, sz, wt, m));
        let (w, h) = (lo.width, lo.height);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() }, ..zeroed() };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let old = SelectObject(dc, bmp);
        let colors = theme.map_or_else(current_colors, colors_from_theme);
        let bdrop = (colors.glass || colors.use_style_backdrop).then(|| build_backdrop(dc, &lo, colors, dpi)).flatten();
        paint_dialog_surface(dc, spec, &lo, colors, dpi, true, focused_id, hovered_id, bdrop.map(|b| b.0));
        if let Some(b) = bdrop { free_backdrop(b); }
        let len = (w as usize) * (h as usize) * 4;
        let out = if !bits.is_null() { std::slice::from_raw_parts(bits as *const u8, len).to_vec() } else { vec![0; len] };
        SelectObject(dc, old); DeleteObject(bmp); DeleteDC(dc);
        if gdip { GdiplusShutdown(tok); }
        (w, h, out)
    }
}

#[cfg(test)]
mod tests {
    use super::modal_owner_for;

    #[test]
    fn modal_owner_requires_live_same_thread_window() {
        assert!(modal_owner_for(true, true));
        assert!(!modal_owner_for(true, false));
        assert!(!modal_owner_for(false, true));
        assert!(!modal_owner_for(false, false));
    }
}
