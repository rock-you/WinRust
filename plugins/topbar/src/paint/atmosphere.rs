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

fn effective_bar_alpha(base_alpha: u8, opaque_when_maximized: bool, has_maximized: bool) -> u8 {
    if opaque_when_maximized && has_maximized { 255 } else { base_alpha }
}

fn counts_as_maximized(visible: bool, iconic: bool, zoomed: bool, cloaked: bool, same_monitor: bool, ignored_class: bool) -> bool {
    visible && !iconic && zoomed && !cloaked && same_monitor && !ignored_class
}

fn is_ignored_max_class(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "WinRustClip")
}

const DWMWA_CLOAKED: u32 = 14;

unsafe fn window_is_maximized_on(w: HWND, mon: windows_sys::Win32::Graphics::Gdi::HMONITOR, check_class: bool) -> bool {
    if w.is_null() || IsWindow(w) == 0 { return false; }
    let visible = IsWindowVisible(w) != 0;
    let iconic = IsIconic(w) != 0;
    let zoomed = IsZoomed(w) != 0;
    if !visible || iconic || !zoomed { return false; }
    let same_monitor = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) == mon;
    if !same_monitor { return false; }
    let mut cloaked = 0u32;
    let is_cloaked = DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, size_of::<u32>() as u32) == 0 && cloaked != 0;
    let ignored_class = if check_class {
        let mut cls = [0u16; 256];
        let n = GetClassNameW(w, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        is_ignored_max_class(&String::from_utf16_lossy(&cls[..n]))
    } else {
        false
    };
    counts_as_maximized(visible, iconic, zoomed, is_cloaked, same_monitor, ignored_class)
}

unsafe fn has_maximized_on(mon: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> bool {
    if mon.is_null() { return false; }
    let wins: Vec<HWND> = BTNS.with_borrow(|btns| btns.iter().flat_map(|b| b.wins.iter().copied()).collect());
    if wins.into_iter().any(|w| window_is_maximized_on(w, mon, false)) {
        return true;
    }
    let fg = GetForegroundWindow();
    if fg.is_null() { return false; }
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, &mut pid) != 0
        && pid != windows_sys::Win32::System::Threading::GetCurrentProcessId()
        && window_is_maximized_on(fg, mon, true)
}

unsafe fn monitor_for_bar(hwnd: HWND) -> windows_sys::Win32::Graphics::Gdi::HMONITOR {
    if hwnd.is_null() || hwnd == BAR.load(Relaxed) as HWND {
        let mon = crate::barmon::hmon();
        if !mon.is_null() { mon } else if !hwnd.is_null() { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) } else { null_mut() }
    } else {
        second::monitor_of(hwnd).unwrap_or_else(|| MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))
    }
}

fn opaque_maximized_active(base_alpha: u8) -> bool {
    opt(Opt::OpaqueMaximized) != 0 && !style().glass() && !mac_dock() && base_alpha < 255
}

pub(super) unsafe fn bar_alpha_for(hwnd: HWND) -> u8 {
    let base = bar_alpha();
    if !opaque_maximized_active(base) {
        return base;
    }
    effective_bar_alpha(base, true, has_maximized_on(monitor_for_bar(hwnd)))
}

thread_local! {
    static MAX_OPAQUE_STATE: RefCell<(bool, HashMap<isize, bool>)> = RefCell::new((false, HashMap::new()));
}

/// Repaints only the bar(s) whose maximized-window opacity override changed.
pub(crate) unsafe fn sync_opaque_maximized(hwnd: HWND) {
    if !opaque_maximized_active(bar_alpha()) {
        let had_any = MAX_OPAQUE_STATE.with_borrow_mut(|(primary, secs)| {
            let changed = *primary || secs.values().any(|&v| v);
            *primary = false;
            secs.clear();
            changed
        });
        if had_any {
            if !hwnd.is_null() { InvalidateRect(hwnd, null(), 0); }
            second::invalidate();
        }
        return;
    }
    let primary_now = has_maximized_on(monitor_for_bar(hwnd));
    let primary_changed = MAX_OPAQUE_STATE.with_borrow_mut(|(primary, _)| {
        let changed = *primary != primary_now;
        *primary = primary_now;
        changed
    });
    if primary_changed && !hwnd.is_null() {
        InvalidateRect(hwnd, null(), 0);
    }
    let bars = second::bars();
    let sec_states: Vec<(HWND, bool)> = bars.iter().map(|&(sh, _)| (sh, has_maximized_on(monitor_for_bar(sh)))).collect();
    let mut dirty_secs = Vec::new();
    MAX_OPAQUE_STATE.with_borrow_mut(|(_, secs)| {
        secs.retain(|k, _| sec_states.iter().any(|(h, _)| *h as isize == *k));
        for &(sh, now) in &sec_states {
            if secs.insert(sh as isize, now) != Some(now) {
                dirty_secs.push(sh);
            }
        }
    });
    for sh in dirty_secs {
        InvalidateRect(sh, null(), 0);
    }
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

    #[test]
    fn opaque_when_maximized_overrides_only_when_enabled_and_maximized() {
        assert_eq!(effective_bar_alpha(178, false, false), 178);
        assert_eq!(effective_bar_alpha(178, false, true), 178);
        assert_eq!(effective_bar_alpha(178, true, false), 178);
        assert_eq!(effective_bar_alpha(178, true, true), 255);
        assert_eq!(effective_bar_alpha(255, true, false), 255);
        assert_eq!(effective_bar_alpha(1, true, true), 255);
    }

    #[test]
    fn maximized_window_filter_excludes_hidden_minimized_cloaked_other_monitor_and_shell() {
        assert!(counts_as_maximized(true, false, true, false, true, false));
        assert!(!counts_as_maximized(false, false, true, false, true, false));
        assert!(!counts_as_maximized(true, true, true, false, true, false));
        assert!(!counts_as_maximized(true, false, false, false, true, false));
        assert!(!counts_as_maximized(true, false, true, true, true, false));
        assert!(!counts_as_maximized(true, false, true, false, false, false));
        assert!(!counts_as_maximized(true, false, true, false, true, true));
        assert!(is_ignored_max_class("Progman"));
        assert!(is_ignored_max_class("WorkerW"));
        assert!(is_ignored_max_class("Shell_TrayWnd"));
        assert!(!is_ignored_max_class("Chrome_WidgetWin_1"));
    }
}
