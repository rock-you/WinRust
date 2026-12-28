//! Turned one-line clock for a narrow Left/Right side bar (#3341).

use super::*;
use super::side_clock::{cached_font, font_key, vert_clock_height, FontKey, MIN_LOGICAL_PX};

thread_local! {
    static ROT_FONTS: RefCell<Vec<((FontKey, i32, i32), HFONT)>> = const { RefCell::new(Vec::new()) };
    static MEASURE_DC: RefCell<HDC> = const { RefCell::new(null_mut()) };
    static ROT_H: RefCell<Option<((String, u32, u32, &'static str, &'static str), i32)>> = const { RefCell::new(None) };
}

/// Largest font in `[min_px, base_px]` whose measured width fits `avail_h` and height fits `avail_w`: the one-line
/// side clock is rotated, so the text's width runs along the bar and its height across it.
/// Returns `(font px, text width, text height)`; `None` when even the minimum does not fit.
pub(crate) fn fit_rot_px(base_px: i32, min_px: i32, avail_w: i32, avail_h: i32, mut measure: impl FnMut(i32) -> (i32, i32)) -> Option<(i32, i32, i32)> {
    let base_px = base_px.max(1);
    let min_px = min_px.clamp(1, base_px);
    if avail_w <= 0 || avail_h <= 0 {
        return None;
    }
    let (w, h) = measure(base_px);
    if w <= avail_h && h <= avail_w {
        return Some((base_px, w, h));
    }
    if min_px == base_px {
        return None;
    }
    let (mut lo, mut hi, mut best) = (min_px, base_px - 1, None);
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let (w, h) = measure(mid);
        if w <= avail_h && h <= avail_w {
            best = Some((mid, w, h));
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    best
}

/// The one-line text ("08:12  26/12/2026") shown by a narrow side bar. Empty when the setting is off.
unsafe fn rot_line() -> String {
    if !settings::clock_format::one_line() || side_titles() {
        return String::new();
    }
    clock_texts_on(true).0
}

/// Height the rotated one-line clock needs: its horizontal text width plus air for the turned glyph body.
pub(super) unsafe fn rot_clock_h() -> i32 {
    let line = rot_line();
    if line.is_empty() {
        return sc(vert_clock_height(false, 100));
    }
    let key = (line.clone(), SCALE.get().to_bits(), opt(Opt::FontPct), style().name(), ui_face());
    if let Some(h) = ROT_H.with_borrow(|r| r.as_ref().filter(|(k, _)| *k == key).map(|(_, h)| *h)) {
        return h;
    }
    let dc = measure_dc();
    let [.., f_bold] = bar_fonts();
    let (w, _) = text_size(dc, f_bold, &line);
    let h = w + sc(10);
    ROT_H.with_borrow_mut(|r| *r = Some((key, h)));
    h
}

/// A DC for measuring the clock text; kept for the process (the side bar asks often).
unsafe fn measure_dc() -> HDC {
    let dc = MEASURE_DC.with_borrow(|d| *d);
    if !dc.is_null() {
        return dc;
    }
    let dc = CreateCompatibleDC(null_mut());
    MEASURE_DC.with_borrow_mut(|d| *d = dc);
    dc
}

unsafe fn rotated_font(base_font: HFONT, base_key: FontKey, px: i32, angle: i32) -> HFONT {
    let key = (base_key, px, angle);
    ROT_FONTS.with_borrow_mut(|pool| {
        if let Some(&(_, f)) = pool.iter().find(|&&(k, _)| k == key) {
            return f;
        }
        let f = CreateFontW(-px.max(1), 0, angle, angle, key.0.1, key.0.2 as u32, 0, 0, 1, 0, 0, 5, 0, key.0.3.as_ptr());
        if f.is_null() {
            return base_font;
        }
        if pool.len() >= 32 {
            let (_, old) = pool.remove(0);
            if !old.is_null() {
                DeleteObject(old);
            }
        }
        pool.push((key, f));
        f
    })
}

/// Draws the single-line side clock turned along the bar: right bar reads top to bottom, left bar bottom to top.
pub(super) unsafe fn paint_rot_clock(dc: HDC, cb: RECT, f_bold: HFONT) {
    let line = rot_line();
    if line.is_empty() {
        return;
    }
    let avail_w = (cb.right - cb.left).max(1);
    let avail_h = (cb.bottom - cb.top).max(1);
    let Some(base_key) = font_key(f_bold) else { return };
    let base_px = base_key.0.max(1);
    let min_px = sc(MIN_LOGICAL_PX).max(7).min(base_px);
    let Some((px, w, _)) = fit_rot_px(base_px, min_px, avail_w.saturating_sub(sc(2)), avail_h, |px| {
        text_size(dc, cached_font(f_bold, base_key, px), &line)
    }) else {
        return;
    };
    // Left bar: read from the bottom up. Right bar: read from the top down.
    let left = i18n::style::side() == i18n::style::Side::Left;
    let angle = if left { 900 } else { 2700 };
    let font = rotated_font(f_bold, base_key, px, angle);
    if font.is_null() {
        return;
    }
    let prev = GetCurrentObject(dc, OBJ_FONT as u32);
    SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, pal().text);
    let x = if left { cb.right - sc(1) } else { cb.left + sc(1) };
    let y = if left { cb.top + (avail_h + w) / 2 } else { cb.top + (avail_h - w) / 2 };
    let wide: Vec<u16> = line.encode_utf16().collect();
    TextOutW(dc, x, y, wide.as_ptr(), wide.len() as i32);
    SelectObject(dc, prev);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_fit_uses_text_width_along_the_bar_and_height_across_it() {
        // 10 chars at 0.5*px wide, 1.2*px high
        let m = |px: i32| (10 * px / 2, 12 * px / 10);
        assert_eq!(fit_rot_px(20, 8, 20, 100, m), Some((17, 85, 20)), "base is too tall and steps down");
        assert_eq!(fit_rot_px(20, 8, 10, 100, m), Some((9, 45, 10)), "height across the bar limits the size");
        assert_eq!(fit_rot_px(20, 8, 20, 60, m), Some((12, 60, 14)), "width is bounded by the clock's height");
        assert_eq!(fit_rot_px(20, 8, 7, 100, m), None, "nothing legible fits an ultra-narrow bar");
    }
}
