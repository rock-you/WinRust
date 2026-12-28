use crate::state::*;
use crate::{wide, APP};
use std::{mem::zeroed, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*, GdiPlus::*},
    UI::{Controls::SetScrollInfo, WindowsAndMessaging::{GetClientRect, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE}},
};
use winrust_common::style::{mix, rgb, Pal};

pub(crate) struct Theme {
    pub bg: u32,
    pub side: u32,
    pub card: u32,
    pub sep: u32,
    pub hover: u32,
    pub sel: u32,
    pub accent: u32,
    pub fg: u32,
    pub dim: u32,
    pub warn: u32,
    pub bad: u32,
    pub square: bool,
}

/// Dark amber for conflict text and keycap outlines on light cards (WCAG AA >= 4.5:1 on white and hover).
const WARN_LIGHT: u32 = rgb(157, 93, 0);

fn warn_for(card: u32) -> u32 {
    if prefers_dark_text(card) { WARN_LIGHT } else { winrust_common::style::WARN }
}

fn theme_for(p: &Pal, card: u32, square: bool) -> Theme {
    let up = |t: f32| mix(p.bg, p.text, t);
    Theme {
        bg: p.bg,
        side: up(0.03),
        card,
        sep: up(0.10),
        hover: mix(card, p.text, 0.05),
        sel: up(0.10),
        accent: p.accent,
        fg: p.text,
        dim: p.dim,
        warn: warn_for(card),
        bad: winrust_common::style::BAD,
        square,
    }
}

pub(crate) fn theme() -> Theme {
    theme_for(winrust_common::style::pal(), winrust_common::style::card(), winrust_common::style::style().square())
}

pub(super) unsafe fn shape(dc: HDC, r: RECT, color: u32, d: i32) {
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    if d <= 0 {
        let b = CreateSolidBrush(color);
        FillRect(dc, &r, b);
        DeleteObject(b);
        return;
    }
    let mut g = null_mut::<GpGraphics>();
    if GdipCreateFromHDC(dc, &mut g) != 0 {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut path = null_mut::<GpPath>();
    GdipCreatePath(FillModeAlternate, &mut path);
    let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let dd = (d as f32).min(w).min(h).max(1.0);
    GdipAddPathArc(path, x, y, dd, dd, 180.0, 90.0);
    GdipAddPathArc(path, x + w - dd, y, dd, dd, 270.0, 90.0);
    GdipAddPathArc(path, x + w - dd, y + h - dd, dd, dd, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - dd, dd, dd, 90.0, 90.0);
    GdipClosePathFigure(path);
    let argb = 0xFF00_0000 | (color & 0xFF) << 16 | (color & 0xFF00) | (color >> 16 & 0xFF);
    let mut br = null_mut::<GpSolidFill>();
    GdipCreateSolidFill(argb, &mut br);
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

pub(super) unsafe fn text(dc: HDC, font: isize, s: &str, r: RECT, color: u32, flags: u32) {
    let old = SelectObject(dc, font as _);
    SetTextColor(dc, color);
    SetBkMode(dc, TRANSPARENT as i32);
    let mut rr = r;
    DrawTextW(dc, wide(s).as_ptr(), -1, &mut rr, flags | DT_NOPREFIX);
    SelectObject(dc, old);
}

pub(super) unsafe fn text_w(dc: HDC, font: isize, s: &str) -> i32 {
    let old = SelectObject(dc, font as _);
    let mut r: RECT = zeroed();
    DrawTextW(dc, wide(s).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(dc, old);
    r.right - r.left
}

pub(crate) unsafe fn frame(hwnd: HWND) {
    let t = theme();
    let set = |attr: u32, v: u32| {
        DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as *const _, 4);
    };
    set(20, !winrust_common::style::style().light() as u32);
    let bars = if winrust_common::style::style().light() { "Explorer" } else { "DarkMode_Explorer" }; // the scroll bar is Windows' own
    windows_sys::Win32::UI::Controls::SetWindowTheme(hwnd, wide(bars).as_ptr(), std::ptr::null());
    set(35, t.side);
    set(36, t.fg);
    set(34, t.sep);
    set(33, if t.square { 1 } else { 2 });
}

pub(crate) fn refresh_fonts() {
    let (face, icons) = (winrust_common::style::ui_face(), winrust_common::style::icon_face());
    APP.with_borrow_mut(|a| {
        if a.fonts[0] != 0 && a.fonts_dpi == a.dpi && a.face == face {
            return;
        }
        let mk = |h: f32, w: i32, face: &str| unsafe {
            CreateFontW(-((h * a.dpi as f32 / 96.0).round() as i32), 0, 0, 0, w, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr()) as isize
        };
        let new = [mk(14.0, 400, face), mk(22.0, 600, face), mk(15.0, 400, icons), mk(11.5, 400, face), mk(12.0, 600, face), mk(12.5, 600, face)];
        for f in a.fonts.into_iter().filter(|&f| f != 0) {
            unsafe { DeleteObject(f as _) };
        }
        (a.fonts, a.fonts_dpi, a.face) = (new, a.dpi, face);
    });
}

pub(crate) fn destroy_fonts() {
    APP.with_borrow_mut(|a| {
        for f in a.fonts.iter_mut() {
            if *f != 0 {
                unsafe { DeleteObject(*f as _) };
                *f = 0;
            }
        }
        a.fonts_dpi = 0;
    });
}


mod sections;

pub(crate) unsafe fn paint(hwnd: HWND) {
    refresh_fonts();
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let (items, info) = APP.with_borrow_mut(|a| {
        let items = visible_items(a);
        let (page, limit) = scroll_bounds(&items, (rc.bottom as f64 * 96.0 / a.dpi as f64).round() as i32);
        a.scroll = a.scroll.clamp(0, limit);
        (items, SCROLLINFO { cbSize: size_of::<SCROLLINFO>() as u32, fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMax: limit + page - 1, nPage: page as u32, nPos: a.scroll, ..Default::default() })
    });
    // Changing scrollbar visibility changes the client width and can re-enter the window proc.
    SetScrollInfo(hwnd, SB_VERT, &info, 1);
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    GetClientRect(hwnd, &mut rc);
    let (cw, ch) = (rc.right, rc.bottom);
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, cw, ch);
    let ob = SelectObject(mem, bmp);
    let t = theme();
    let on_accent = contrast_on(t.accent);
    let bgb = CreateSolidBrush(t.bg);
    FillRect(mem, &rc, bgb);
    DeleteObject(bgb);

    APP.with_borrow(|a| {
        let cw_log = (cw as f64 * 96.0 / a.dpi as f64).round() as i32;
        let ch_log = (ch as f64 * 96.0 / a.dpi as f64).round() as i32;

        sections::draw_sidebar(mem, a, &t, on_accent, ch, ch_log);
        sections::draw_header(mem, a, &t, &items, cw_log);
        sections::draw_list(mem, a, &t, on_accent, &items, cw, ch, cw_log);
        sections::draw_footer(mem, a, &t, cw, ch);
    });

    BitBlt(hdc, 0, 0, cw, ch, mem, 0, 0, SRCCOPY);
    SelectObject(mem, ob);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::style::{ALL, MAC_LIGHT, PALS, Style, WARN};

    fn contrast_ratio(a: u32, b: u32) -> f64 {
        let lum = |c: u32| {
            let ch = |shift: u32| {
                let s = ((c >> shift) & 0xFF) as f64 / 255.0;
                if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(0) + 0.7152 * ch(8) + 0.0722 * ch(16)
        };
        let (l1, l2) = (lum(a), lum(b));
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    #[test]
    fn warning_color_is_readable_on_light_cards_and_unchanged_in_dark_styles() {
        // Avoid Style::Mac.light(), which reads glass.txt from disk; test Mac dark and MAC_LIGHT explicitly.
        for (&s, p) in ALL.iter().zip(&PALS) {
            let light = s != Style::Mac && s.light();
            let card = if light { rgb(255, 255, 255) } else { mix(p.bg, p.text, 0.06) };
            let t = theme_for(p, card, false);
            if light {
                assert_eq!(t.warn, WARN_LIGHT, "{}", s.name());
                assert_ne!(t.warn, WARN, "{}", s.name());
            } else {
                assert_eq!(t.warn, WARN, "{}", s.name());
            }
            assert!(contrast_ratio(t.warn, t.card) >= 4.5, "{} card contrast", s.name());
            assert!(contrast_ratio(t.warn, t.hover) >= 4.5, "{} hover contrast", s.name());
        }

        let mac_light = theme_for(&MAC_LIGHT, rgb(255, 255, 255), false);
        assert_eq!(mac_light.warn, WARN_LIGHT);
        assert!(contrast_ratio(mac_light.warn, mac_light.card) >= 4.5);
        assert!(contrast_ratio(mac_light.warn, mac_light.hover) >= 4.5);

        // Custom light cards on a dark style also switch to the dark warning color.
        let custom_card = mix(rgb(255, 255, 255), rgb(24, 24, 24), 0.06);
        assert_eq!(warn_for(custom_card), WARN_LIGHT);
        assert!(contrast_ratio(warn_for(custom_card), custom_card) >= 4.5);
    }
}
