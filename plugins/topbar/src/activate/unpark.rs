//! topbar: detecting windows parked off all monitors and choosing how to bring them back (#4134).

use super::*;

/// A window parked off every monitor: Windows minimizes this way, and WPF apps (Visual Studio) do it without
/// WS_MINIMIZE while leaving WS_MAXIMIZE and WPF_RESTORETOMAXIMIZED set.
pub(crate) unsafe fn parked(w: HWND) -> bool {
    let mut r: RECT = zeroed();
    GetWindowRect(w, &mut r) != 0 && r.right > r.left && r.bottom > r.top && MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_null()
}

/// Whether a window is minimized, either by Windows' flag or by being parked off all monitors.
pub(crate) unsafe fn needs_restore(w: HWND) -> bool { IsIconic(w) != 0 || parked(w) }

/// Keeps a parked or disconnected-monitor window's normal rectangle inside the nearest monitor's work area.
pub(super) unsafe fn clamp_placement(r: &mut RECT) {
    if r.right > r.left && r.bottom > r.top {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
            clamp_rect(r, workspace(mi.rcWork, mi.rcMonitor));
        }
    }
}

/// What placing a window back on screen entails (#4134): (call SetWindowPlacement, clamp the normal rect).
/// Parked non-iconic windows and off-monitor normal rects are placed; only the latter are clamped, so an
/// ordinary minimized window spanning monitors keeps its normal size.
pub(super) fn placement_action(iconic: bool, off_screen: bool, placed: bool, normal_off_screen: bool) -> (bool, bool) {
    (placed && ((!iconic && off_screen) || normal_off_screen), placed && normal_off_screen)
}

/// Whether a parked window was maximized before it was minimized (#4134): WPF keeps showCmd=3 even when
/// the placement flags were lost.
pub(super) fn parked_was_max(remembered: bool, flags: u32, show_cmd: u32, placed: bool) -> bool {
    const RESTORE_TO_MAX: u32 = 0x0002; // WPF_RESTORETOMAXIMIZED
    remembered || (placed && (flags & RESTORE_TO_MAX != 0 || show_cmd == 3))
}

/// ShowWindowAsync command when SetWindowPlacement failed or is not needed.
pub(super) fn card_fallback_cmd(was_max: bool) -> i32 { if was_max { SW_SHOWMAXIMIZED } else { SW_RESTORE } }

/// Whether a minimize happened since `epoch` was captured, cancelling a pending unpark fallback.
pub(super) fn minimize_since(epoch: u64) -> bool { super::focus::minimize_epoch() != epoch }

/// Re-applies the window's normal placement after a non-iconic parked window ignored SW_RESTORE, clamped onto the
/// nearest monitor (#4134).
pub(super) unsafe fn place_parked(w: HWND, show_cmd: u32) {
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if GetWindowPlacement(w, &mut wp) != 0 {
        if MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONULL).is_null() {
            clamp_placement(&mut wp.rcNormalPosition);
        }
        wp.showCmd = show_cmd;
        SetWindowPlacement(w, &wp);
    }
}

/// SetWindowPlacement can succeed while a WPF window stays parked (#4134). Check once the async placement has
/// settled and, if the window is still off all monitors, run ShowWindow(SW_RESTORE) followed by its show command.
/// Aborts on a new minimize, but not on SWITCH_GEN bumps from "Restore all" restoring the rest of the batch.
pub(super) unsafe fn unpark_later(w: HWND, max: bool) {
    let raw = w as usize;
    let epoch = super::focus::minimize_epoch();
    let _ = crate::shared::spawn(move || unsafe {
        let w = raw as HWND;
        for _ in 0..12 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            if IsWindow(w) == 0 || IsIconic(w) != 0 || !parked(w) || minimize_since(epoch) { return; }
        }
        if minimize_since(epoch) { return; }
        let _no_transitions = winrust_common::fg::NoTransitions::new(w);
        ShowWindow(w, SW_RESTORE);
        if parked(w) {
            // A non-iconic parked window ignores SW_RESTORE: place it on the nearest monitor (#4134).
            place_parked(w, if max { 3 } else { 1 }); // SW_SHOWMAXIMIZED / SW_SHOWNORMAL
        }
        ShowWindow(w, if max { SW_SHOWMAXIMIZED } else { SW_SHOW });
    });
}

/// What a click has to do to bring a window back, from the state Windows reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RestorePlan { Foreground, Restore, Maximize }

pub(super) fn restore_plan(iconic: bool, off_screen: bool, remembered_max: bool, flags: u32, show_cmd: u32, placed: bool) -> RestorePlan {
    const RESTORE_TO_MAX: u32 = 0x0002; // WPF_RESTORETOMAXIMIZED
    let wants_max = remembered_max || (placed && (flags & RESTORE_TO_MAX != 0 || (off_screen && show_cmd == 3)));
    if placed && wants_max && (iconic || off_screen) { RestorePlan::Maximize }
    else if iconic || off_screen { RestorePlan::Restore }
    else { RestorePlan::Foreground }
}
