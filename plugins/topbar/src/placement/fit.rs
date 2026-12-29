use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

type FitAttempt = (isize, [i32; 4], [i32; 4], [i32; 4]);

thread_local! {
    static LAST_FIT_ATTEMPT: Cell<Option<FitAttempt>> = const { Cell::new(None) };
}

pub(crate) fn frame_overhang(style: u32, r: RECT, old: RECT, sys_fx: i32, sys_fy: i32) -> (i32, i32) {
    if style & WS_THICKFRAME == 0 {
        return (0, 0);
    }
    if r.left >= old.left && r.top >= old.top && r.right <= old.right && r.bottom <= old.bottom {
        return (0, 0);
    }
    (sys_fx, sys_fy)
}

/// Target rectangle for an already-maximized window when the work area moves from `old` to `want`: trims edges that
/// now overhang `want`, and expands edges that `want` released (or all four edges right after a display change).
pub(crate) fn maximized_rect(r: RECT, old: RECT, want: RECT, fx: i32, fy: i32, refit_all: bool) -> RECT {
    let (wl, wt, wr, wb) = (want.left - fx, want.top - fy, want.right + fx, want.bottom + fy);
    RECT {
        left: if r.left < wl || (r.left > wl && (want.left < old.left || refit_all)) { wl } else { r.left },
        top: if r.top < wt || (r.top > wt && (want.top < old.top || refit_all)) { wt } else { r.top },
        right: if r.right > wr || (r.right < wr && (want.right > old.right || refit_all)) { wr } else { r.right },
        bottom: if r.bottom > wb || (r.bottom < wb && (want.bottom > old.bottom || refit_all)) { wb } else { r.bottom },
    }
}

/// Trim observable overlap at an edge that a bar reserved. The outer rect includes invisible resize borders,
/// so move each offending edge by the amount its visible frame crosses the reservation.
pub(crate) fn trim_reserved_edges(outer: [i32; 4], visible: [i32; 4], screen: [i32; 4], work: [i32; 4]) -> [i32; 4] {
    let mut r = outer;
    for i in 0..2 {
        if work[i] > screen[i] && visible[i] < work[i] {
            r[i] += work[i] - visible[i];
        }
        if work[i + 2] < screen[i + 2] && visible[i + 2] > work[i + 2] {
            r[i + 2] -= visible[i + 2] - work[i + 2];
        }
    }
    r
}

/// If `fg` is already zoomed, check it directly; otherwise (e.g. while an always-on-top overlay holds focus),
/// find the frontmost visible, non-topmost, non-cloaked maximized window underneath.
unsafe fn frontmost_zoomed(fg: HWND) -> HWND {
    if !fg.is_null() && IsWindowVisible(fg) != 0 && IsIconic(fg) == 0 && IsZoomed(fg) != 0 {
        return fg;
    }
    let mut cur = GetTopWindow(null_mut());
    for _ in 0..64 {
        if cur.is_null() { break; }
        if IsWindowVisible(cur) != 0 && IsIconic(cur) == 0 && IsZoomed(cur) != 0
            && GetWindowLongW(cur, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
        {
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(cur, 14, &mut cloaked as *mut _ as _, 4);
            if cloaked == 0 { return cur; }
        }
        cur = GetWindow(cur, GW_HWNDNEXT);
    }
    null_mut()
}

/// Some apps maximize themselves using cached monitor bounds even after the correct work area was published.
/// Check the foreground window (or the frontmost maximized window beneath an overlay) on the existing timer.
pub(crate) unsafe fn keep_maximized_clear_of_bar(w: HWND) {
    let w = frontmost_zoomed(w);
    let candidate = || {
        if w.is_null() {
            return None;
        }
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return None;
        }
        let rect = |r: RECT| [r.left, r.top, r.right, r.bottom];
        let screen = rect(mi.rcMonitor);
        let work = if screen == BAR_SCREEN.get() {
            let (l, t, r, b) = BAR_WORK.get();
            [l, t, r, b]
        } else {
            second::reserved_work_area(screen)?
        };
        if work == screen || work[0] >= work[2] || work[1] >= work[3] {
            return None;
        }
        let mut outer: RECT = zeroed();
        if GetWindowRect(w, &mut outer) == 0 {
            return None;
        }
        let style = GetWindowLongW(w, GWL_STYLE) as u32;
        if bare(style) && covers_monitor(outer, mi.rcMonitor, false, true, || None) {
            return None;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(w, 14, &mut cloaked as *mut _ as _, 4);
        let mut visible: RECT = zeroed();
        if cloaked != 0 || DwmGetWindowAttribute(w, 9, &mut visible as *mut _ as _, size_of::<RECT>() as u32) != 0 {
            return None;
        }
        let (outer, visible) = (rect(outer), rect(visible));
        let next = trim_reserved_edges(outer, visible, screen, work);
        if next == outer || next[0] >= next[2] || next[1] >= next[3] || IsHungAppWindow(w) != 0 {
            return None;
        }
        Some(((w as isize, outer, visible, work), next))
    };
    if let Some((attempt, [l, t, r, b])) = candidate() {
        if LAST_FIT_ATTEMPT.replace(Some(attempt)) != Some(attempt) {
            SetWindowPos(w, null_mut(), l, t, r - l, b - t, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    } else {
        LAST_FIT_ATTEMPT.set(None);
    }
}

/// A window that was already maximized keeps its old bounds when the work area shrinks or grows back (e.g. after
/// Explorer briefly reserves its hidden taskbar edge on a display resolution switch): resize it without restoring.
pub(super) unsafe extern "system" fn fit_maximized(h: HWND, lp: isize) -> i32 {
    let wf = &*(lp as *const WorkFit);
    // the work area belongs to one monitor: a window maximized on another one would be cut to a sliver
    if IsWindowVisible(h) == 0 || IsZoomed(h) == 0 || IsHungAppWindow(h) != 0 || MonitorFromWindow(h, MONITOR_DEFAULTTONULL) != wf.mon {
        return 1;
    }
    let mut r: RECT = zeroed();
    if GetWindowRect(h, &mut r) == 0 {
        return 1;
    }
    let style = GetWindowLongW(h, GWL_STYLE) as u32;
    if bare(style) && covers_monitor(r, wf.screen, false, true, || None) {
        return 1; // borderless fullscreen window with WS_MAXIMIZE set: leave it alone
    }
    let pad = GetSystemMetrics(SM_CXPADDEDBORDER);
    let (fx, fy) = frame_overhang(style, r, wf.old, GetSystemMetrics(SM_CXFRAME) + pad, GetSystemMetrics(SM_CYFRAME) + pad);
    let n = maximized_rect(r, wf.old, wf.want, fx, fy, wf.refit_all);
    if (n.left, n.top, n.right, n.bottom) != (r.left, r.top, r.right, r.bottom) && n.right > n.left && n.bottom > n.top {
        SetWindowPos(h, null_mut(), n.left, n.top, n.right - n.left, n.bottom - n.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
    fit_normal(h);
    1
}

/// Shrink `n` (a restore rectangle) into `work`, keeping it as large as still fits. Returns true if it changed.
pub(crate) fn clamp_rect(n: &mut RECT, work: RECT) -> bool {
    let maxw = work.right - work.left;
    let maxh = work.bottom - work.top;
    let nw = (n.right - n.left).min(maxw);
    let nh = (n.bottom - n.top).min(maxh);
    let x = n.left.max(work.left).min(work.right - nw);
    let y = n.top.max(work.top).min(work.bottom - nh);
    if (n.left, n.top, n.right, n.bottom) == (x, y, x + nw, y + nh) {
        return false;
    }
    *n = RECT { left: x, top: y, right: x + nw, bottom: y + nh };
    true
}

/// `rcNormalPosition` is in workspace coordinates: shifted by what bars take on the top and left.
pub(crate) fn workspace(work: RECT, monitor: RECT) -> RECT {
    let (dx, dy) = (work.left - monitor.left, work.top - monitor.top);
    RECT { left: work.left - dx, top: work.top - dy, right: work.right - dx, bottom: work.bottom - dy }
}

#[derive(Clone, Copy)]
struct NormalRestore {
    pid: u32,
    original: [i32; 4],
    clamped: [i32; 4],
    restorable: bool,
}

thread_local! {
    static NORMAL_RESTORE: RefCell<HashMap<isize, NormalRestore>> = RefCell::new(HashMap::new());
}

fn rect_array(r: RECT) -> [i32; 4] { [r.left, r.top, r.right, r.bottom] }

fn fits_rect(r: [i32; 4], area: RECT) -> bool {
    r[2] > r[0] && r[3] > r[1] && r[0] >= area.left && r[1] >= area.top && r[2] <= area.right && r[3] <= area.bottom
}

/// A window maximized while the work area was the whole monitor keeps that size as its restore rectangle, so
/// restoring it later leaves it past the screen edge and under the bar (#268). Clamp a maximized window's normal
/// placement into its monitor's work area; the next restore then lands inside it. Only maximized windows: a
/// borderless fullscreen game or a window spanning monitors is not zoomed and is left alone.
/// A clamp caused by a display change or a remote session shrinking the work area is temporary: the original restore
/// rectangle is remembered and put back once the work area can hold it again.
pub(crate) unsafe fn fit_normal(w: HWND) {
    if IsWindowVisible(w) == 0 || IsIconic(w) != 0 || IsZoomed(w) == 0 || IsHungAppWindow(w) != 0 {
        return;
    }
    // Coming back from minimized, a window is maximized already but still parked at -32000 for a moment. The monitor nearest
    // to that spot is whichever lies that way, and the window would be sent there: only a window on a monitor counts.
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONULL), &mut mi) == 0 {
        return;
    }
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if GetWindowPlacement(w, &mut wp) == 0 {
        return;
    }
    let ws = workspace(mi.rcWork, mi.rcMonitor);
    let cur = rect_array(wp.rcNormalPosition);
    let mut pid = 0u32;
    GetWindowThreadProcessId(w, &mut pid);
    let settling = DISPLAY_AT.get() != 0 && now_ms().saturating_sub(DISPLAY_AT.get()) < 3000;
    let hw = w as isize;
    let mut next: Option<[i32; 4]> = None;
    NORMAL_RESTORE.with(|cell| {
        let mut map = cell.borrow_mut();
        if map.get(&hw).is_some_and(|e| e.pid != pid) { map.remove(&hw); }
        if let Some(e) = map.get_mut(&hw) {
            let restore = e.restorable && e.original != cur && fits_rect(e.original, ws);
            if cur == e.clamped {
                if restore {
                    next = Some(e.original);
                    e.clamped = e.original;
                }
                return;
            }
            if fits_rect(cur, ws) {
                if settling && restore {
                    next = Some(e.original); // Windows rescaled it back with the display: put the pre-change rect back
                    e.clamped = e.original;
                } else if settling {
                    e.clamped = cur; // rescaled during a display change: keep the pre-change restore rectangle
                } else {
                    e.original = cur;
                    e.clamped = cur;
                    e.restorable = true;
                }
                return;
            }
            let mut r = RECT { left: cur[0], top: cur[1], right: cur[2], bottom: cur[3] };
            if clamp_rect(&mut r, ws) {
                let c = rect_array(r);
                if !e.restorable { e.original = cur; e.restorable = true; }
                e.clamped = c;
                next = Some(c);
            }
            return;
        }
        let mut r = RECT { left: cur[0], top: cur[1], right: cur[2], bottom: cur[3] };
        if fits_rect(cur, ws) {
            if map.len() >= 256 { map.retain(|k, _| unsafe { IsWindow(*k as HWND) } != 0); }
            map.insert(hw, NormalRestore { pid, original: cur, clamped: cur, restorable: !settling });
        } else if clamp_rect(&mut r, ws) {
            let c = rect_array(r);
            if map.len() >= 256 { map.retain(|k, _| unsafe { IsWindow(*k as HWND) } != 0); }
            map.insert(hw, NormalRestore { pid, original: cur, clamped: c, restorable: true });
            next = Some(c);
        }
    });
    if let Some(r) = next {
        wp.rcNormalPosition = RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] };
        wp.showCmd = 8; // SW_SHOWNA: SW_SHOWMAXIMIZED would steal the focus
        wp.flags |= 4; // WPF_ASYNCWINDOWPLACEMENT: a busy app must not stall the bar
        let _ = SetWindowPlacement(w, &wp);
    }
}

/// A window restored from maximized keeps the maximized frame (the monitor plus its invisible resize border), which
/// leaves it past the screen edge and under the bar (#268); being restored, fit_normal no longer sees it. Shrink exactly
/// that shape to the work area: larger than the monitor on both axes but by no more than the border. A window spanning
/// monitors or one genuinely larger is much bigger and left alone.
pub(crate) unsafe fn fit_restored(w: HWND) {
    let framed = GetWindowLongW(w, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME) == WS_CAPTION | WS_THICKFRAME;
    if !framed || IsWindowVisible(w) == 0 || IsIconic(w) != 0 || IsZoomed(w) != 0 || IsHungAppWindow(w) != 0 {
        return;
    }
    let mut r: RECT = zeroed();
    if GetWindowRect(w, &mut r) == 0 {
        return;
    }
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
        return;
    }
    let (ww, wh) = (r.right - r.left, r.bottom - r.top);
    let (mw, mh) = (mi.rcMonitor.right - mi.rcMonitor.left, mi.rcMonitor.bottom - mi.rcMonitor.top);
    if ww < mw + 8 || wh < mh + 8 || ww > mw + 32 || wh > mh + 32 {
        return;
    }
    let work = mi.rcWork;
    SetWindowPos(w, null_mut(), work.left, work.top, work.right - work.left, work.bottom - work.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
}

#[cfg(test)]
mod parked_tests {
    use super::*;

    #[test]
    fn a_maximized_window_still_parked_off_screen_keeps_its_place() {
        unsafe {
            let w = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, wide("STATIC").as_ptr(), null(), WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!w.is_null());
            let mut wp: WINDOWPLACEMENT = zeroed();
            wp.length = size_of::<WINDOWPLACEMENT>() as u32;
            // a restore rectangle no monitor's work area holds whole: the clamp would move it on any of them
            wp.rcNormalPosition = RECT { left: -50, top: 60, right: 90_000, bottom: 400 };
            wp.showCmd = 3;
            SetWindowPlacement(w, &wp);
            SetWindowPos(w, null_mut(), -32000, -32000, 237, 39, SWP_NOZORDER | SWP_NOACTIVATE);
            let place = || { let mut p: WINDOWPLACEMENT = zeroed(); p.length = size_of::<WINDOWPLACEMENT>() as u32; GetWindowPlacement(w, &mut p); let r = p.rcNormalPosition; (r.left, r.top, r.right, r.bottom) };
            let before = place();
            assert!(IsZoomed(w) != 0 && IsWindowVisible(w) != 0 && MonitorFromWindow(w, MONITOR_DEFAULTTONULL).is_null());
            fit_normal(w);
            let parked = place();
            SetWindowPos(w, null_mut(), 0, 0, 800, 600, SWP_NOZORDER | SWP_NOACTIVATE);
            fit_normal(w);
            let shown = place();
            DestroyWindow(w);
            assert_eq!(parked, before);
            assert_ne!(shown, before); // on a monitor it is still clamped (#268)
        }
    }
}
