use super::*;

pub(crate) const SNAP_THRESHOLD: i32 = 10; // edge-snapping distance in DIP

fn nearest_snap_delta(values: &[i32], targets: &[i32], threshold: i32) -> i32 {
    let mut best = threshold + 1;
    let mut delta = 0;
    for &t in targets {
        for &v in values {
            let diff = t - v;
            if diff.abs() < best {
                best = diff.abs();
                delta = diff;
            }
        }
    }
    if best <= threshold { delta } else { 0 }
}

/// Snaps a moved fence rectangle to the nearest horizontal and vertical target edges within `threshold`, preserving
/// its width and height.
pub(crate) fn snap_move_rect(mut r: RECT, target_xs: &[i32], target_ys: &[i32], threshold: i32) -> RECT {
    let sx = nearest_snap_delta(&[r.left, r.right], target_xs, threshold);
    let sy = nearest_snap_delta(&[r.top, r.bottom], target_ys, threshold);
    r.left += sx;
    r.right += sx;
    r.top += sy;
    r.bottom += sy;
    r
}

/// Snaps only the actively dragged edge(s) during `WM_SIZING` to the nearest target edges within `threshold`,
/// never shrinking the rectangle below `(min_w, min_h)`.
pub(crate) fn snap_sizing_rect(r: &mut RECT, edge: u32, target_xs: &[i32], target_ys: &[i32], threshold: i32, min_w: i32, min_h: i32) {
    let left_edge = matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT);
    let right_edge = matches!(edge, WMSZ_RIGHT | WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT);
    let top_edge = matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT);
    let bottom_edge = matches!(edge, WMSZ_BOTTOM | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT);

    if left_edge {
        let d = nearest_snap_delta(&[r.left], target_xs, threshold);
        if r.right - (r.left + d) >= min_w { r.left += d; }
    }
    if right_edge {
        let d = nearest_snap_delta(&[r.right], target_xs, threshold);
        if (r.right + d) - r.left >= min_w { r.right += d; }
    }
    if top_edge {
        let d = nearest_snap_delta(&[r.top], target_ys, threshold);
        if r.bottom - (r.top + d) >= min_h { r.top += d; }
    }
    if bottom_edge {
        let d = nearest_snap_delta(&[r.bottom], target_ys, threshold);
        if (r.bottom + d) - r.top >= min_h { r.bottom += d; }
    }
}

/// Collects x/y snap target lines from sibling fences and the nearest monitor's work area.
pub(crate) unsafe fn snap_targets_for(idx: usize, r: &RECT) -> (Vec<i32>, Vec<i32>) {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    if let Ok(fences) = FENCES.lock() {
        for (k, f) in fences.iter().enumerate() {
            if k == idx || f.hwnd.get() == 0 { continue; }
            xs.extend([f.x, f.x + f.w]);
            ys.extend([f.y, f.y + f.h]);
        }
    }
    unsafe {
        let mon = MonitorFromRect(r, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            xs.extend([mi.rcWork.left, mi.rcWork.right]);
            ys.extend([mi.rcWork.top, mi.rcWork.bottom]);
        }
    }
    (xs, ys)
}

/// Handles `WM_SIZING` by snapping the actively dragged edge(s) to sibling fences and monitor work-area edges.
pub(crate) unsafe fn handle_fence_sizing(i: usize, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if lp == 0 { return 0; }
    unsafe {
        let r = &mut *(lp as *mut RECT);
        let sheets = FENCES.lock().map(|f| f.get(i).map(|f| f.sheets.len()).unwrap_or(1)).unwrap_or(1);
        let min_w = min_fence_width(sheets);
        let min_h = title_h() + sc(PAD) * 2;
        let (xs, ys) = snap_targets_for(i, r);
        snap_sizing_rect(r, wp as u32, &xs, &ys, sc(SNAP_THRESHOLD), min_w, min_h);
    }
    1
}

/// Snaps a dragged fence's proposed `(raw_x, raw_y)` origin against sibling fences and monitor work-area edges.
pub(crate) unsafe fn snapped_move_origin(h: HWND, i: usize, raw_x: i32, raw_y: i32) -> (i32, i32) {
    unsafe {
        let mut wr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(h, &mut wr);
        let raw = RECT { left: raw_x, top: raw_y, right: raw_x + (wr.right - wr.left), bottom: raw_y + (wr.bottom - wr.top) };
        let (xs, ys) = snap_targets_for(i, &raw);
        let snapped = snap_move_rect(raw, &xs, &ys, sc(SNAP_THRESHOLD));
        (snapped.left, snapped.top)
    }
}
