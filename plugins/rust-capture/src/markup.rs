//! Vector annotation model with undo/redo, self-healing step badges, 3 arrow styles,
//! mosaic pixelation, rounded-shadow Beauty Frame, and 8-format color formatter.
#![allow(unsafe_op_in_unsafe_fn)]
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::{
        Gdi::*,
        GdiPlus::{
            GdipCreateFromHDC, GdipCreatePen1,
            GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePen, GdipDrawEllipse,
            GdipDrawLine, GdipDrawRectangle, GdipFillEllipse, GdipSetSmoothingMode,
            GpBrush, GpGraphics, GpPen, GpSolidFill, SmoothingModeAntiAlias, UnitPixel,
        },
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Rect,
    Ellipse,
    Arrow,
    Pen,
    Highlight,
    StepBadge,
    Mosaic,
    Text,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArrowStyle {
    Solid,
    Hollow,
    Double,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub id: u64,
    pub tool: Tool,
    pub color: u32, // 0x00RRGGBB
    pub stroke: f32,
    pub arrow_style: ArrowStyle,
    pub start: (i32, i32),
    pub end: (i32, i32),
    pub points: Vec<(i32, i32)>,
    pub text: String,
    pub step_num: usize,
}

#[derive(Clone, Debug, Default)]
pub struct MarkupStack {
    pub items: Vec<Annotation>,
    pub redo: Vec<Annotation>,
    pub beauty_frame: bool,
    next_id: u64,
}

impl MarkupStack {
    pub fn push(&mut self, mut ann: Annotation) {
        self.next_id += 1;
        ann.id = self.next_id;
        self.items.push(ann);
        self.redo.clear();
        self.recompute_step_badges();
    }

    pub fn undo(&mut self) -> bool {
        if let Some(last) = self.items.pop() {
            self.redo.push(last);
            self.recompute_step_badges();
            true
        } else {
            false
        }
    }

    pub fn redo_last(&mut self) -> bool {
        if let Some(item) = self.redo.pop() {
            self.items.push(item);
            self.recompute_step_badges();
            true
        } else {
            false
        }
    }

    pub fn remove_by_id(&mut self, id: u64) -> bool {
        if let Some(pos) = self.items.iter().position(|a| a.id == id) {
            self.items.remove(pos);
            self.recompute_step_badges();
            true
        } else {
            false
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<u64> {
        for ann in self.items.iter().rev() {
            if ann_hit_test(ann, x, y) {
                return Some(ann.id);
            }
        }
        None
    }

    /// Self-healing numbering: deleting step #2 automatically renumbers #3 -> #2.
    pub fn recompute_step_badges(&mut self) {
        let mut n = 0usize;
        for a in &mut self.items {
            if a.tool == Tool::StepBadge {
                n += 1;
                a.step_num = n;
            }
        }
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.items.clear();
        self.redo.clear();
    }
}

/// Formats pixel `(r, g, b)` into 8 standard color formats (`0..8`).
pub fn format_color(r: u8, g: u8, b: u8, fmt_idx: usize) -> (&'static str, String) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / d) % 6.0)
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / d) + 2.0)
    } else {
        60.0 * (((rf - gf) / d) + 4.0)
    };
    let h_deg = ((h + 360.0) % 360.0).round() as i32;
    let l = (max + min) * 0.5;
    let s_hsl = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let s_hsv = if max == 0.0 { 0.0 } else { d / max };
    let k = 1.0 - max;
    let (c, m, y) = if k >= 0.9999 {
        (0.0, 0.0, 0.0)
    } else {
        ((1.0 - rf - k) / (1.0 - k), (1.0 - gf - k) / (1.0 - k), (1.0 - bf - k) / (1.0 - k))
    };

    match fmt_idx % 8 {
        0 => ("HEX", format!("#{r:02X}{g:02X}{b:02X}")),
        1 => ("RGB", format!("{r}, {g}, {b}")),
        2 => ("CSS", format!("rgb({r}, {g}, {b})")),
        3 => ("HSL", format!("hsl({h_deg}, {}%, {}%)", (s_hsl * 100.0).round() as i32, (l * 100.0).round() as i32)),
        4 => ("HSV", format!("hsv({h_deg}, {}%, {}%)", (s_hsv * 100.0).round() as i32, (max * 100.0).round() as i32)),
        5 => ("CMYK", format!("cmyk({}%, {}%, {}%, {}%)", (c * 100.0).round() as i32, (m * 100.0).round() as i32, (y * 100.0).round() as i32, (k * 100.0).round() as i32)),
        6 => ("0xARGB", format!("0xFF{r:02X}{g:02X}{b:02X}")),
        _ => ("COLORREF", format!("0x{:06X}", (r as u32) | ((g as u32) << 8) | ((b as u32) << 16))),
    }
}

fn argb(alpha: u8, rgb: u32) -> u32 {
    ((alpha as u32) << 24) | (rgb & 0x00FF_FFFF)
}

fn colorref(rgb: u32) -> u32 {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    r | (g << 8) | (b << 16)
}

/// Applies a pixelation mosaic over `rect` in a top-down 32bpp BGRA pixel buffer.
pub fn apply_mosaic_bgra(bgra: &mut [u8], w: i32, h: i32, rect: RECT, block: i32) {
    let block = block.max(4);
    let x0 = rect.left.clamp(0, w);
    let y0 = rect.top.clamp(0, h);
    let x1 = rect.right.clamp(0, w);
    let y1 = rect.bottom.clamp(0, h);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let mut by = y0;
    while by < y1 {
        let bh = (by + block).min(y1) - by;
        let mut bx = x0;
        while bx < x1 {
            let bw = (bx + block).min(x1) - bx;
            let (mut sb, mut sg, mut sr, mut cnt) = (0u64, 0u64, 0u64, 0u64);
            for yy in by..by + bh {
                for xx in bx..bx + bw {
                    let off = ((yy * w + xx) * 4) as usize;
                    if off + 3 < bgra.len() {
                        sb += bgra[off] as u64;
                        sg += bgra[off + 1] as u64;
                        sr += bgra[off + 2] as u64;
                        cnt += 1;
                    }
                }
            }
            if cnt > 0 {
                let ab = (sb / cnt) as u8;
                let ag = (sg / cnt) as u8;
                let ar = (sr / cnt) as u8;
                for yy in by..by + bh {
                    for xx in bx..bx + bw {
                        let off = ((yy * w + xx) * 4) as usize;
                        if off + 3 < bgra.len() {
                            bgra[off] = ab;
                            bgra[off + 1] = ag;
                            bgra[off + 2] = ar;
                            bgra[off + 3] = 255;
                        }
                    }
                }
            }
            bx += block;
        }
        by += block;
    }
}

/// Renders all vector annotations onto `dc`, offset by `(ox, oy)` (e.g. `(-sel.left, -sel.top)`).
pub unsafe fn render_annotations(dc: HDC, items: &[Annotation], ox: i32, oy: i32, font: HFONT) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    SetBkMode(dc, TRANSPARENT as i32);

    for a in items {
        let sx = (a.start.0 + ox) as f32;
        let sy = (a.start.1 + oy) as f32;
        let ex = (a.end.0 + ox) as f32;
        let ey = (a.end.1 + oy) as f32;
        let (lx, rx) = (sx.min(ex), sx.max(ex));
        let (ty, by) = (sy.min(ey), sy.max(ey));

        match a.tool {
            Tool::Select => {}
            Tool::Mosaic => {
                // Visual preview frame when drawing directly on DC without BGRA pass
                let mut pen: *mut GpPen = null_mut();
                if GdipCreatePen1(0xAA88_8888, 1.5, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipDrawRectangle(g, pen, lx, ty, (rx - lx).max(1.0), (by - ty).max(1.0));
                    GdipDeletePen(pen);
                }
            }
            Tool::Rect => {
                let mut pen: *mut GpPen = null_mut();
                if GdipCreatePen1(argb(255, a.color), a.stroke, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipDrawRectangle(g, pen, lx, ty, (rx - lx).max(1.0), (by - ty).max(1.0));
                    GdipDeletePen(pen);
                }
            }
            Tool::Ellipse => {
                let mut pen: *mut GpPen = null_mut();
                if GdipCreatePen1(argb(255, a.color), a.stroke, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipDrawEllipse(g, pen, lx, ty, (rx - lx).max(1.0), (by - ty).max(1.0));
                    GdipDeletePen(pen);
                }
            }
            Tool::Pen | Tool::Highlight => {
                let alpha = if a.tool == Tool::Highlight { 110 } else { 255 };
                let width = if a.tool == Tool::Highlight { a.stroke * 4.5 } else { a.stroke };
                let mut pen: *mut GpPen = null_mut();
                if GdipCreatePen1(argb(alpha, a.color), width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    for win in a.points.windows(2) {
                        GdipDrawLine(
                            g,
                            pen,
                            (win[0].0 + ox) as f32,
                            (win[0].1 + oy) as f32,
                            (win[1].0 + ox) as f32,
                            (win[1].1 + oy) as f32,
                        );
                    }
                    GdipDeletePen(pen);
                }
            }
            Tool::Arrow => {
                draw_arrow(g, sx, sy, ex, ey, a.color, a.stroke, a.arrow_style);
            }
            Tool::StepBadge => {
                let r = 13.0f32;
                let mut br: *mut GpSolidFill = null_mut();
                if GdipCreateSolidFill(argb(255, a.color), &mut br) == 0 && !br.is_null() {
                    GdipFillEllipse(g, br as *mut GpBrush, ex - r, ey - r, r * 2.0, r * 2.0);
                    GdipDeleteBrush(br as *mut GpBrush);
                }
                let mut pen: *mut GpPen = null_mut();
                if GdipCreatePen1(0xFFFF_FFFF, 2.0, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipDrawEllipse(g, pen, ex - r, ey - r, r * 2.0, r * 2.0);
                    GdipDeletePen(pen);
                }
                SelectObject(dc, font as _);
                SetTextColor(dc, 0x00FF_FFFF);
                let mut tr = RECT {
                    left: (ex - r) as i32,
                    top: (ey - r) as i32,
                    right: (ex + r) as i32,
                    bottom: (ey + r) as i32,
                };
                let mut txt: Vec<u16> = format!("{}\0", a.step_num).encode_utf16().collect();
                DrawTextW(dc, txt.as_mut_ptr(), -1, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            Tool::Text => {
                if !a.text.is_empty() {
                    SelectObject(dc, font as _);
                    SetTextColor(dc, colorref(a.color));
                    let mut tr = RECT { left: ex as i32, top: ey as i32, right: ex as i32 + 420, bottom: ey as i32 + 120 };
                    let mut txt: Vec<u16> = a.text.encode_utf16().chain([0]).collect();
                    DrawTextW(dc, txt.as_mut_ptr(), -1, &mut tr, DT_LEFT | DT_TOP | DT_WORDBREAK);
                }
            }
        }
    }

    GdipDeleteGraphics(g);
}

unsafe fn draw_arrow(g: *mut GpGraphics, sx: f32, sy: f32, ex: f32, ey: f32, color: u32, stroke: f32, style: ArrowStyle) {
    let dx = ex - sx;
    let dy = ey - sy;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 2.0 {
        return;
    }
    let ang = dy.atan2(dx);
    let head = (12.0 + stroke * 2.0).min(len * 0.45);
    let spread = 0.44f32;
    let p1x = ex - head * (ang - spread).cos();
    let p1y = ey - head * (ang - spread).sin();
    let p2x = ex - head * (ang + spread).cos();
    let p2y = ey - head * (ang + spread).sin();

    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(255, color), stroke, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawLine(g, pen, sx, sy, ex, ey);
        match style {
            ArrowStyle::Solid => {
                GdipDrawLine(g, pen, ex, ey, p1x, p1y);
                GdipDrawLine(g, pen, ex, ey, p2x, p2y);
                let midx = (p1x + p2x) * 0.5;
                let midy = (p1y + p2y) * 0.5;
                GdipDrawLine(g, pen, p1x, p1y, midx, midy);
                GdipDrawLine(g, pen, p2x, p2y, midx, midy);
            }
            ArrowStyle::Hollow => {
                GdipDrawLine(g, pen, ex, ey, p1x, p1y);
                GdipDrawLine(g, pen, ex, ey, p2x, p2y);
                GdipDrawLine(g, pen, p1x, p1y, p2x, p2y);
            }
            ArrowStyle::Double => {
                GdipDrawLine(g, pen, ex, ey, p1x, p1y);
                GdipDrawLine(g, pen, ex, ey, p2x, p2y);
                let q1x = sx + head * (ang - spread).cos();
                let q1y = sy + head * (ang - spread).sin();
                let q2x = sx + head * (ang + spread).cos();
                let q2y = sy + head * (ang + spread).sin();
                GdipDrawLine(g, pen, sx, sy, q1x, q1y);
                GdipDrawLine(g, pen, sx, sy, q2x, q2y);
            }
        }
        GdipDeletePen(pen);
    }
}

/// Computes `(left, top, right, bottom)` bounds of an annotation in overlay coordinates.
pub fn annotation_bounds(a: &Annotation) -> (i32, i32, i32, i32) {
    match a.tool {
        Tool::StepBadge => (a.start.0 - 15, a.start.1 - 15, a.start.0 + 15, a.start.1 + 15),
        Tool::Pen | Tool::Highlight if !a.points.is_empty() => {
            let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for &(px, py) in &a.points {
                l = l.min(px);
                t = t.min(py);
                r = r.max(px);
                b = b.max(py);
            }
            let pad = (a.stroke as i32).max(4);
            (l - pad, t - pad, r + pad, b + pad)
        }
        Tool::Text => (a.start.0 - 4, a.start.1 - 4, a.start.0 + (a.text.len() as i32 * 10).max(60), a.start.1 + 28),
        _ => (
            a.start.0.min(a.end.0),
            a.start.1.min(a.end.1),
            a.start.0.max(a.end.0),
            a.start.1.max(a.end.1),
        ),
    }
}

fn point_seg_dist2(px: i32, py: i32, ax: i32, ay: i32, bx: i32, by: i32) -> f64 {
    let (dx, dy) = ((bx - ax) as f64, (by - ay) as f64);
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-6 {
        let (ex, ey) = ((px - ax) as f64, (py - ay) as f64);
        return ex * ex + ey * ey;
    }
    let t = (((px - ax) as f64 * dx + (py - ay) as f64 * dy) / len2).clamp(0.0, 1.0);
    let proj_x = ax as f64 + t * dx;
    let proj_y = ay as f64 + t * dy;
    let (ex, ey) = (px as f64 - proj_x, py as f64 - proj_y);
    ex * ex + ey * ey
}

fn ann_hit_test(a: &Annotation, x: i32, y: i32) -> bool {
    let thresh = ((a.stroke as f64) + 6.0).powi(2);
    match a.tool {
        Tool::Arrow => point_seg_dist2(x, y, a.start.0, a.start.1, a.end.0, a.end.1) <= thresh,
        Tool::Pen | Tool::Highlight => a.points.windows(2).any(|w| point_seg_dist2(x, y, w[0].0, w[0].1, w[1].0, w[1].1) <= thresh),
        _ => {
            let (l, t, r, b) = annotation_bounds(a);
            x >= l - 6 && x <= r + 6 && y >= t - 6 && y <= b + 6
        }
    }
}

/// Pure-Rust beautify canvas: vertical gradient backdrop, soft drop shadow, rounded corners (`radius`), subtle highlight rim.
pub fn beautify_bgra(bgra: &[u8], w: i32, h: i32, pad: i32, radius: i32, bg_top: u32, bg_bot: u32) -> (Vec<u8>, i32, i32) {
    if w <= 0 || h <= 0 || bgra.len() < (w * h * 4) as usize {
        return (bgra.to_vec(), w.max(0), h.max(0));
    }
    let pad = pad.max(0);
    let ow = w + pad * 2;
    let oh = h + pad * 2;
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    let lerp = |a: u32, b: u32, t: f32| -> u8 { ((a as f32) + ((b as f32) - (a as f32)) * t).round().clamp(0.0, 255.0) as u8 };
    let (tr, tg, tb) = ((bg_top >> 16) & 255, (bg_top >> 8) & 255, bg_top & 255);
    let (br, bgc, bb) = ((bg_bot >> 16) & 255, (bg_bot >> 8) & 255, bg_bot & 255);

    let r_f = (radius.max(0) as f32).min((w.min(h) as f32) * 0.5);
    let shadow_off_y = (pad / 5).max(3) as f32;
    let shadow_spread = (pad as f32 * 0.65).max(8.0);

    for oy in 0..oh {
        let ty = oy as f32 / (oh - 1).max(1) as f32;
        let base_r = lerp(tr, br, ty);
        let base_g = lerp(tg, bgc, ty);
        let base_b = lerp(tb, bb, ty);

        for ox in 0..ow {
            let mut pr = base_r;
            let mut pg = base_g;
            let mut pb = base_b;

            // Soft drop shadow outside/around the rounded card shifted slightly downward
            let sx = ox - pad;
            let sy = oy - pad - shadow_off_y as i32;
            let dx = if sx < 0 { -sx } else if sx >= w { sx - w + 1 } else { 0 };
            let dy = if sy < 0 { -sy } else if sy >= h { sy - h + 1 } else { 0 };
            if dx > 0 || dy > 0 {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if d < shadow_spread {
                    let k = 1.0 - d / shadow_spread;
                    let dark = (0.48 * k * k).clamp(0.0, 0.55);
                    pr = ((pr as f32) * (1.0 - dark)) as u8;
                    pg = ((pg as f32) * (1.0 - dark)) as u8;
                    pb = ((pb as f32) * (1.0 - dark)) as u8;
                }
            }

            // Rounded-corner image interior
            let ix = ox - pad;
            let iy = oy - pad;
            if ix >= 0 && ix < w && iy >= 0 && iy < h {
                let mut inside = true;
                if r_f > 0.5 {
                    let cx = if (ix as f32) < r_f { r_f } else if (ix as f32) > (w as f32 - r_f) { w as f32 - r_f } else { ix as f32 };
                    let cy = if (iy as f32) < r_f { r_f } else if (iy as f32) > (h as f32 - r_f) { h as f32 - r_f } else { iy as f32 };
                    let dist = ((ix as f32 - cx).powi(2) + (iy as f32 - cy).powi(2)).sqrt();
                    inside = dist <= r_f;
                }
                if inside {
                    let src_i = ((iy * w + ix) * 4) as usize;
                    pb = bgra[src_i];
                    pg = bgra[src_i + 1];
                    pr = bgra[src_i + 2];
                }
            }

            let dst_i = ((oy * ow + ox) * 4) as usize;
            out[dst_i] = pb;
            out[dst_i + 1] = pg;
            out[dst_i + 2] = pr;
            out[dst_i + 3] = 255;
        }
    }
    (out, ow, oh)
}

/// Wraps `src` bitmap inside a rounded-corner Beauty Frame with soft padding & gradient backdrop.
pub unsafe fn wrap_beauty_frame(src: HBITMAP, w: i32, h: i32) -> Option<(HBITMAP, i32, i32)> {
    let pad = 28;
    let ow = w + pad * 2;
    let oh = h + pad * 2;
    let sdc = GetDC(null_mut());
    let src_dc = CreateCompatibleDC(sdc);
    let old_src = SelectObject(src_dc, src);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut raw = vec![0u8; (w * h * 4) as usize];
    GetDIBits(src_dc, src, 0, h as u32, raw.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
    SelectObject(src_dc, old_src);
    DeleteDC(src_dc);

    let (framed, _, _) = beautify_bgra(&raw, w, h, pad, 14, 0x002B_324B, 0x0018_1C2B);
    bi.bmiHeader.biWidth = ow;
    bi.bmiHeader.biHeight = -oh;
    let mut bits = null_mut();
    let out = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    ReleaseDC(null_mut(), sdc);
    if out.is_null() || bits.is_null() {
        return None;
    }
    std::ptr::copy_nonoverlapping(framed.as_ptr(), bits as *mut u8, framed.len());
    Some((out, ow, oh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_badges_self_heal_when_middle_badge_deleted() {
        let mut stack = MarkupStack::default();
        for i in 0..3 {
            stack.push(Annotation {
                id: 0,
                tool: Tool::StepBadge,
                color: 0xFF3333,
                stroke: 3.0,
                arrow_style: ArrowStyle::Solid,
                start: (i * 20, 10),
                end: (i * 20, 10),
                points: vec![],
                text: String::new(),
                step_num: 0,
            });
        }
        assert_eq!(stack.items.iter().map(|a| a.step_num).collect::<Vec<_>>(), [1, 2, 3]);
        let second_id = stack.items[1].id;
        assert!(stack.remove_by_id(second_id));
        assert_eq!(stack.items.iter().map(|a| a.step_num).collect::<Vec<_>>(), [1, 2]);
        assert!(stack.undo());
        assert_eq!(stack.items.iter().map(|a| a.step_num).collect::<Vec<_>>(), [1]);
        assert!(stack.redo_last());
        assert_eq!(stack.items.iter().map(|a| a.step_num).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn color_formatter_covers_all_8_formats() {
        let mut names = Vec::new();
        for i in 0..8 {
            let (label, val) = format_color(255, 128, 0, i);
            names.push(label);
            assert!(!val.is_empty());
        }
        assert_eq!(names, ["HEX", "RGB", "CSS", "HSL", "HSV", "CMYK", "0xARGB", "COLORREF"]);
        assert_eq!(format_color(255, 128, 0, 0).1, "#FF8000");
        assert_eq!(format_color(255, 128, 0, 2).1, "rgb(255, 128, 0)");
    }

    #[test]
    fn mosaic_averages_pixels_in_rect() {
        let mut buf = vec![0u8; 4 * 4 * 4];
        // Set top-left 2x2 block: half white, half black -> average ~127
        for y in 0..2 {
            for x in 0..2 {
                let off = (y * 4 + x) * 4;
                let v = if x == 0 { 200 } else { 100 };
                buf[off] = v;
                buf[off + 1] = v;
                buf[off + 2] = v;
                buf[off + 3] = 255;
            }
        }
        apply_mosaic_bgra(&mut buf, 4, 4, RECT { left: 0, top: 0, right: 2, bottom: 2 }, 4);
        assert_eq!(buf[0], 150);
        assert_eq!(buf[4], 150);
    }

    #[test]
    fn hit_test_picks_topmost_and_arrow_segment() {
        let mut stack = MarkupStack::default();
        stack.push(Annotation {
            id: 0, tool: Tool::Rect, color: 0, stroke: 2.0, arrow_style: ArrowStyle::Solid,
            start: (10, 10), end: (60, 60), points: vec![], text: String::new(), step_num: 0,
        });
        stack.push(Annotation {
            id: 0, tool: Tool::Arrow, color: 0, stroke: 3.0, arrow_style: ArrowStyle::Solid,
            start: (20, 20), end: (100, 100), points: vec![], text: String::new(), step_num: 0,
        });
        assert_eq!(stack.hit_test(40, 40), Some(2));
        assert_eq!(stack.hit_test(12, 50), Some(1));
        assert_eq!(stack.hit_test(200, 200), None);
    }

    #[test]
    fn beautify_bgra_adds_padding_gradient_and_rounded_corners() {
        let raw = vec![0xAAu8; 40 * 30 * 4];
        let (out, ow, oh) = beautify_bgra(&raw, 40, 30, 10, 8, 0x0030_4050, 0x0010_2030);
        assert_eq!((ow, oh), (60, 50));
        assert_eq!(out.len(), (60 * 50 * 4) as usize);
        // Top-left outer canvas pixel is gradient top, not raw interior 0xAA
        assert_ne!(out[0], 0xAA);
        // Center pixel comes from interior
        let mid = ((25 * 60 + 30) * 4) as usize;
        assert_eq!(out[mid], 0xAA);
    }
}
