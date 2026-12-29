//! The picture of the corners and shadow.

use super::*;

/// The rounded corners and the shadow along the inside of the frame and bar, as one click-through picture.
pub(super) unsafe fn paint_overlay(h: HWND, x: i32, y: i32, width: i32, height: i32, radius: i32, shadow: i32) {
    if width <= 0 || height <= 0 {
        return;
    }
    let dc = CreateCompatibleDC(null_mut());
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = width;
    bi.bmiHeader.biHeight = -height;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits = null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bits.is_null() {
        DeleteDC(dc);
        return;
    }
    let rgb = COLOR.load(Relaxed);
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
    let (hw, hh, r) = (width as f32 / 2.0, height as f32 / 2.0, radius as f32);
    for py in 0..height {
        let qy = (py as f32 + 0.5 - hh).abs() - (hh - r);
        for px in 0..width {
            let qx = (px as f32 + 0.5 - hw).abs() - (hw - r);
            // signed distance to the rounded rectangle: negative inside
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let frame = (d + 0.5).clamp(0.0, 1.0);
            let near = (1.0 - (-d).max(0.0) / shadow as f32).max(0.0);
            let alpha = frame + SHADOW_PERCENT.load(Relaxed) as f32 / 100.0 * near * near * (1.0 - frame);
            let ch = |s: u32| (((rgb >> s) & 255) as f32 * frame) as u32;
            pixels[(py * width + px) as usize] = (((alpha * 255.0) as u32) << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0);
        }
    }
    let old = SelectObject(dc, bmp as _);
    let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
    UpdateLayeredWindow(h, null_mut(), &POINT { x, y }, &SIZE { cx: width, cy: height }, dc, &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA);
    SelectObject(dc, old);
    DeleteObject(bmp as _);
    DeleteDC(dc);
}
