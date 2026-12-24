//! The GDI helpers the cards are painted with: the card's surface, one line of text, measured text, chevrons,
//! circles and bars.
use super::*;
use windows_sys::Win32::Graphics::Gdi::{CreatePen, CreateSolidBrush, DRAW_TEXT_FORMAT, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DeleteObject, DrawTextW, Ellipse, FillRect, GetStockObject, GetTextExtentPoint32W, HDC, LineTo, MoveToEx, NULL_BRUSH, PS_SOLID, Polyline, RoundRect, SelectObject, SetBkMode, SetTextColor, TRANSPARENT};

/// The card's surface: the style's background (the window's rounded region cuts the corners) and a rounded border.
/// Everything a card paints is opaque: the translucency over the wallpaper is the window's layered alpha.
pub(super) unsafe fn surface(dc: HDC, w: i32, h: i32) {
    let pal = winrust_common::style::pal();
    let bg = CreateSolidBrush(pal.bg);
    FillRect(dc, &RECT { left: 0, top: 0, right: w, bottom: h }, bg);
    DeleteObject(bg as _);
    let pen = CreatePen(PS_SOLID, 1, pal.line);
    let old_pen = SelectObject(dc, pen as _);
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    RoundRect(dc, 0, 0, w, h, ui::sc(20), ui::sc(20));
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(pen as _);
    SetBkMode(dc, TRANSPARENT as i32);
}

/// One line of text in `r`, in the colour and the alignment given (the font is the one selected into `dc`).
pub(super) unsafe fn line(dc: HDC, s: &str, mut r: RECT, color: u32, flags: DRAW_TEXT_FORMAT) {
    SetTextColor(dc, color);
    let units: Vec<u16> = s.encode_utf16().chain([0]).collect();
    DrawTextW(dc, units.as_ptr(), -1, &mut r, flags | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
}

/// A text's width in the font selected into `dc`.
pub(super) unsafe fn text_width(dc: HDC, s: &str) -> i32 {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut size: SIZE = std::mem::zeroed();
    GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32, &mut size);
    size.cx
}

/// A ‹ or a › of `color` around (`cx`, `cy`): `dir` = -1 left, 1 right.
pub(super) unsafe fn chevron(dc: HDC, cx: i32, cy: i32, dir: i32, color: u32) {
    let (a, b) = (ui::sc(3), ui::sc(4));
    let pen = CreatePen(PS_SOLID, ui::sc(1).max(1), color);
    let old = SelectObject(dc, pen as _);
    MoveToEx(dc, cx - dir * a, cy - b, ptr::null_mut());
    LineTo(dc, cx + dir * a, cy);
    LineTo(dc, cx - dir * a, cy + b);
    SelectObject(dc, old);
    DeleteObject(pen as _);
}

/// A line through `points` (a history of the card), one pixel wide.
pub(super) unsafe fn polyline(dc: HDC, points: &[POINT], color: u32) {
    if points.len() < 2 { return; }
    let pen = CreatePen(PS_SOLID, ui::sc(1).max(1), color);
    let old = SelectObject(dc, pen as _);
    Polyline(dc, points.as_ptr(), points.len() as i32);
    SelectObject(dc, old);
    DeleteObject(pen as _);
}

/// A circle around (`cx`, `cy`): filled with `fill`, or a ring in `ring` when `fill` is None.
pub(super) unsafe fn circle(dc: HDC, cx: i32, cy: i32, r: i32, fill: Option<u32>, ring: u32) {
    let pen = CreatePen(PS_SOLID, ui::sc(1).max(1), ring);
    let brush = fill.map(|c| CreateSolidBrush(c)).unwrap_or(GetStockObject(NULL_BRUSH));
    let old_pen = SelectObject(dc, pen as _);
    let old_brush = SelectObject(dc, brush as _);
    Ellipse(dc, cx - r, cy - r, cx + r, cy + r);
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    if fill.is_some() { DeleteObject(brush as _); }
    DeleteObject(pen as _);
}

/// A horizontal bar: a track with the `pct` part of it filled from the left.
pub(super) unsafe fn bar(dc: HDC, r: Rect, pct: u8, color: u32) {
    let (round, width) = (ui::sc(4), r.r - r.l);
    ui::fill(dc, r.win(), winrust_common::style::pal().hover, round);
    let filled = Rect { r: r.l + width * pct.min(100) as i32 / 100, ..r };
    if filled.r > filled.l { ui::fill(dc, filled.win(), color, round.min((filled.r - filled.l) / 2)); }
}
