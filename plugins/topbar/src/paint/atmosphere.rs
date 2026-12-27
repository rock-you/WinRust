//! Atmosphere is opt-in. Preserve native bar opacity, icon metrics, motion timing
//! and the other shell styles (including Liquid Glass's own compositor).
use super::*;
use winrust_common::style::atmos;

pub(super) fn texture_key() -> Option<u16> {
    atmos::current().map(|_| atmos::config().grain)
}

fn transparency() -> u8 {
    if atmos::current().is_some() { atmos::config().transparency } else { 0 }
}

// The bar must keep receiving clicks even when its background is transparent.
fn alpha(opacity: u8, through: u8) -> u8 {
    if through == 0 { return super::surface::bar_alpha_of(opacity); }
    ((255 * u32::from(opacity.min(100)) * u32::from(100 - through.min(35)) / 10_000) as u8).max(1)
}

pub(super) fn bar_alpha() -> u8 {
    alpha(i18n::style::bar_opacity(), transparency())
}

// Flyouts already fade the whole window. Keep the existing opening and closing
// curve and cap only its endpoint, even with Windows animations off.
pub(crate) fn fade(progress: f32) -> u8 {
    (progress.clamp(0.0, 1.0) * f32::from(alpha(100, transparency()))) as u8
}

pub(crate) unsafe fn refresh_popups() {
    for h in [SWWND.get(), thumbs::PVWND.get(), TIPWND.get()] {
        if !h.is_null() && IsWindowVisible(h) != 0 { InvalidateRect(h, null(), 0); }
    }
    for h in [crate::fly::current_hwnd().unwrap_or(null_mut()), TRAYFLY.get()] {
        if h.is_null() || IsWindowVisible(h) == 0 { continue; }
        let (mut value, mut flags) = (0, 0);
        // Never set layered attributes on an UpdateLayeredWindow surface.
        if GetLayeredWindowAttributes(h, null_mut(), &mut value, &mut flags) != 0 && flags == LWA_ALPHA {
            let target = fade(1.0);
            if value != target { SetLayeredWindowAttributes(h, 0, target, LWA_ALPHA); }
        }
        InvalidateRect(h, null(), 0);
    }
}

/// The two-column Start menu draws its own themed panels.
pub(crate) unsafe fn flyout_background(dc: HDC, area: RECT, win7_start: bool) {
    if atmos::current().is_none() {
        winrust_common::style::backdrop(dc, area, sc(100) as f32 / 100.0);
    } else if !win7_start {
        paper(dc, area, sc(16));
    }
}

/// Keep the existing border and rounded edges, including any caller's dirty clip.
pub(crate) unsafe fn paper(dc: HDC, area: RECT, diameter: i32) {
    if atmos::current().is_none() || atmos::config().grain == 0 { return; }
    let RECT { left, top, right, bottom } = area;
    let clip = CreateRoundRectRgn(left, top, right + 1, bottom + 1, diameter, diameter);
    if clip.is_null() { return; }
    let saved = SaveDC(dc);
    if saved != 0 {
        if ExtSelectClipRgn(dc, clip, RGN_AND) > 0 {
            atmos::fill(dc, left, top, right - left, bottom - top, pal().bg);
        }
        RestoreDC(dc, saved);
    }
    DeleteObject(clip);
}

pub(crate) fn signal(color: u32) -> u32 {
    match color {
        GOOD => atmos::current().map_or(color, |t| t.good),
        WARN => atmos::current().map_or(color, |t| t.warn),
        BAD => atmos::current().map_or(color, |t| t.bad),
        _ => color,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacity_preserves_the_native_slider_and_hit_targets() {
        for pct in 0..=100 {
            let native = ((255 * u32::from(pct) / 100) as u8).max(1);
            assert_eq!(alpha(pct, 0), native);
            for t in 1..=35 {
                assert!((1..=alpha(pct, t - 1)).contains(&alpha(pct, t)));
            }
        }
        assert_eq!(alpha(100, 35), 165);
        assert_eq!(alpha(80, 25), 153);
    }
}
