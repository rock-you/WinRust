//! Oxid dock notification bell width and badge capsule geometry.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct BellLayout {
    /// Total width of the bell cell in px.
    pub(crate) w: i32,
    /// Width of the glyph sub-cell starting at `b.left` in px.
    pub(crate) glyph_w: i32,
    /// Badge capsule `[x_offset_from_b_left, width, height]` in px (zero when `count == 0`).
    pub(crate) badge: [i32; 3],
}

pub(crate) fn badge_label(count: usize) -> String {
    if count > 9 { "9+".to_string() } else { count.to_string() }
}

/// Capsule `[x_offset, width, height]` for a notification count next to a bell glyph of `glyph_box` px
/// centred inside `glyph_w` px, scaled by `u = side().1 * scale`.
pub(crate) fn badge_rect(u: f32, text_w: i32, text_h: i32, glyph_box: i32, glyph_w: i32) -> [i32; 3] {
    let gbox = glyph_box.max(1);
    let ph = ((16.5 * u).round() as i32).max(text_h + (2.0 * u).round().max(1.0) as i32);
    let pad = (6.0 * u).round().max(4.0) as i32;
    let pw = (text_w + pad).max(ph);
    let px = glyph_w / 2 + (gbox + 1) / 2;
    [px, pw, ph]
}

/// Pure bell cell geometry for dock side scale `u`, notification `count`, measured badge text size, and glyph box.
pub(crate) fn bell_layout_for(u: f32, count: usize, text_w: i32, text_h: i32, glyph_box: i32) -> BellLayout {
    let gbox = glyph_box.max((16.0 * u).round().max(1.0) as i32);
    let pad = (8.0 * u).round().max(2.0) as i32;
    if count == 0 {
        let w = (gbox + pad * 2).max((32.0 * u).round() as i32);
        return BellLayout { w, glyph_w: w, badge: [0, 0, 0] };
    }
    let glyph_w = gbox + pad * 2;
    let badge = badge_rect(u, text_w, text_h, gbox, glyph_w);
    let tail = (pad / 2).max(2);
    BellLayout { w: badge[0] + badge[1] + tail, glyph_w, badge }
}

thread_local! {
    static BELL_CACHE: Cell<(u64, BellLayout)> = const { Cell::new((0, BellLayout { w: 0, glyph_w: 0, badge: [0; 3] })) };
}

/// Measured bell layout for the active dock height, DPI scale, fonts, and notification count.
pub(crate) fn bell_layout() -> BellLayout {
    let count = NOTES.get();
    let u = side().1 * crate::SCALE.get();
    let [_, f_small, f_glyph, _] = unsafe { bar_fonts() };
    let key = crate::FONTS.get()[0].1 ^ key_of((u.to_bits(), count)) | 1;
    let (k, cached) = BELL_CACHE.get();
    if k == key {
        return cached;
    }
    let bl = unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let gbox = text_size(dc, f_glyph, "\u{EA8F}").0;
        let (tw, th) = if count > 0 { text_size(dc, f_small, &badge_label(count)) } else { (0, 0) };
        DeleteDC(dc);
        bell_layout_for(u, count, tw, th, gbox)
    };
    BELL_CACHE.set((key, bl));
    bl
}

/// The notification bell's width: wider when it shows a number (0 when it is switched off).
pub(crate) fn bell_w() -> i32 {
    if !i18n::style::glass_cfg().bell { 0 } else { bell_layout().w }
}

/// The bell's left edge: it stands left of the clock.
pub(crate) fn bell_x(l: &Layout) -> i32 {
    l.clock.0 - group_gap() - bell_w()
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::style::{DOCK_HEIGHTS, dock_side};

    #[test]
    fn bell_badge_scales_cleanly_across_dock_sizes_and_dpi() {
        for &dpi in &[1.0f32, 1.5] {
            let mut prev_w = 0;
            let mut prev_pw = 0;
            let mut prev_ph = 0;
            for &dock in &DOCK_HEIGHTS {
                let (kt, kg) = dock_side(dock as f32);
                let u = kg * dpi;
                let gbox = (16.0 * u).round() as i32;
                let text_h = (12.0 * kt * dpi).round() as i32;
                let w1 = (7.0 * kt * dpi).round() as i32;
                let w9p = (15.0 * kt * dpi).round() as i32;

                let empty = bell_layout_for(u, 0, 0, 0, gbox);
                assert!(empty.w > 0 && empty.glyph_w == empty.w && empty.badge == [0; 3]);

                let one = bell_layout_for(u, 1, w1, text_h, gbox);
                let many = bell_layout_for(u, 10, w9p, text_h, gbox);
                for (bl, tw) in [(one, w1), (many, w9p)] {
                    let [px, pw, ph] = bl.badge;
                    assert!(pw >= tw + 4, "dock={dock} dpi={dpi}: badge too narrow ({pw} vs {tw})");
                    assert!(pw >= ph, "dock={dock} dpi={dpi}: capsule narrower than circle");
                    assert!(ph >= text_h, "dock={dock} dpi={dpi}: capsule shorter than text");
                    assert!(px >= bl.glyph_w / 2 + gbox / 2, "dock={dock} dpi={dpi}: badge overlaps bell");
                    assert!(px + pw <= bl.w, "dock={dock} dpi={dpi}: badge overflows cell");
                }
                assert!(many.badge[1] >= one.badge[1] && many.w >= one.w);
                assert!(many.w >= prev_w && many.badge[1] >= prev_pw && many.badge[2] >= prev_ph);
                (prev_w, prev_pw, prev_ph) = (many.w, many.badge[1], many.badge[2]);
            }
        }
        assert_eq!(badge_label(1), "1");
        assert_eq!(badge_label(9), "9");
        assert_eq!(badge_label(10), "9+");
    }
}
