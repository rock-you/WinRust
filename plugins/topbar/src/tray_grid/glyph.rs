//! Win32 ink-bound glyph rasterization, caching, and ink-centered text rendering.

use super::*;
use windows_sys::Win32::Graphics::Gdi::{
    FIXED, GGO_GRAY8_BITMAP, GLYPHMETRICS, GetGlyphOutlineW, GetTextMetricsW, MAT2, TEXTMETRICW,
};
use windows_sys::Win32::Graphics::GdiPlus::{
    GdipCreateBitmapFromScan0, GdipDisposeImage, GdipDrawImageRectI, GdipSetInterpolationMode,
    GdipSetPixelOffsetMode, InterpolationModeHighQualityBicubic, PixelOffsetModeHighQuality,
};

const RASTER_PX: i32 = 64;

#[derive(Clone)]
pub(super) struct GlyphMask {
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) em_center_y: f32,
    alpha: Vec<u8>,
}

thread_local! {
    static MASKS: RefCell<HashMap<(&'static str, char), Option<GlyphMask>>> = RefCell::new(HashMap::new());
    static PCT_CACHE: Cell<(u64, i32)> = const { Cell::new((0, 0)) };
    static FALLBACK_FONTS: RefCell<HashMap<(&'static str, i32), HFONT>> = RefCell::new(HashMap::new());
}

/// Drops cached glyph ink masks, DPI-only fallback fonts, and percentage measurements (call on style/font reload).
pub(crate) fn invalidate() {
    MASKS.with_borrow_mut(HashMap::clear);
    PCT_CACHE.set((0, 0));
    FALLBACK_FONTS.with_borrow_mut(|fonts| {
        for (_, f) in fonts.drain() {
            if !f.is_null() {
                unsafe { DeleteObject(f) };
            }
        }
    });
}

fn pct_logical_width() -> i32 {
    let scale = display_scale().max(0.5);
    let fonts = unsafe { bar_fonts() };
    let key = crate::FONTS.get()[0].1 ^ key_of(scale.to_bits());
    let (cached_key, cached_w) = PCT_CACHE.get();
    if cached_key == key && cached_w > 0 {
        return cached_w;
    }
    let w = unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return 34;
        }
        let px = text_size(dc, fonts[0], "100%").0;
        DeleteDC(dc);
        ((px as f32 / scale).ceil() as i32 + 2).max(20)
    };
    PCT_CACHE.set((key, w));
    w
}

/// Active tray grid metrics for the current bar orientation, icon size, text scale, and language label.
pub(crate) fn metrics() -> Grid {
    let icon = crate::tray::tray_px();
    let pct = pct_logical_width();
    LANG_LABEL.with_borrow(|label| Grid::new(icon, pct, label, vert(), opt(Opt::NoBatteryPct) == 0))
}

pub(super) fn measure_mask(face: &'static str, ch: char) -> Option<GlyphMask> {
    if ch == '\0' {
        return None;
    }
    MASKS.with_borrow_mut(|cache| {
        if let Some(hit) = cache.get(&(face, ch)) {
            return hit.clone();
        }
        if cache.len() >= 128 {
            cache.clear();
        }
        let built = unsafe { rasterize_glyph_mask(face, ch) };
        cache.insert((face, ch), built.clone());
        built
    })
}

unsafe fn rasterize_glyph_mask(face: &str, ch: char) -> Option<GlyphMask> {
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let wf = wide(face);
    let font = CreateFontW(-RASTER_PX, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wf.as_ptr());
    if font.is_null() {
        DeleteDC(dc);
        return None;
    }
    let old = SelectObject(dc, font);
    let mut tm: TEXTMETRICW = zeroed();
    let has_tm = GetTextMetricsW(dc, &mut tm) != 0;
    let one = FIXED { fract: 0, value: 1 };
    let zero = FIXED { fract: 0, value: 0 };
    let mat = MAT2 { eM11: one, eM12: zero, eM21: zero, eM22: one };
    let mut gm: GLYPHMETRICS = zeroed();
    let bytes = GetGlyphOutlineW(dc, ch as u32, GGO_GRAY8_BITMAP, &mut gm, 0, null_mut(), &mat);
    let mask = if bytes != u32::MAX && bytes > 0 && gm.gmBlackBoxX > 0 && gm.gmBlackBoxY > 0 {
        let mut raw = vec![0u8; bytes as usize];
        let got = GetGlyphOutlineW(dc, ch as u32, GGO_GRAY8_BITMAP, &mut gm, bytes, raw.as_mut_ptr().cast(), &mat);
        if got != u32::MAX {
            let (w, h) = (gm.gmBlackBoxX as usize, gm.gmBlackBoxY as usize);
            let stride = (w + 3) & !3;
            if stride * h <= raw.len() {
                let mut alpha = Vec::with_capacity(w * h);
                for y in 0..h {
                    for &g in &raw[y * stride..y * stride + w] {
                        alpha.push(((g.min(64) as u32 * 255 + 32) / 64) as u8);
                    }
                }
                let em_center_y = if has_tm {
                    let em_mid_up = (tm.tmAscent - tm.tmInternalLeading - tm.tmDescent) as f32 * 0.5;
                    gm.gmptGlyphOrigin.y as f32 - em_mid_up
                } else {
                    h as f32 * 0.5
                };
                Some(GlyphMask { w: w as i32, h: h as i32, em_center_y, alpha })
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };
    SelectObject(dc, old);
    DeleteObject(font);
    DeleteDC(dc);
    mask
}

unsafe fn fallback_glyph_font(face: &'static str, px: i32) -> HFONT {
    FALLBACK_FONTS.with_borrow_mut(|fonts| {
        if let Some(&f) = fonts.get(&(face, px)) {
            return f;
        }
        if fonts.len() >= 16 {
            for (_, f) in fonts.drain() {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
        let wf = wide(face);
        let f = CreateFontW(-px.max(1), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wf.as_ptr());
        fonts.insert((face, px), f);
        f
    })
}

unsafe fn draw_tinted_mask(dc: HDC, mask: &GlyphMask, dst: RECT, color: u32) -> bool {
    let (dw, dh) = (dst.right - dst.left, dst.bottom - dst.top);
    if dw <= 0 || dh <= 0 || mask.w <= 0 || mask.h <= 0 {
        return false;
    }
    let [r, g, b, _] = color.to_le_bytes();
    let mut pixels = vec![0u32; (mask.w * mask.h) as usize];
    for (p, &a) in pixels.iter_mut().zip(&mask.alpha) {
        *p = u32::from_le_bytes([b, g, r, a]);
    }
    let mut bitmap = null_mut();
    // PixelFormat32bppARGB; `pixels` stays alive until `GdipDisposeImage`.
    if GdipCreateBitmapFromScan0(mask.w, mask.h, mask.w * 4, 0x0026_200A, pixels.as_mut_ptr().cast(), &mut bitmap) != 0 {
        return false;
    }
    let mut graphics = null_mut();
    let mut ok = false;
    if GdipCreateFromHDC(dc, &mut graphics) == 0 && !graphics.is_null() {
        GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
        GdipSetPixelOffsetMode(graphics, PixelOffsetModeHighQuality);
        ok = GdipDrawImageRectI(graphics, bitmap.cast(), dst.left, dst.top, dw, dh) == 0;
        GdipDeleteGraphics(graphics);
    }
    GdipDisposeImage(bitmap.cast());
    ok
}

/// Fits a glyph ink box into `cell` so its optical axis (`em_center_y`) aligns with `cell`'s vertical center.
/// Asymmetric protrusions (such as the charging bolt on Classic battery glyphs) extend past `target_h` inside
/// `cell` without shrinking or shifting the main body; partial fragments outside the middle band fall back to
/// geometric centering.
pub(super) fn fit_optical_rect(
    cell: RECT,
    mask_w: i32,
    mask_h: i32,
    em_center_y: f32,
    target_w: i32,
    target_h: i32,
) -> Option<RECT> {
    let cell_w = cell.right - cell.left;
    let cell_h = cell.bottom - cell.top;
    if mask_w <= 0 || mask_h <= 0 || target_w <= 0 || target_h <= 0 || cell_w <= 0 || cell_h <= 0 {
        return None;
    }
    let (mw, mh) = (mask_w as f32, mask_h as f32);
    let in_band = em_center_y >= mh * 0.25 && em_center_y <= mh * 0.75;
    let (anchor_y, body_h) = if in_band {
        (em_center_y, (em_center_y.min(mh - em_center_y) * 2.0).max(1.0))
    } else {
        (mh * 0.5, mh)
    };
    let scale = (target_w as f32 / mw)
        .min(target_h as f32 / body_h)
        .min(cell_w as f32 / mw)
        .min(cell_h as f32 / mh);
    let rw = ((mw * scale).round() as i32).clamp(1, cell_w);
    let rh = ((mh * scale).round() as i32).clamp(1, cell_h);
    let left = cell.left + (cell_w - rw) / 2;
    let anchor_px = anchor_y * (rh as f32 / mh);
    let cell_mid_y = cell.top as f32 + cell_h as f32 * 0.5;
    let top = ((cell_mid_y - anchor_px).round() as i32).clamp(cell.top, cell.bottom - rh);
    Some(RECT { left, top, right: left + rw, bottom: top + rh })
}

/// Draws a system status glyph fitted into the shared DPI-only grid box along its optical em-square axis.
pub(crate) unsafe fn ink_glyph(dc: HDC, s: &str, cell: RECT, color: u32) -> (i32, i32) {
    let (bw, bh) = metrics().glyph_box();
    let scale = display_scale();
    let cell_w = (cell.right - cell.left).max(1);
    let cell_h = (cell.bottom - cell.top).max(1);
    let target_w = glyph_px_for_dpi(scale, bw).min(cell_w);
    let target_h = glyph_px_for_dpi(scale, bh).min(cell_h);
    let ch = s.chars().next().unwrap_or('\0');
    let face = winrust_common::style::icon_face_for(ch);
    if let Some(mask) = measure_mask(face, ch)
        && let Some(dst) = fit_optical_rect(cell, mask.w, mask.h, mask.em_center_y, target_w, target_h)
        && draw_tinted_mask(dc, &mask, dst, color)
    {
        return (dst.right - dst.left, dst.bottom - dst.top);
    }
    let fallback = fallback_glyph_font(face, glyph_px_for_dpi(scale, metrics().icon));
    let old = SelectObject(dc, fallback);
    text(dc, s, cell, color, DT_CENTER);
    SelectObject(dc, old);
    (target_w, target_h)
}

/// Draws tray text with its visible ink centered vertically on `r` (compensating for font ascent/descent).
pub(crate) unsafe fn ink_text(dc: HDC, s: &str, r: RECT, color: u32, flags: u32) {
    let mut tm: TEXTMETRICW = zeroed();
    let dy = if GetTextMetricsW(dc, &mut tm) != 0 {
        ink_text_dy(tm.tmDescent, tm.tmInternalLeading)
    } else {
        0
    };
    text(dc, s, RECT { top: r.top + dy, bottom: r.bottom + dy, ..r }, color, flags);
}
