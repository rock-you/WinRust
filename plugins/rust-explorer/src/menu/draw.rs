//! Owner-draw menu measuring, painting, and native popup window framing.
#![allow(unsafe_op_in_unsafe_fn)]
use super::{bitmap_info, chrome, ours, parts, sc};
use crate::ui::{fill, pal, text, ui_face};
use std::{cell::Cell, ptr};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::{Controls::*, WindowsAndMessaging::*}};

fn font(px: i32, weight: i32, face: &str) -> isize { crate::ui::font_px(sc(px), weight, face) }

unsafe fn bitmap_icon(dc: HDC, bitmap: HBITMAP, r: RECT) {
    let Some(b) = bitmap_info(bitmap) else { return };
    let src = CreateCompatibleDC(dc);
    let old = SelectObject(src, bitmap);
    let (w, h) = (b.bmWidth.min(sc(18)), b.bmHeight.min(sc(18)));
    let (x, y) = ((r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2);
    if b.bmBitsPixel == 32 {
        AlphaBlend(dc, x, y, w, h, src, 0, 0, b.bmWidth, b.bmHeight, BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8,
        });
    } else {
        StretchBlt(dc, x, y, w, h, src, 0, 0, b.bmWidth, b.bmHeight, SRCCOPY);
    }
    SelectObject(src, old);
    DeleteDC(src);
}

unsafe fn label_width(dc: HDC, chars: &[u16]) -> i32 {
    let mut bounds = RECT::default();
    DrawTextW(dc, chars.as_ptr(), chars.len() as i32, &mut bounds, DT_CALCRECT | DT_SINGLELINE);
    bounds.right
}

const MENU_CLASS: [u16; 6] = [0x23, 0x33, 0x32, 0x37, 0x36, 0x38]; // "#32768", the popup menu window class

#[derive(Clone, Copy)]
struct Shaped {
    hwnd: usize,
    w: i32,
    h: i32,
}

thread_local! {
    static SHAPED: Cell<[Shaped; 8]> = const { Cell::new([Shaped { hwnd: 0, w: 0, h: 0 }; 8]) };
}

struct Found {
    hwnds: [HWND; 8],
    n: usize,
}

unsafe extern "system" fn visit(hwnd: HWND, lp: LPARAM) -> i32 {
    let f = &mut *(lp as *mut Found);
    if f.n == f.hwnds.len() { return 1 }
    let mut class = [0u16; 8];
    let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
    if len == 6 && class[..6] == MENU_CLASS {
        f.hwnds[f.n] = hwnd;
        f.n += 1;
    }
    1
}

/// Trims the light native popup frame and rounds the corners through `menu::chrome` (custom dark-menu chrome).
/// `DRAWITEMSTRUCT::hwndItem` holds the menu's `HMENU`, not a window, which is why the popups are looked up by class:
/// every menu, submenus included, is a `#32768` window of this thread.
unsafe fn shape() {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    let mut f = Found { hwnds: [ptr::null_mut(); 8], n: 0 };
    EnumThreadWindows(GetCurrentThreadId(), Some(visit), &mut f as *mut Found as LPARAM);
    for hwnd in f.hwnds[..f.n].iter().copied() {
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w < 8 || h < 8 { continue }
        if SHAPED.with(|c| c.get()).iter().any(|s| s.hwnd == hwnd as usize && s.w == w && s.h == h) { continue }
        chrome::trim(hwnd, w, h); // custom: clip the light theme frame and keep rounded corners
        SHAPED.with(|c| {
            let mut a = c.get();
            a.rotate_left(1);
            a[7] = Shaped { hwnd: hwnd as usize, w, h };
            c.set(a);
        });
    }
}

/// WM_MEASUREITEM / WM_DRAWITEM for our items; false: an extension or the default window proc owns it.
pub unsafe fn message(h: HWND, msg: u32, lp: LPARAM) -> bool {
    if msg == WM_MEASUREITEM {
        let mi = &mut *(lp as *mut MEASUREITEMSTRUCT);
        let Some(e) = ours(mi.CtlType, mi.itemData) else { return false };
        if chrome::is_pad(e) {
            (mi.itemWidth, mi.itemHeight) = (0, chrome::pad_height());
            return true;
        }
        if e.sep {
            (mi.itemWidth, mi.itemHeight) = (0, sc(9) as u32);
            return true;
        }
        if let Some(width) = e.width {
            (mi.itemWidth, mi.itemHeight) = (sc(width) as u32, sc(34) as u32);
            return true;
        }
        let dc = GetDC(h);
        let f = font(14, if e.default { 600 } else { 400 }, ui_face()) as HFONT;
        let old = SelectObject(dc, f);
        let (label, shortcut) = parts(e);
        let hint = if shortcut.is_empty() { 0 } else { sc(24) + label_width(dc, shortcut) };
        let width = if e.shell {
            label_width(dc, label) + hint
        } else {
            let mut extent = SIZE::default();
            GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32, &mut extent);
            extent.cx + hint
        };
        SelectObject(dc, old);
        DeleteObject(f);
        ReleaseDC(h, dc);
        (mi.itemWidth, mi.itemHeight) = ((width + sc(76)) as u32, sc(34) as u32);
        return true;
    }
    let di = &*(lp as *const DRAWITEMSTRUCT);
    shape(); // every popup loses its frame, extension items included
    let Some(e) = ours(di.CtlType, di.itemData) else { return false };
    let (dc, r) = (di.hDC, di.rcItem);
    fill(dc, r, pal().bg, 0);
    if chrome::is_pad(e) { return true; }
    if e.sep {
        let y = (r.top + r.bottom) / 2;
        fill(dc, RECT { left: r.left + sc(12), top: y, right: r.right - sc(12), bottom: y + 1 }, pal().line, 0);
        return true;
    }
    if di.itemState & ODS_SELECTED != 0 && !e.off {
        fill(dc, RECT { left: r.left + sc(4), top: r.top + sc(1), right: r.right - sc(4), bottom: r.bottom - sc(1) }, pal().hover, sc(8));
    }
    let disabled = di.itemState & (ODS_GRAYED | ODS_DISABLED) != 0;
    let (label, shortcut) = parts(e);
    SetBkMode(dc, TRANSPARENT as i32);
    let (f_txt, f_glyph) = (font(14, if e.default { 600 } else { 400 }, ui_face()) as HFONT, font(15, 400, winrust_common::style::icon_face()) as HFONT);
    let old = SelectObject(dc, f_glyph);
    let ink = if e.off { winrust_common::style::mix(pal().bg, pal().dim, 0.55) } else { pal().text };
    let icon = RECT { left: r.left + sc(12), right: r.left + sc(36), ..r };
    let bitmap = e.icon.as_ref().map_or(e.bitmap, super::assets::Icon::bitmap);
    if !bitmap.is_null() { bitmap_icon(dc, bitmap, icon); }
    else { text(dc, e.glyph, icon, if e.off { ink } else { pal().dim }, DT_CENTER); }
    let right = RECT { left: r.right - sc(32), right: r.right - sc(8), ..r };
    let checked = e.checked || di.itemState & ODS_CHECKED != 0;
    let checkmark = e.checkmarks[checked as usize];
    if !checkmark.is_null() {
        let r = if !bitmap.is_null() && !e.sub && shortcut.is_empty() { right } else { icon };
        bitmap_icon(dc, checkmark, r);
    } else if checked {
        text(dc, "\u{E73E}", if e.sub || !shortcut.is_empty() { icon } else { right }, pal().accent, DT_CENTER);
    }
    if e.sub { text(dc, "\u{E76C}", right, pal().dim, DT_CENTER); }

    SelectObject(dc, f_txt);
    let mut bounds = RECT { left: r.left + sc(44), right: r.right - sc(30), ..r };
    if !shortcut.is_empty() {
        let mut sr = bounds;
        SetTextColor(dc, pal().dim);
        DrawTextW(dc, shortcut.as_ptr(), shortcut.len() as i32, &mut sr, DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        bounds.right -= label_width(dc, shortcut) + sc(12);
    }
    SetTextColor(dc, if e.off { ink } else if disabled { pal().dim } else { pal().text });
    let prefix = if !e.shell { DT_NOPREFIX } else if di.itemState & ODS_NOACCEL != 0 { DT_HIDEPREFIX } else { 0 };
    DrawTextW(dc, label.as_ptr(), label.len() as i32, &mut bounds, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | prefix);
    SelectObject(dc, old);
    DeleteObject(f_txt);
    DeleteObject(f_glyph);
    if e.sub {
        ExcludeClipRect(dc, r.left, r.top, r.right, r.bottom); // keeps the system from painting its own arrow over ours
    }
    true
}
