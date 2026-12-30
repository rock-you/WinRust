//! Shared system-tray status icon grid: consistent icon size, slot width, spacing,
//! DPI-only glyph sizing, ink-bound fitting, and vertical centering across themes.

use super::*;

mod glyph;
mod paint;

pub(crate) use glyph::{ink_glyph, ink_text, invalidate, metrics};
pub(crate) use paint::{paint_system_h, paint_system_v};

pub(crate) const SYS_LANG_FULL: i32 = 42;
pub(crate) const SYS_END_PAD: i32 = 2;
pub(crate) const VERT_BAT_PCT_H: i32 = 18;

/// Logical-pixel grid shared by layout, hit-testing, tooltips, and painting for the system status group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Grid {
    /// Base visual icon size in logical px (`16..=22`), driven by DPI and `TrayIconPx` only.
    pub icon: i32,
    /// Shared slot width for every single-glyph status icon (`icon + 8`).
    pub slot: i32,
    /// Gap between a battery/device icon slot and its percentage label.
    pub gap: i32,
    /// Logical width reserved for a percentage label (`>= 20`, follows text scale `FontPct`).
    pub pct: i32,
    /// Language indicator slot: shares `slot` for single-character CJK labels, else `SYS_LANG_FULL`.
    pub lang: i32,
    /// Network status slot.
    pub wifi: i32,
    /// Volume status slot.
    pub vol: i32,
    /// PC battery slot (glyph + gap + pct horizontally; glyph + pct height vertically).
    pub bat: i32,
    /// Connected device battery slot (glyph + gap + pct).
    pub dev: i32,
    /// Trailing padding inside the status hover pill.
    pub end: i32,
}

impl Grid {
    pub(crate) fn new(icon: i32, pct: i32, label: &str, vertical: bool, show_pct: bool) -> Self {
        let icon = icon.clamp(16, 22);
        let slot = icon + 8;
        let gap = 4;
        let pct = pct.max(20);
        let lang = if !vertical && label.chars().count() == 1 { slot } else { SYS_LANG_FULL };
        let bat = if !show_pct { slot } else if vertical { slot + VERT_BAT_PCT_H } else { slot + gap + pct };
        let dev = slot + gap + pct;
        Self { icon, slot, gap, pct, lang, wifi: slot, vol: slot, bat, dev, end: SYS_END_PAD }
    }

    /// Logical `(width, height)` box into which every status glyph's ink bounds are uniformly fitted.
    pub(crate) fn glyph_box(self) -> (i32, i32) {
        (self.icon + 4, (self.icon * 11 / 16).max(11))
    }

    /// Total logical length of the system status group for the visible items.
    pub(crate) fn sys_logical_width(
        self,
        has_lang: bool,
        has_net: bool,
        has_vol: bool,
        has_bat: bool,
        dev_count: usize,
        vertical: bool,
    ) -> i32 {
        let lw = if has_lang { self.lang } else { 0 };
        let nw = if has_net { self.wifi } else { 0 };
        let vw = if has_vol { self.vol } else { 0 };
        let bw = if has_bat { self.bat } else { 0 };
        let dw = if vertical { 0 } else { self.dev * dev_count as i32 };
        let pill = nw + vw + bw + dw;
        lw + if pill > 0 { pill + self.end } else { 0 }
    }
}

/// Active for every WinRust theme except the Oxid dock (which keeps `mac::status()`).
pub(crate) fn active() -> bool {
    !mac_dock()
}

/// Converts a logical icon dimension to physical pixels using DPI scale only (never text `FontPct`).
pub(crate) fn glyph_px_for_dpi(scale: f32, logical: i32) -> i32 {
    ((logical as f32 * scale).round() as i32).max(1)
}

/// Vertical offset that centers visible text ink (cap height to baseline) instead of the font's full line box.
pub(crate) fn ink_text_dy(descent: i32, internal_leading: i32) -> i32 {
    (descent - internal_leading) / 2
}

/// System status glyph and optional accent override for the current network link.
pub(crate) fn net_glyph(link: Link) -> (&'static str, Option<u32>) {
    match link {
        Link::Wifi(q) => match arcs_lit(q) {
            1 => ("\u{E872}", None),
            2 => ("\u{E873}", None),
            _ => ("\u{E701}", None),
        },
        Link::NoInternet(_) => ("\u{E871}", Some(WARN)),
        Link::Cable => ("\u{E839}", None),
        Link::Offline => ("\u{F384}", Some(BAD)),
    }
}

/// System status glyph for volume level and mute state.
pub(crate) fn vol_glyph(vol: i32, muted: bool) -> &'static str {
    if muted || vol == 0 {
        "\u{E74F}"
    } else if vol < 34 {
        "\u{E993}"
    } else if vol < 67 {
        "\u{E994}"
    } else {
        "\u{E995}"
    }
}

/// System status glyph for battery charge percentage and AC power state (Segoe Fluent Icons / MDL2).
pub(crate) fn bat_glyph(pct: i32, ac: bool) -> &'static str {
    const DISCHARGE: [&str; 11] = [
        "\u{E850}", "\u{E851}", "\u{E852}", "\u{E853}", "\u{E854}", "\u{E855}",
        "\u{E856}", "\u{E857}", "\u{E858}", "\u{E859}", "\u{E83F}",
    ];
    const CHARGE: [&str; 11] = [
        "\u{E85A}", "\u{E85B}", "\u{E85C}", "\u{E85D}", "\u{E85E}", "\u{E85F}",
        "\u{E860}", "\u{E861}", "\u{E862}", "\u{E862}", "\u{EA93}",
    ];
    let step = ((pct.clamp(0, 100) + 5) / 10).min(10) as usize;
    if ac { CHARGE[step] } else { DISCHARGE[step] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_unifies_slots_clamps_icon_and_compacts_single_cjk_label() {
        let g = Grid::new(16, 30, "ENG", false, true);
        assert_eq!((g.icon, g.slot, g.gap, g.pct), (16, 24, 4, 30));
        assert_eq!((g.wifi, g.vol), (24, 24));
        assert_eq!(g.lang, SYS_LANG_FULL);
        assert_eq!(g.bat, 24 + 4 + 30);
        assert_eq!(g.dev, g.bat);
        assert_eq!(g.glyph_box(), (20, 11));

        // Single-character IME mode markers ("中" / "英" / "あ" / "ア" / "ｱ" / "A") share the uniform icon slot horizontally.
        for mark in ["中", "英", "あ", "ア", "ｱ", "A"] {
            let cjk = Grid::new(16, 30, mark, false, true);
            assert_eq!(cjk.lang, cjk.slot);
        }
        let cjk_v = Grid::new(16, 30, "中", true, true);
        assert_eq!(cjk_v.lang, SYS_LANG_FULL);
        assert_eq!(cjk_v.bat, cjk_v.slot + VERT_BAT_PCT_H);

        // Icon size clamps to 16..=22 and pct floors at 20.
        let lo = Grid::new(8, 10, "ENG", false, true);
        assert_eq!((lo.icon, lo.slot, lo.pct), (16, 24, 20));
        let hi = Grid::new(32, 48, "ENG", false, true);
        assert_eq!((hi.icon, hi.slot, hi.pct), (22, 30, 48));
        assert_eq!(hi.glyph_box(), (26, 15));

        // Hiding the PC battery percentage collapses the battery slot to the icon slot on both orientations.
        let no_pct_h = Grid::new(16, 30, "ENG", false, false);
        assert_eq!(no_pct_h.bat, no_pct_h.slot);
        assert_eq!(no_pct_h.dev, no_pct_h.slot + no_pct_h.gap + no_pct_h.pct);
        let no_pct_v = Grid::new(16, 30, "ENG", true, false);
        assert_eq!(no_pct_v.bat, no_pct_v.slot);
    }

    #[test]
    fn glyph_box_depends_only_on_dpi_never_text_scale() {
        // Increasing pct (text scale FontPct) widens percentage slots without altering icon/glyph_box.
        let small_text = Grid::new(16, 28, "ENG", false, true);
        let large_text = Grid::new(16, 46, "ENG", false, true);
        assert_eq!(small_text.icon, large_text.icon);
        assert_eq!(small_text.slot, large_text.slot);
        assert_eq!(small_text.glyph_box(), large_text.glyph_box());
        assert!(large_text.bat > small_text.bat);

        let (bw, bh) = small_text.glyph_box();
        assert_eq!((glyph_px_for_dpi(1.0, bw), glyph_px_for_dpi(1.0, bh)), (20, 11));
        assert_eq!((glyph_px_for_dpi(1.5, bw), glyph_px_for_dpi(1.5, bh)), (30, 17));
        assert_eq!((glyph_px_for_dpi(2.0, bw), glyph_px_for_dpi(2.0, bh)), (40, 22));
    }

    #[test]
    fn fit_optical_rect_aligns_asymmetric_glyph_bodies_and_clamps_safely() {
        // 250% DPI cell centered at y = 64 (height 80), target glyph box (50, 28).
        let cell = RECT { left: 100, top: 24, right: 160, bottom: 104 };
        // Symmetric discharging battery (64x32, optical axis at y=16).
        let dis = glyph::fit_optical_rect(cell, 64, 32, 16.0, 50, 28).unwrap();
        assert_eq!((dis.right - dis.left, dis.bottom - dis.top), (50, 25));
        assert!((dis.top + dis.bottom - (cell.top + cell.bottom)).abs() <= 1, "dis=({}, {}, {}, {})", dis.left, dis.top, dis.right, dis.bottom);

        // Charging battery with top-protruding bolt (64x44, body occupies y=12..44 so optical axis is y=28).
        let chg = glyph::fit_optical_rect(cell, 64, 44, 28.0, 50, 28).unwrap();
        assert_eq!(chg.right - chg.left, dis.right - dis.left);
        // Bottom edge of the battery body matches discharging within 1 px (not pushed down by bolt).
        assert!((chg.bottom - dis.bottom).abs() <= 1, "chg=({}, {}, {}, {}) dis=({}, {}, {}, {})", chg.left, chg.top, chg.right, chg.bottom, dis.left, dis.top, dis.right, dis.bottom);
        // Optical axis in destination pixels lands on cell vertical center (64.0).
        let chg_axis = chg.top as f32 + 28.0 * ((chg.bottom - chg.top) as f32 / 44.0);
        assert!((chg_axis - 64.0).abs() <= 0.6, "chg_axis={chg_axis}");

        // Out-of-band partial fragment (e.g. 1-bar Wi-Fi dot below em center) falls back to geometric centering.
        let frag = glyph::fit_optical_rect(cell, 16, 16, -8.0, 50, 28).unwrap();
        assert_eq!(frag.top + frag.bottom, cell.top + cell.bottom);

        // Tight cell clamps destination inside cell bounds without overflow.
        let tight = RECT { left: 0, top: 0, right: 20, bottom: 12 };
        let clamped = glyph::fit_optical_rect(tight, 64, 44, 28.0, 50, 28).unwrap();
        assert!(clamped.left >= tight.left && clamped.right <= tight.right);
        assert!(clamped.top >= tight.top && clamped.bottom <= tight.bottom);

        // Degenerate dimensions return None.
        assert!(glyph::fit_optical_rect(cell, 0, 32, 16.0, 50, 28).is_none());
        assert!(glyph::fit_optical_rect(cell, 32, 32, 16.0, 0, 28).is_none());
        assert_eq!(ink_text_dy(4, 2), 1);
    }

    #[test]
    fn status_glyph_selectors_cover_all_states_and_have_valid_ink_masks() {
        assert_eq!(net_glyph(Link::Wifi(10)), ("\u{E872}", None));
        assert_eq!(net_glyph(Link::Wifi(50)), ("\u{E873}", None));
        assert_eq!(net_glyph(Link::Wifi(90)), ("\u{E701}", None));
        assert_eq!(net_glyph(Link::NoInternet(80)), ("\u{E871}", Some(WARN)));
        assert_eq!(net_glyph(Link::Cable), ("\u{E839}", None));
        assert_eq!(net_glyph(Link::Offline), ("\u{F384}", Some(BAD)));

        assert_eq!(vol_glyph(50, true), "\u{E74F}");
        assert_eq!(vol_glyph(0, false), "\u{E74F}");
        assert_eq!(vol_glyph(20, false), "\u{E993}");
        assert_eq!(vol_glyph(50, false), "\u{E994}");
        assert_eq!(vol_glyph(80, false), "\u{E995}");

        assert_eq!(bat_glyph(0, false), "\u{E850}");
        assert_eq!(bat_glyph(50, false), "\u{E855}");
        assert_eq!(bat_glyph(100, false), "\u{E83F}");
        assert_eq!(bat_glyph(0, true), "\u{E85A}");
        assert_eq!(bat_glyph(74, true), "\u{E861}");
        assert_eq!(bat_glyph(84, true), "\u{E862}");
        assert_eq!(bat_glyph(85, true), "\u{E862}");
        assert_eq!(bat_glyph(94, true), "\u{E862}");
        assert_eq!(bat_glyph(95, true), "\u{EA93}");
        assert_eq!(bat_glyph(100, true), "\u{EA93}");

        // Verify Windows icon font produces real ink masks and valid optical rects for every status glyph.
        let cell = RECT { left: 0, top: 24, right: 60, bottom: 104 };
        for g in ["\u{E872}", "\u{E873}", "\u{E701}", "\u{E871}", "\u{E839}", "\u{F384}",
                  "\u{E74F}", "\u{E993}", "\u{E994}", "\u{E995}", "\u{E850}", "\u{E83F}", "\u{E85A}", "\u{EA93}"] {
            let ch = g.chars().next().unwrap();
            let face = winrust_common::style::icon_face_for(ch);
            let mask = glyph::measure_mask(face, ch)
                .unwrap_or_else(|| panic!("expected ink mask for U+{:04X} in {face}", ch as u32));
            let dst = glyph::fit_optical_rect(cell, mask.w, mask.h, mask.em_center_y, 50, 28).unwrap();
            assert!(dst.top >= cell.top && dst.bottom <= cell.bottom, "U+{:04X} out of cell: ({}, {}, {}, {})", ch as u32, dst.left, dst.top, dst.right, dst.bottom);
        }
    }
}
