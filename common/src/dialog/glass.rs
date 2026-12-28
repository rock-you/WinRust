//! Aurora glass backdrop, contrast ink selection, and owner-window centering for `crate::dialog`.
use super::{DialogLayout, RectPx};
use super::paint::Colors;
use crate::style::{argb, aurora_pixels, colorref_to_rgb, rgb};
use std::{mem::zeroed, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::{Gdi::*, GdiPlus::*},
};

fn rel_luma(c: u32) -> f32 {
    let ch = |s: u32| {
        let v = ((c >> s) & 255) as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(0) + 0.7152 * ch(8) + 0.0722 * ch(16)
}

fn contrast_ratio(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Picks whichever of crisp white or near-black ink achieves higher WCAG contrast on `bg`.
pub(super) fn contrast_ink(bg: u32) -> u32 {
    let lb = rel_luma(bg);
    let dark = rgb(18, 22, 26);
    let white = rgb(255, 255, 255);
    if contrast_ratio(lb, rel_luma(dark)) >= contrast_ratio(lb, rel_luma(white)) { dark } else { white }
}

/// Builds a cached full-dialog backdrop DIB (Aurora or solid/style backdrop + footer band + divider).
pub(super) unsafe fn build_backdrop(like: HDC, lo: &DialogLayout, c: Colors, dpi: i32) -> Option<(HDC, HBITMAP, HGDIOBJ)> {
    let (w, h) = (lo.width.max(1), lo.height.max(1));
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed()
            },
            ..zeroed()
        };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(like, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            if !bmp.is_null() { DeleteObject(bmp as _); }
            return None;
        }
        let dc = CreateCompatibleDC(like);
        let old = SelectObject(dc, bmp as _);
        let dst = std::slice::from_raw_parts_mut(bits as *mut u32, w as usize * h as usize);
        if c.glass {
            let px = aurora_pixels(w as usize, h as usize, c.bg, if c.light { 0.45 } else { 1.0 }, c.glows);
            dst.copy_from_slice(&px);
        } else {
            dst.fill(colorref_to_rgb(c.bg));
        }
        let all = RECT { left: 0, top: 0, right: w, bottom: h };
        if !c.glass && c.use_style_backdrop {
            crate::style::backdrop(dc, all, dpi.max(96) as f32 / 96.0);
        }
        let mut g = null_mut::<GpGraphics>();
        GdipCreateFromHDC(dc, &mut g);
        if !g.is_null() {
            let (ft_col, ft_a, ln_col, ln_a) = if c.glass {
                if c.light { (0u32, 0.035f32, 0u32, 0.09f32) } else { (rgb(255, 255, 255), 0.05f32, rgb(255, 255, 255), 0.14f32) }
            } else {
                (c.footer, 1.0, c.line, 1.0)
            };
            let mut br = null_mut::<GpSolidFill>();
            if GdipCreateSolidFill(argb(ft_col, ft_a), &mut br) == 0 && !br.is_null() {
                GdipFillRectangle(g, br as *mut GpBrush, 0.0, lo.footer_top as f32, w as f32, (h - lo.footer_top).max(0) as f32);
                GdipDeleteBrush(br as *mut GpBrush);
            }
            let mut ln = null_mut::<GpSolidFill>();
            if GdipCreateSolidFill(argb(ln_col, ln_a), &mut ln) == 0 && !ln.is_null() {
                GdipFillRectangle(g, ln as *mut GpBrush, 0.0, lo.footer_top as f32, w as f32, 1.0);
                GdipDeleteBrush(ln as *mut GpBrush);
            }
            GdipDeleteGraphics(g);
        }
        GdiFlush();
        Some((dc, bmp, old))
    }
}

pub(super) unsafe fn free_backdrop(b: (HDC, HBITMAP, HGDIOBJ)) {
    unsafe {
        SelectObject(b.0, b.2);
        DeleteObject(b.1 as _);
        DeleteDC(b.0);
    }
}

/// Centers a `(ww, wh)` dialog over `owner_rc` (or `work` when absent), clamped inside `work`.
pub(super) fn center_rect(owner_rc: Option<RECT>, work: RECT, ww: i32, wh: i32) -> (i32, i32) {
    let base = owner_rc.unwrap_or(work);
    let x = base.left + (base.right - base.left - ww) / 2;
    let y = base.top + (base.bottom - base.top - wh) / 2;
    let max_x = (work.right - ww).max(work.left);
    let max_y = (work.bottom - wh).max(work.top);
    (x.clamp(work.left, max_x), y.clamp(work.top, max_y))
}

#[allow(dead_code)]
pub(super) fn rect_is_valid(r: RectPx) -> bool { r.w() > 0 && r.h() > 0 }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_ink_picks_readable_foreground_for_light_and_dark_accents() {
        assert_eq!(contrast_ink(rgb(43, 228, 202)), rgb(18, 22, 26)); // Lagoon bright teal
        assert_eq!(contrast_ink(rgb(255, 143, 189)), rgb(18, 22, 26)); // Sakura pink
        assert_eq!(contrast_ink(rgb(0, 103, 192)), rgb(255, 255, 255)); // Win11 Light blue
        assert_eq!(contrast_ink(rgb(30, 30, 40)), rgb(255, 255, 255)); // dark custom accent
    }

    #[test]
    fn center_rect_centers_on_owner_and_clamps_to_work_area() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let owner = RECT { left: 100, top: 100, right: 900, bottom: 700 };
        assert_eq!(center_rect(Some(owner), work, 400, 300), (300, 250));
        let edge = RECT { left: -100, top: 900, right: 200, bottom: 1100 };
        assert_eq!(center_rect(Some(edge), work, 400, 300), (0, 740));
        assert_eq!(center_rect(None, work, 400, 300), (760, 370));
    }
}
