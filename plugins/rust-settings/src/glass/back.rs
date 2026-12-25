//! The picture behind everything: the aurora or the style's own background, the sidebar and the header line. Drawn once per
//! size and style, then only copied; what is drawn on it can fade back into it.

use super::*;

/// A soft spot of light: centre and radii as a share of the window, its tilt in radians, colour and strength.
struct Glow {
    at: (f32, f32),
    r: (f32, f32),
    tilt: f32,
    color: u32,
    a: f32,
}

const GLOWS: [Glow; 6] = [
    Glow { at: (0.90, 0.16), r: (0.34, 0.26), tilt: -0.5, color: rgb(86, 186, 172), a: 0.50 },
    Glow { at: (0.72, 0.84), r: (0.42, 0.16), tilt: -0.45, color: rgb(66, 158, 168), a: 0.42 },
    Glow { at: (0.40, 0.56), r: (0.30, 0.22), tilt: -0.6, color: rgb(98, 140, 226), a: 0.46 },
    Glow { at: (0.10, 0.82), r: (0.26, 0.24), tilt: 0.0, color: rgb(128, 96, 196), a: 0.34 },
    Glow { at: (0.14, 0.12), r: (0.26, 0.26), tilt: 0.0, color: rgb(122, 124, 190), a: 0.30 },
    Glow { at: (1.02, 0.98), r: (0.30, 0.30), tilt: 0.0, color: rgb(64, 96, 176), a: 0.28 },
];

const CELL: usize = 16;

/// The aurora as 0x00RRGGBB pixels. The glows are computed on a coarse grid and blended between its points, with a dither
/// of under one step so that the long dark gradients show no bands.
fn aurora(w: usize, h: usize, base: u32, strength: f32) -> Vec<u32> {
    let ch = |c: u32| [(c & 255) as f32, (c >> 8 & 255) as f32, (c >> 16 & 255) as f32];
    let (gw, gh) = (w / CELL + 2, h / CELL + 2);
    let mut grid = vec![[0f32; 3]; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            let (x, y) = ((gx * CELL) as f32 / w as f32, (gy * CELL) as f32 / h as f32);
            let mut c = ch(base);
            for g in &GLOWS {
                let (dx, dy) = (x - g.at.0, y - g.at.1);
                let (s, k) = g.tilt.sin_cos();
                let (u, v) = ((dx * k + dy * s) / g.r.0, (dy * k - dx * s) / g.r.1);
                let a = g.a * strength * (-(u * u + v * v)).exp();
                for (c, t) in c.iter_mut().zip(ch(g.color)) {
                    *c += (t - *c) * a;
                }
            }
            grid[gy * gw + gx] = c;
        }
    }
    const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
    let mut out = Vec::with_capacity(w * h);
    let mut line = vec![[0f32; 3]; gw];
    for y in 0..h {
        let (gy, fy) = (y / CELL, (y % CELL) as f32 / CELL as f32);
        for (gx, l) in line.iter_mut().enumerate() {
            let (a, b) = (grid[gy * gw + gx], grid[(gy + 1) * gw + gx]);
            *l = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * fy);
        }
        for x in 0..w {
            let (a, b, fx) = (line[x / CELL], line[x / CELL + 1], (x % CELL) as f32 / CELL as f32);
            let d = BAYER[(y & 3) * 4 + (x & 3)] / 16.0;
            let c = |i: usize| (a[i] + (b[i] - a[i]) * fx + d) as u32;
            out.push(c(0) << 16 | c(1) << 8 | c(2));
        }
    }
    out
}

type Key = (i32, i32, i32, u32, u32, Style);

struct Back {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    key: Key,
}

impl Drop for Back {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp as _);
            DeleteDC(self.dc);
        }
    }
}

thread_local! { static BACK: RefCell<Option<Back>> = const { RefCell::new(None) } }

/// Copies the picture behind everything (background, sidebar, header line) to `mem`, drawing it first when the window's
/// size or the style changed.
pub(crate) unsafe fn backdrop(mem: HDC, cw: i32, ch: i32, t: &Theme, dpi: i32) {
    let key = (cw, ch, dpi, t.bg, t.fg, style::style());
    BACK.with_borrow_mut(|b| unsafe {
        if b.as_ref().is_none_or(|b| b.key != key) {
            *b = None;
            *b = draw_back(mem, key, t);
        }
        match b {
            Some(b) => _ = BitBlt(mem, 0, 0, cw, ch, b.dc, 0, 0, SRCCOPY),
            None => shape(mem, RECT { left: 0, top: 0, right: cw, bottom: ch }, t.bg, 0),
        }
    });
}

unsafe fn draw_back(like: HDC, key: Key, t: &Theme) -> Option<Back> {
    let (cw, ch, dpi, ..) = key;
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let p = |v: i32| v * dpi / 96;
    unsafe {
        let (bmp, bits) = dib(like, cw, ch)?;
        let dc = CreateCompatibleDC(like);
        let back = Back { dc, bmp, old: SelectObject(dc, bmp as _), key };
        let all = RECT { left: 0, top: 0, right: cw, bottom: ch };
        if t.glass {
            let px = aurora(cw as usize, ch as usize, t.bg, if t.light { 0.45 } else { 1.0 });
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits, px.len());
        } else {
            shape(dc, all, t.bg, 0);
            let saved = SaveDC(dc);
            IntersectClipRect(dc, p(SIDE), 0, cw, ch);
            style::backdrop(dc, RECT { left: p(SIDE), ..all }, dpi as f32 / 96.0); // the names in the sidebar stay on a plain colour
            RestoreDC(dc, saved);
        }
        let side = p(SIDE);
        with_canvas(dc, |g| {
            let line = if t.light { 0.10 } else { 0.13 };
            fill_rounded_on(g, RECT { right: side, ..all }, if t.light { WHITE } else { t.fg }, if t.light { 0.30 } else { 0.055 }, 0);
            fill_rounded_on(g, RECT { left: side, right: side + 1, ..all }, t.fg, line, 0);
            fill_rounded_on(g, RECT { left: side + 1, top: p(HEAD) - 1, right: cw, bottom: p(HEAD) }, t.fg, line, 0);
        });
        GdiFlush(); // the pixels are read back by the copies below
        Some(back)
    }
}

/// Fades what is drawn in `r` back into the picture behind it: `a` 0 leaves it alone, 1 hides it.
pub(crate) unsafe fn fade(mem: HDC, r: RECT, a: f32) {
    let alpha = (a.clamp(0.0, 1.0) * 255.0) as u8;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if alpha == 0 || w <= 0 || h <= 0 {
        return;
    }
    BACK.with_borrow(|b| {
        if let Some(b) = b {
            let f = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: 0 };
            unsafe { GdiAlphaBlend(mem, r.left, r.top, w, h, b.dc, r.left, r.top, w, h, f) };
        }
    });
}

/// A 32-bit picture in memory (top row first) and its pixels.
pub(crate) unsafe fn dib(like: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u32)> {
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(like, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        (!bmp.is_null()).then_some((bmp, bits as *mut u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aurora_fills_the_window_smoothly() {
        for (w, h) in [(1, 1), (16, 16), (333, 17), (1020, 700), (1515, 1080)] {
            let px = aurora(w, h, rgb(40, 48, 68), 1.0);
            assert_eq!(px.len(), w * h);
            if w < 1000 {
                continue; // squeezed into a few pixels the light itself is steep
            }
            // neighbours differ by the dither and one step at most: no seams at the grid's cells
            for row in px.chunks(w) {
                for c in row.windows(2) {
                    for s in [0, 8, 16] {
                        assert!((c[0] >> s & 255).abs_diff(c[1] >> s & 255) <= 2);
                    }
                }
            }
        }
    }
}
