//! Where the frames go: one on every monitor that shows a bar, kept just above the desktop.

use super::*;

/// The windows of one frame: the top, bottom and right strips, then the overlay.
pub(super) const PER_FRAME: usize = 4;

/// A monitor with a bar: its rectangle, the bar's right edge and the monitor's DPI.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Spot {
    rect: [i32; 4],
    left: i32,
    dpi: i32,
}

thread_local! { static LAID: RefCell<Vec<Spot>> = const { RefCell::new(Vec::new()) }; }

unsafe fn spot(m: HMONITOR) -> Option<Spot> {
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(m, &mut info) == 0 { return None; }
    let (mut dpi, mut unused) = (96u32, 96u32);
    GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
    let r = info.rcMonitor;
    Some(Spot { rect: [r.left, r.top, r.right, r.bottom], left: info.rcWork.left, dpi: dpi as i32 })
}

/// The main bar's monitor, then every monitor with a bar of its own.
pub(super) unsafe fn spots() -> Vec<Spot> {
    crate::barmon::apply(); // its cache is per thread, and a moved bar must be followed
    let mut seen = vec![crate::barmon::hmon()];
    let class = wide("topbar_second"); // the class of second/monitors.rs
    let mut bar = FindWindowExW(null_mut(), null_mut(), class.as_ptr(), null());
    while !bar.is_null() {
        let m = MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST);
        if !seen.contains(&m) { seen.push(m); }
        bar = FindWindowExW(null_mut(), bar, class.as_ptr(), null());
    }
    seen.into_iter().filter_map(|m| spot(m)).collect()
}

/// Moves the strips and corners to fit beside each bar. The strips also reserve their edge.
/// `false` = the number of monitors changed, so the frames have to be made again.
pub(super) unsafe fn layout(register: bool) -> bool {
    let w = windows();
    if w.is_empty() { return true; }
    let spots = spots();
    if spots.len() * PER_FRAME != w.len() { return false; }
    let dirty = DIRTY.swap(false, Relaxed);
    if !register && !dirty && LAID.with_borrow(|l| *l == spots) { return true; }
    LAID.with_borrow_mut(|l| l.clone_from(&spots));
    let place = |h: isize, rc: RECT| {
        SetWindowPos(h as HWND, null_mut(), rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, SWP_NOACTIVATE | SWP_NOZORDER);
    };
    for (s, w) in spots.iter().zip(w.chunks(PER_FRAME)) {
        let [_, top, right, bottom] = s.rect;
        let left = s.left;
        let scale = |v: i32| v * s.dpi / 96;
        let (t, r) = (scale(THICKNESS.load(Relaxed)), scale(RADIUS.load(Relaxed)).max(1));
        let strips = [
            (ABE_TOP, RECT { left, top, right, bottom: top + t }),
            (ABE_BOTTOM, RECT { left, top: bottom - t, right, bottom }),
            (ABE_RIGHT, RECT { left: right - t, top, right, bottom }),
        ];
        for (i, (edge, rc)) in strips.into_iter().enumerate() {
            let mut ab = appbar(w[i] as HWND);
            if register {
                SHAppBarMessage(ABM_NEW, &mut ab);
            }
            ab.uEdge = edge;
            ab.rc = rc;
            SHAppBarMessage(ABM_SETPOS, &mut ab);
            place(w[i], rc);
        }
        paint_overlay(w[3] as HWND, left, top + t, right - t - left, bottom - top - 2 * t, r, scale(SHADOW));
    }
    true
}

/// The lowest visible desktop window: ours go directly above it, under every app window.
unsafe fn desktop() -> HWND {
    let mut found: HWND = null_mut();
    for class in ["WorkerW", "Progman"] {
        let class = wide(class);
        let mut h = FindWindowExW(null_mut(), null_mut(), class.as_ptr(), null());
        while !h.is_null() {
            let mut r: RECT = zeroed();
            GetWindowRect(h, &mut r);
            let covers = r.right - r.left >= GetSystemMetrics(SM_CXSCREEN) && r.bottom - r.top >= GetSystemMetrics(SM_CYSCREEN);
            // keep the one highest in the z-order: the frame must be above all of them
            if covers && IsWindowVisible(h) != 0 {
                let mut above = GetWindow(h, GW_HWNDPREV);
                while !above.is_null() && above != found {
                    above = GetWindow(above, GW_HWNDPREV);
                }
                if found.is_null() || above.is_null() {
                    found = h;
                }
            }
            h = FindWindowExW(null_mut(), h, class.as_ptr(), null());
        }
    }
    found
}

pub(super) unsafe fn sink() {
    let w = windows();
    if w.is_empty() { return; }
    let desk = desktop();
    if desk.is_null() {
        return;
    }
    // already in place when the windows just above the desktop are all ours
    let mut above = GetWindow(desk, GW_HWNDPREV);
    let mut ours = 0;
    while !above.is_null() && w.contains(&(above as isize)) {
        ours += 1;
        above = GetWindow(above, GW_HWNDPREV);
    }
    if ours == w.len() {
        return;
    }
    let mut after = GetWindow(desk, GW_HWNDPREV);
    while !after.is_null() && w.contains(&(after as isize)) {
        after = GetWindow(after, GW_HWNDPREV);
    }
    for &win in &w {
        let after = if after.is_null() { HWND_TOP } else { after };
        SetWindowPos(win as HWND, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}
