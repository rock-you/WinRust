//! GDI+ anti-aliased painting and text measurement helpers for `crate::dialog`.
use super::{DialogButton, DialogLayout, DialogSpec, DialogTheme, RectPx, Tone, scale_px};
use super::glass::contrast_ink;
use crate::style::{BAD, Pal, argb_u8, card, icon_face, mix, on_accent, pal, rgb, style, ui_face};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{COLORREF, RECT},
    Graphics::{Gdi::*, GdiPlus::*},
};

const WHITE: u32 = rgb(255, 255, 255);

#[derive(Clone, Copy)]
pub(super) struct Colors {
    pub bg: u32,
    pub card: u32,
    pub footer: u32,
    pub line: u32,
    pub text: u32,
    pub dim: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub light: bool,
    pub square: bool,
    pub glass: bool,
    pub glows: Option<[u32; 3]>,
    pub accent_primary_buttons: bool,
    pub use_style_backdrop: bool,
}

pub(super) fn current_colors() -> Colors {
    let p: &Pal = pal();
    let light = style().light();
    Colors {
        bg: p.bg, card: card(), footer: mix(p.bg, p.text, if light { 0.04 } else { 0.03 }),
        line: p.line, text: p.text, dim: p.dim, accent: p.accent, on_accent: on_accent(),
        light, square: style().square(), glass: false, glows: None,
        accent_primary_buttons: false, use_style_backdrop: false,
    }
}

pub(super) fn colors_from_theme(t: DialogTheme) -> Colors {
    Colors {
        bg: t.bg, card: t.card, footer: mix(t.bg, t.fg, if t.light { 0.04 } else { 0.03 }),
        line: t.sep, text: t.fg, dim: t.dim, accent: t.accent, on_accent: contrast_ink(t.accent),
        light: t.light, square: t.square, glass: t.glass, glows: t.glows,
        accent_primary_buttons: t.accent_primary_buttons, use_style_backdrop: t.use_style_backdrop,
    }
}

pub(super) fn tone_colors(c: Colors, tone: Tone) -> (u32, u32) {
    if c.accent_primary_buttons && matches!(tone, Tone::Accent | Tone::Warn) {
        return (c.accent, c.on_accent);
    }
    match tone {
        Tone::Accent => (c.accent, c.on_accent),
        Tone::Warn => if c.light { (rgb(176, 102, 0), WHITE) } else { (rgb(235, 168, 42), rgb(22, 18, 12)) },
        Tone::Danger => (rgb(196, 48, 58), WHITE),
    }
}

pub(super) fn icon_tint(c: Colors, tone: Tone) -> u32 {
    match tone {
        Tone::Accent => if c.light { c.accent } else { mix(c.accent, c.text, 0.16) },
        Tone::Warn => if c.light { rgb(176, 102, 0) } else { rgb(255, 198, 66) },
        Tone::Danger => BAD,
    }
}

pub(super) fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
pub(super) fn to_rect(r: RectPx) -> RECT { RECT { left: r.l, top: r.t, right: r.r, bottom: r.b } }

unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, rad: f32) -> *mut GpPath {
    unsafe {
        let mut path = null_mut::<GpPath>();
        GdipCreatePath(FillModeAlternate, &mut path);
        let d = (rad * 2.0).min(w).min(h).max(0.1);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        path
    }
}

pub(super) unsafe fn round_fill(g: *mut GpGraphics, r: RECT, rad: f32, color: u32, alpha: u8) {
    let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 { return; }
    unsafe {
        let mut br = null_mut::<GpSolidFill>();
        GdipCreateSolidFill(argb_u8(color, alpha), &mut br);
        if rad <= 0.5 {
            GdipFillRectangle(g, br as *mut GpBrush, x, y, w, h);
        } else {
            let path = round_path(x, y, w, h, rad);
            GdipFillPath(g, br as *mut GpBrush, path);
            GdipDeletePath(path);
        }
        GdipDeleteBrush(br as *mut GpBrush);
    }
}

unsafe fn round_grad_v(g: *mut GpGraphics, r: RECT, rad: f32, top: u32, a_top: u8, bot: u32, a_bot: u8) {
    let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 { return; }
    unsafe {
        let mut br = null_mut::<GpLineGradient>();
        let (p0, p1) = (PointF { X: x, Y: y }, PointF { X: x, Y: y + h });
        if GdipCreateLineBrush(&p0, &p1, argb_u8(top, a_top), argb_u8(bot, a_bot), WrapModeTileFlipXY, &mut br) != 0 || br.is_null() {
            return;
        }
        if rad <= 0.5 {
            GdipFillRectangle(g, br as *mut GpBrush, x, y, w, h);
        } else {
            let path = round_path(x, y, w, h, rad);
            GdipFillPath(g, br as *mut GpBrush, path);
            GdipDeletePath(path);
        }
        GdipDeleteBrush(br as *mut GpBrush);
    }
}

unsafe fn round_stroke(g: *mut GpGraphics, r: RECT, rad: f32, color: u32, alpha: u8, width: f32) {
    let (w, h) = ((r.right - r.left) as f32 - width, (r.bottom - r.top) as f32 - width);
    if w <= 0.0 || h <= 0.0 { return; }
    unsafe {
        let mut pen = null_mut::<GpPen>();
        if GdipCreatePen1(argb_u8(color, alpha), width, UnitPixel, &mut pen) != 0 || pen.is_null() { return; }
        let half = width * 0.5;
        let path = round_path(r.left as f32 + half, r.top as f32 + half, w, h, (rad - half).max(0.0));
        GdipDrawPath(g, pen, path);
        GdipDeletePath(path);
        GdipDeletePen(pen);
    }
}

pub(super) unsafe fn round_box(g: *mut GpGraphics, r: RECT, rad: f32, fill: u32, border: u32) {
    unsafe {
        round_fill(g, r, rad, border, 255);
        let inn = RECT { left: r.left + 1, top: r.top + 1, right: r.right - 1, bottom: r.bottom - 1 };
        round_fill(g, inn, (rad - 1.0).max(0.0), fill, 255);
    }
}

unsafe fn draw_txt(dc: HDC, text: &str, r: RectPx, dpi: i32, size: i32, weight: i32, face: &str, color: u32, flags: u32) {
    unsafe {
        let f = CreateFontW(-scale_px(size, dpi), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr());
        let old = SelectObject(dc, f);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color as COLORREF);
        let mut rc = to_rect(r);
        DrawTextW(dc, wide(text).as_ptr(), -1, &mut rc, flags | DT_NOPREFIX);
        SelectObject(dc, old);
        DeleteObject(f);
    }
}

pub(super) unsafe fn measure_txt(dc: HDC, text: &str, max_w: i32, dpi: i32, size: i32, weight: i32, multi: bool) -> (i32, i32) {
    unsafe {
        let f = CreateFontW(-scale_px(size, dpi), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr());
        let old = SelectObject(dc, f);
        let mut rc = RECT { left: 0, top: 0, right: max_w.max(1), bottom: 0 };
        let flags = DT_CALCRECT | DT_NOPREFIX | if multi { DT_WORDBREAK } else { DT_SINGLELINE };
        let h = DrawTextW(dc, wide(text).as_ptr(), -1, &mut rc, flags);
        SelectObject(dc, old);
        DeleteObject(f);
        (rc.right - rc.left, h)
    }
}

pub(super) unsafe fn paint_button(
    dc: HDC, g: *mut GpGraphics, btn: &DialogButton, r: RectPx, c: Colors, dpi: i32,
    focused: bool, hovered: bool, pressed: bool, backdrop: Option<(HDC, i32, i32)>,
) {
    let p = |n: i32| scale_px(n, dpi);
    let rad = if c.square { 0.0 } else { p(8) as f32 };
    let (base, ink) = btn.tone.map_or((c.card, c.text), |t| tone_colors(c, t));
    unsafe {
        match backdrop {
            Some((bdc, bx, by)) => { BitBlt(dc, r.l, r.t, r.w(), r.h(), bdc, bx, by, SRCCOPY); }
            None => {
                let ft_br = CreateSolidBrush(c.footer);
                FillRect(dc, &to_rect(r), ft_br);
                DeleteObject(ft_br);
            }
        }
        if c.glass && btn.tone.is_none() {
            let a = if c.light { 12u16 } else { 22u16 } + if pressed { 30 } else if hovered { 18 } else { 0 };
            let ba = if focused { 255u8 } else if hovered { 66 } else { 32 };
            let bcol = if focused { c.accent } else { c.text };
            round_fill(g, to_rect(r), rad, c.text, a.min(255) as u8);
            round_stroke(g, to_rect(r), rad, bcol, ba, if focused { p(2) as f32 } else { 1.0 });
        } else {
            let fill = if pressed { mix(base, ink, 0.16) } else if hovered { mix(base, ink, 0.08) } else { base };
            let border = if focused { if btn.tone.is_some() { c.text } else { c.accent } } else if btn.tone.is_some() { fill } else { c.line };
            if focused {
                round_fill(g, to_rect(r), rad, border, 255);
                let inn = RECT { left: r.l + p(2), top: r.t + p(2), right: r.r - p(2), bottom: r.b - p(2) };
                round_fill(g, inn, (rad - p(2) as f32).max(0.0), fill, 255);
            } else {
                round_box(g, to_rect(r), rad, fill, border);
            }
        }
        if btn.subtitle.is_empty() {
            draw_txt(dc, &btn.label, r, dpi, 13, 600, ui_face(), ink, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        } else {
            let inn = RectPx { l: r.l + p(14), t: r.t + p(9), r: r.r - p(14), b: r.b - p(9) };
            let (_, lh) = measure_txt(dc, &btn.label, inn.w(), dpi, 13, 600, true);
            draw_txt(dc, &btn.label, RectPx { b: inn.t + lh, ..inn }, dpi, 13, 600, ui_face(), ink, DT_LEFT | DT_WORDBREAK);
            let sub_col = if btn.tone.is_some() { mix(ink, base, 0.22) } else { c.dim };
            draw_txt(dc, &btn.subtitle, RectPx { t: inn.t + lh + p(2), ..inn }, dpi, 12, 400, ui_face(), sub_col, DT_LEFT | DT_WORDBREAK);
        }
    }
}

pub(super) unsafe fn paint_dialog_surface(
    dc: HDC, spec: &DialogSpec, lo: &DialogLayout, c: Colors, dpi: i32,
    draw_btns: bool, focused: i32, hovered: i32, backdrop: Option<HDC>,
) {
    let p = |n: i32| scale_px(n, dpi);
    unsafe {
        if let Some(bdc) = backdrop {
            BitBlt(dc, 0, 0, lo.width, lo.height, bdc, 0, 0, SRCCOPY);
        } else {
            let bg_br = CreateSolidBrush(c.bg);
            FillRect(dc, &RECT { left: 0, top: 0, right: lo.width, bottom: lo.footer_top }, bg_br);
            DeleteObject(bg_br);
            let ft_br = CreateSolidBrush(c.footer);
            FillRect(dc, &RECT { left: 0, top: lo.footer_top, right: lo.width, bottom: lo.height }, ft_br);
            DeleteObject(ft_br);
            let ln_br = CreateSolidBrush(c.line);
            FillRect(dc, &RECT { left: 0, top: lo.footer_top, right: lo.width, bottom: lo.footer_top + 1 }, ln_br);
            DeleteObject(ln_br);
        }
        let mut g = null_mut::<GpGraphics>();
        GdipCreateFromHDC(dc, &mut g);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let tint = icon_tint(c, spec.icon_tone);
        let br = if c.square { 0.0 } else { p(12) as f32 };
        if c.glass {
            round_fill(g, to_rect(lo.badge), br, tint, if c.light { 36 } else { 44 });
            round_stroke(g, to_rect(lo.badge), br, tint, 92, 1.0);
        } else {
            round_box(g, to_rect(lo.badge), br, mix(c.bg, tint, 0.14), mix(c.bg, tint, 0.30));
        }
        draw_txt(dc, spec.icon, lo.badge, dpi, 20, 400, icon_face(), tint, DT_CENTER | DT_SINGLELINE | DT_VCENTER);
        draw_txt(dc, &spec.brand, lo.brand, dpi, 12, 600, ui_face(), c.dim, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
        draw_txt(dc, &spec.heading, lo.heading, dpi, 18, 600, ui_face(), c.text, DT_LEFT | DT_WORDBREAK);
        draw_txt(dc, &spec.body, lo.body, dpi, 13, 400, ui_face(), c.text, DT_LEFT | DT_WORDBREAK);
        if let Some(card_r) = lo.card {
            let rad = if c.square { 0.0 } else { p(12) as f32 };
            if c.glass {
                if c.light {
                    round_grad_v(g, to_rect(card_r), rad, WHITE, 199, WHITE, 158);
                    round_stroke(g, to_rect(card_r), rad, 0, 23, 1.0);
                } else {
                    round_grad_v(g, to_rect(card_r), rad, WHITE, 32, WHITE, 18);
                    round_stroke(g, to_rect(card_r), rad, WHITE, 44, 1.0);
                }
            } else {
                round_box(g, to_rect(card_r), if c.square { 0.0 } else { p(10) as f32 }, c.card, c.line);
            }
            let dot_col = if spec.icon_tone == Tone::Accent { c.dim } else { tint };
            for (line, lr) in spec.bullets.iter().zip(&lo.bullets) {
                draw_txt(dc, "\u{2022}", RectPx { l: lr.l - p(14), r: lr.l, b: lr.t + p(18), ..*lr }, dpi, 13, 600, ui_face(), dot_col, DT_LEFT | DT_SINGLELINE);
                draw_txt(dc, line, *lr, dpi, 12, 400, ui_face(), c.text, DT_LEFT | DT_WORDBREAK);
            }
        }
        if draw_btns {
            for (id, r) in &lo.buttons {
                if let Some(b) = spec.buttons.iter().find(|x| x.id == *id) {
                    paint_button(dc, g, b, *r, c, dpi, focused == *id, hovered == *id, false, backdrop.map(|bdc| (bdc, r.l, r.t)));
                }
            }
        }
        GdipDeleteGraphics(g);
    }
}
