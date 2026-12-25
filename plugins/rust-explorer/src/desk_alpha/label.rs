use super::*;
use std::result::Result::Ok;
use super::font::{desktop_logfont, open_gp_font, wrap_label};
use super::input::{desk_list_sub};
use super::render::{render_core};
use std::{mem::size_of, ptr};
use crate::{w};
use crate::wm::WM_DESK_RENDER;

/// Draws the wrapped, centred label with GDI (hinted glyphs, grayscale AA) into a white-on-black DIB
/// and returns its coverage as an alpha mask. The label is `max_w` wide, uses the font's own line
/// height, and is limited to `lines` lines with `…` on the last line when the text does not fit.
unsafe fn gdi_text_mask(lf: &LOGFONTW, text: &str, max_w: i32, lines: u8, pad: i32) -> Option<(Vec<u8>, i32, i32, i32)> {
    let hdc = CreateCompatibleDC(ptr::null_mut());
    if hdc.is_null() { return None; }
    let hfont = CreateFontIndirectW(lf);
    if hfont.is_null() { DeleteDC(hdc); return None; }
    let old_font = SelectObject(hdc, hfont as HGDIOBJ);
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, 0x00FF_FFFF); // COLORREF 0x00BBGGRR: white
    let mut tm: TEXTMETRICW = std::mem::zeroed();
    GetTextMetricsW(hdc, &mut tm);
    let line_h = (tm.tmHeight + tm.tmExternalLeading).max(1);
    let measure = move |s: &str| -> i32 {
        let u: Vec<u16> = s.encode_utf16().collect();
        let mut sz: SIZE = std::mem::zeroed();
        GetTextExtentPoint32W(hdc, u.as_ptr(), u.len() as i32, &mut sz);
        sz.cx
    };
    let wrapped = wrap_label(text, max_w, lines as usize, &measure);
    let measured_h = line_h * wrapped.len() as i32;
    let (bw, bh) = (max_w + pad * 2, measured_h + pad * 2 + 2);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: bw, biHeight: -bh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
    let mut bits: *mut std::ffi::c_void = ptr::null_mut();
    let bmp = CreateDIBSection(hdc, &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        SelectObject(hdc, old_font); DeleteObject(hfont as HGDIOBJ); DeleteDC(hdc);
        return None;
    }
    let old_bmp = SelectObject(hdc, bmp as HGDIOBJ);
    std::ptr::write_bytes(bits as *mut u8, 0, (bw * bh) as usize * 4);
    for (i, line) in wrapped.iter().enumerate() {
        let u: Vec<u16> = line.encode_utf16().collect();
        if u.is_empty() { continue; }
        let top = pad + i as i32 * line_h;
        let mut dr = RECT { left: pad, top, right: pad + max_w, bottom: top + line_h };
        DrawTextW(hdc, u.as_ptr(), u.len() as i32, &mut dr, DT_CENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
    // White on black. ClearType writes each sub-pixel's coverage into the R, G and B channels of
    // edge pixels; averaging them recovers the pixel's perceived coverage. Taking the largest
    // channel instead inflates the ink by about a third and makes the glyphs look bold.
    let alpha: Vec<u8> = std::slice::from_raw_parts(bits as *const u32, (bw * bh) as usize)
        .iter()
        .map(|&p| (((p & 0xFF) + ((p >> 8) & 0xFF) + ((p >> 16) & 0xFF) + 1) / 3) as u8)
        .collect();
    SelectObject(hdc, old_bmp);
    DeleteObject(bmp as HGDIOBJ);
    SelectObject(hdc, old_font);
    DeleteObject(hfont as HGDIOBJ);
    DeleteDC(hdc);
    Some((alpha, bw, bh, measured_h))
}

unsafe fn build_cached_label(key: &LabelKey) -> Option<CachedLabel> {
    let max_w = key.max_w.max(24);
    let pad = 4i32; // the 5x5 blur reaches 2 px, the shadow sits 1 px down and right
    let (alpha_mask, bw, bh, measured_h) = gdi_text_mask(&desktop_logfont(), &key.text, max_w, key.lines, pad)?;
    let mut final_px = composite_white_over_shadow(&alpha_mask, bw as usize, bh as usize, 1, 1).into_boxed_slice();
    let mut gp: *mut GpBitmap = ptr::null_mut();
    if GdipCreateBitmapFromScan0(bw, bh, bw * 4, PX_PARGB, final_px.as_mut_ptr() as *mut u8, &mut gp) != 0 || gp.is_null() { return None; }
    Some(CachedLabel { gp, w: bw, h: bh, text_h: measured_h, pad, _buf: final_px })
}

pub(super) unsafe fn ensure_label(text: &str, max_w: i32, font_px: f32, lines: u8) -> Option<(*mut GpBitmap, i32, i32, i32, i32)> {
    let key = LabelKey { text: text.to_string(), max_w: max_w.max(24), px10: (font_px * 10.0).round() as i32, lines };
    if let Some(hit) = LABELS.with_borrow(|m| m.get(&key).map(|c| (c.gp, c.w, c.h, c.text_h, c.pad))) { return Some(hit); }
    let built = build_cached_label(&key)?;
    let info = (built.gp, built.w, built.h, built.text_h, built.pad);
    LABELS.with_borrow_mut(|m| { if m.len() > 512 { m.clear(); } m.insert(key, built); });
    Some(info)
}

pub(super) unsafe fn draw_crisp_marquee(g: *mut GpGraphics, mr: RECT, accent: u32) {
    let (w, h) = (mr.right - mr.left, mr.bottom - mr.top);
    if w <= 1 || h <= 1 { return; }
    GdipSetSmoothingMode(g, SmoothingModeNone);
    GdipSetPixelOffsetMode(g, PixelOffsetModeNone);
    let (mut br, mut pen) = (ptr::null_mut(), ptr::null_mut());
    if GdipCreateSolidFill(argb(66, accent), &mut br) == 0 && !br.is_null() { GdipFillRectangleI(g, br as *mut GpBrush, mr.left, mr.top, w, h); GdipDeleteBrush(br as *mut GpBrush); }
    if GdipCreatePen1(argb(225, accent), 1.0, UnitPixel, &mut pen) == 0 && !pen.is_null() { GdipDrawRectangleI(g, pen, mr.left, mr.top, w - 1, h - 1); GdipDeletePen(pen); }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
}

pub(super) unsafe fn draw_plain_text(g: *mut GpGraphics, s: &str, r: RECT, font_px: f32, color: u32) {
    let Some((fam, font)) = open_gp_font(font_px) else { return };
    let (mut fmt, mut br) = (ptr::null_mut(), ptr::null_mut());
    if GdipCreateStringFormat(StringFormatFlagsNoWrap, 0, &mut fmt) == 0 && !fmt.is_null() {
        GdipSetStringFormatAlign(fmt, StringAlignmentCenter);
        GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
        GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);
        if GdipCreateSolidFill(color, &mut br) == 0 && !br.is_null() {
            let wide = w(s);
            let rf = RectF { X: r.left as f32, Y: r.top as f32, Width: (r.right - r.left).max(1) as f32, Height: (r.bottom - r.top).max(1) as f32 };
            GdipDrawString(g, wide.as_ptr(), wide.len().saturating_sub(1) as i32, font, &rf, fmt, br as *mut GpBrush);
            GdipDeleteBrush(br as *mut GpBrush);
        }
        GdipDeleteStringFormat(fmt);
    }
    GdipDeleteFont(font); GdipDeleteFontFamily(fam);
}

// ---------- Public Control API ----------

pub unsafe fn clear_label_cache() {
    LABELS.with_borrow_mut(|m| m.clear());
    SYS_FONT.with_borrow_mut(|f| *f = None);
}

fn rects_eq(a: &[RECT], b: &[RECT]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.left == y.left && x.top == y.top && x.right == y.right && x.bottom == y.bottom)
}

pub(super) fn mark_surface_dirty() {
    SURFACE_DIRTY.set(true);
    SURFACE.with(|s| if let Ok(mut s) = s.try_borrow_mut() { s.ready = false; });
}

pub(super) fn surface_is_ready() -> bool {
    !SURFACE_DIRTY.get() && SURFACE.with(|s| s.try_borrow().is_ok_and(|s| s.ready))
}

pub unsafe fn set_live(h: HWND, list: HWND, active: bool, cutouts: Vec<RECT>) {
    let was = LIVE_MODE.get();
    let changed = STATE.with_borrow_mut(|s| { let ch = was != active || !rects_eq(&s.cutouts, &cutouts); s.cutouts = cutouts; s.pending = false; ch });
    LIVE_MODE.set(active);
    if !changed { return; }
    mark_surface_dirty();
    let ex = GetWindowLongPtrW(list, GWL_EXSTYLE);
    if active {
        if !was {
            if (ex & WS_EX_LAYERED as isize) != 0 { SetWindowLongPtrW(list, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize)); }
            SetWindowLongPtrW(list, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
        }
        render_core(list, None, None);
    } else {
        SetWindowLongPtrW(list, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
        render_core(list, None, None);
        RedrawWindow(h, ptr::null(), ptr::null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}

pub unsafe fn invalidate_wallpaper(list: HWND) { mark_surface_dirty(); request_render(list); }

pub unsafe fn request_render(list: HWND) {
    if list.is_null() || !ATTACHED.get() || SUPPRESS_POST.get() { return; }
    let post = STATE.with_borrow_mut(|s| if s.pending { false } else { s.pending = true; true });
    if post { PostMessageW(list, WM_DESK_RENDER, 0, 0); }
}

pub(super) fn drag_ghost_bounds(g: &DragGhost, px: i32) -> Option<RECT> {
    let mut bounds = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    for icon in &g.icons {
        let r = RECT { left: icon.x - 2, top: icon.y - 2, right: icon.x + px + 2, bottom: icon.y + px + 2 };
        bounds = rect_union(bounds, r);
    }
    (!rect_empty(bounds)).then_some(bounds)
}

pub unsafe fn set_drag_ghost(list: HWND, ghost: Option<DragGhost>) {
    let px = STATE.with_borrow(|s| s.icon_px.max(1));
    let same = STATE.with_borrow(|s| s.drag_ghost == ghost);
    if same { return; }
    let new_rect = ghost.as_ref().and_then(|g| drag_ghost_bounds(g, px));
    let old = STATE.with_borrow_mut(|s| std::mem::replace(&mut s.drag_ghost, ghost));
    let mut dirty = new_rect.unwrap_or(RECT { left: 0, top: 0, right: 0, bottom: 0 });
    if let Some(g) = old {
        if let Some(r) = drag_ghost_bounds(&g, px) { dirty = rect_union(dirty, r); }
    }
    if !rect_empty(dirty) { render_core(list, Some(dirty), None); }
}

pub unsafe fn attach(list: HWND) {
    ATTACHED.set(true);
    SetWindowSubclass(list, Some(desk_list_sub), 2, 0);
    let st = GetWindowLongPtrW(list, GWL_STYLE);
    if (st & (WS_HSCROLL | WS_VSCROLL) as isize) != 0 {
        SetWindowLongPtrW(list, GWL_STYLE, st & !(WS_HSCROLL | WS_VSCROLL) as isize);
    }
}

/// Returns the surface size for `list`. In layered live-wallpaper mode `UpdateLayeredWindow` resizes the window rect
/// to `psize`, so we must use `GetWindowRect` rather than `GetClientRect` (otherwise any non-client inset such as
/// scrollbars creates a `UpdateLayeredWindow -> WM_SIZE -> shrink` loop that collapses the desktop to a tiny speck).
pub(super) unsafe fn surface_extent(list: HWND, live: bool) -> (i32, i32) {
    if live {
        let mut wr: RECT = std::mem::zeroed();
        if GetWindowRect(list, &mut wr) == 0 { return (0, 0); }
        (wr.right - wr.left, wr.bottom - wr.top)
    } else {
        let mut cr: RECT = std::mem::zeroed();
        if GetClientRect(list, &mut cr) == 0 { return (0, 0); }
        (cr.right, cr.bottom)
    }
}
