//! Shared Aurora gradient backdrop generator and colour conversion helpers used by Settings and themed dialogs.
use super::rgb;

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

/// Converts a GDI COLORREF (`0x00BBGGRR`) to a 32-bit DIB pixel (`0x00RRGGBB`).
pub fn colorref_to_rgb(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// Converts a GDI COLORREF and `0.0..=1.0` opacity to a GDI+ ARGB colour (`0xAARRGGBB`).
pub fn argb(color: u32, a: f32) -> u32 {
    ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24 | colorref_to_rgb(color)
}

/// Converts a GDI COLORREF and `u8` alpha to a GDI+ ARGB colour (`0xAARRGGBB`).
pub fn argb_u8(color: u32, a: u8) -> u32 {
    (a as u32) << 24 | colorref_to_rgb(color)
}

/// Builds an Aurora backdrop as `0x00RRGGBB` pixels using a coarse grid with Bayer dithering to avoid banding.
pub fn aurora_pixels(w: usize, h: usize, base: u32, strength: f32, tint: Option<[u32; 3]>) -> Vec<u32> {
    let ch = |c: u32| [(c & 255) as f32, ((c >> 8) & 255) as f32, ((c >> 16) & 255) as f32];
    let (gw, gh) = (w / CELL + 2, h / CELL + 2);
    let mut grid = vec![[0f32; 3]; gw * gh];
    let (wf, hf) = (w.max(1) as f32, h.max(1) as f32);
    for gy in 0..gh {
        for gx in 0..gw {
            let (x, y) = ((gx * CELL) as f32 / wf, (gy * CELL) as f32 / hf);
            let mut c = ch(base);
            for (i, g) in GLOWS.iter().enumerate() {
                let color = tint.map_or(g.color, |t| t[i % 3]);
                let (dx, dy) = (x - g.at.0, y - g.at.1);
                let (s, k) = g.tilt.sin_cos();
                let (u, v) = ((dx * k + dy * s) / g.r.0, (dy * k - dx * s) / g.r.1);
                let a = g.a * strength * (-(u * u + v * v)).exp();
                for (c, t) in c.iter_mut().zip(ch(color)) {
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
            let c = |i: usize| (a[i] + (b[i] - a[i]) * fx + d).clamp(0.0, 255.0) as u32;
            out.push(c(0) << 16 | c(1) << 8 | c(2));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_helpers_and_aurora_pixels_work() {
        assert_eq!(colorref_to_rgb(rgb(1, 2, 3)), 0x0001_0203);
        assert_eq!(argb(rgb(1, 2, 3), 1.0), 0xFF01_0203);
        assert_eq!(argb(rgb(1, 2, 3), 0.0), 0x0001_0203);
        assert_eq!(argb_u8(rgb(1, 2, 3), 0x80), 0x8001_0203);
        let px = aurora_pixels(120, 80, rgb(34, 40, 58), 1.0, Some([rgb(20, 214, 190), rgb(36, 132, 224), rgb(110, 232, 170)]));
        assert_eq!(px.len(), 120 * 80);
        assert!(px.iter().any(|&p| p != colorref_to_rgb(rgb(34, 40, 58))));
    }
}
