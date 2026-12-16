//! Windows 11-style Snap Assist drag preview overlay and 7-zone snapping (#78):
//! - Forgiving drop zones (10 px edges, 72 px corners)
//! - 7 layouts: Maximize (top edge), Left/Right halves, and 4 quarter-screen corners
//! - Translucent click-through preview overlay positioned right behind the dragged window
//! - DWM invisible-border compensation so snapped windows sit flush with no 7 px gaps
#![allow(unsafe_op_in_unsafe_fn)]
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_SHIFT}, WindowsAndMessaging::*},
};

pub const TIMER_ID: usize = 12;
const EDGE_PX: i32 = 10;
const CORNER_PX: i32 = 72;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zone {
    Maximize,
    Left,
    Right,
    TopLeft,
    BottomLeft,
    TopRight,
    BottomRight,
}

thread_local! {
    static OVERLAY: Cell<HWND> = const { Cell::new(null_mut()) };
    static DRAG_WIN: Cell<HWND> = const { Cell::new(null_mut()) };
    static LAST_ZONE: Cell<Option<(Zone, RECT)>> = const { Cell::new(None) };
    static PRE_SNAP: RefCell<HashMap<isize, RECT>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyDir {
    Left = 0,
    Right = 1,
    Up = 2,
    Down = 3,
}

#[derive(Clone, Copy)]
pub enum KeyAction {
    Maximize,
    Restore,
    Minimize,
    Move(RECT),
}

/// Windows 11-style Win+Arrow keyboard snap state machine (supports halves, 4 quarters, maximize, restore, minimize).
pub fn key_snap_action(dir: KeyDir, vis: RECT, work: RECT, zoomed: bool) -> KeyAction {
    const TOL: i32 = 14;
    let hw = (work.right - work.left) / 2;
    let hh = (work.bottom - work.top) / 2;
    let mid_x = work.left + hw;
    let mid_y = work.top + hh;

    let left_half = RECT { left: work.left, top: work.top, right: mid_x, bottom: work.bottom };
    let right_half = RECT { left: mid_x, top: work.top, right: work.right, bottom: work.bottom };
    let top_left = RECT { left: work.left, top: work.top, right: mid_x, bottom: mid_y };
    let bot_left = RECT { left: work.left, top: mid_y, right: mid_x, bottom: work.bottom };
    let top_right = RECT { left: mid_x, top: work.top, right: work.right, bottom: mid_y };
    let bot_right = RECT { left: mid_x, top: mid_y, right: work.right, bottom: work.bottom };

    let is_left = !zoomed && (vis.left - work.left).abs() <= TOL && (vis.right - mid_x).abs() <= TOL;
    let is_right = !zoomed && (vis.left - mid_x).abs() <= TOL && (vis.right - work.right).abs() <= TOL;
    let is_top = !zoomed && (vis.top - work.top).abs() <= TOL && (vis.bottom - mid_y).abs() <= TOL;
    let is_bot = !zoomed && (vis.top - mid_y).abs() <= TOL && (vis.bottom - work.bottom).abs() <= TOL;

    match dir {
        KeyDir::Left => {
            if is_right && is_top {
                KeyAction::Move(top_left)
            } else if is_right && is_bot {
                KeyAction::Move(bot_left)
            } else if is_right {
                KeyAction::Restore
            } else {
                KeyAction::Move(left_half)
            }
        }
        KeyDir::Right => {
            if is_left && is_top {
                KeyAction::Move(top_right)
            } else if is_left && is_bot {
                KeyAction::Move(bot_right)
            } else if is_left {
                KeyAction::Restore
            } else {
                KeyAction::Move(right_half)
            }
        }
        KeyDir::Up => {
            if is_left && is_bot {
                KeyAction::Move(left_half)
            } else if is_right && is_bot {
                KeyAction::Move(right_half)
            } else if is_left && !is_top {
                KeyAction::Move(top_left)
            } else if is_right && !is_top {
                KeyAction::Move(top_right)
            } else {
                KeyAction::Maximize
            }
        }
        KeyDir::Down => {
            if zoomed {
                KeyAction::Restore
            } else if is_left && is_top {
                KeyAction::Move(left_half)
            } else if is_right && is_top {
                KeyAction::Move(right_half)
            } else if is_left && !is_bot {
                KeyAction::Move(bot_left)
            } else if is_right && !is_bot {
                KeyAction::Move(bot_right)
            } else {
                KeyAction::Minimize
            }
        }
    }
}

/// Applies Win+Arrow snapping to the current foreground window (when Explorer is not running).
pub unsafe fn key_snap(dir_code: usize) {
    let dir = match dir_code {
        0 => KeyDir::Left,
        1 => KeyDir::Right,
        2 => KeyDir::Up,
        3 => KeyDir::Down,
        _ => return,
    };
    let w = GetForegroundWindow();
    if w.is_null() || w == super::BAR.load(std::sync::atomic::Ordering::Relaxed) as HWND || IsWindowVisible(w) == 0 {
        return;
    }
    if GetWindowLongW(w, GWL_STYLE) as u32 & WS_THICKFRAME == 0 {
        return;
    }
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
        return;
    }
    let zoomed = IsZoomed(w) != 0;
    let vis = super::frame(w);
    match key_snap_action(dir, vis, mi.rcWork, zoomed) {
        KeyAction::Maximize => {
            ShowWindow(w, SW_MAXIMIZE);
        }
        KeyAction::Minimize => {
            ShowWindow(w, SW_MINIMIZE);
        }
        KeyAction::Restore => {
            if zoomed {
                ShowWindow(w, SW_RESTORE);
            } else if let Some(saved) = PRE_SNAP.with_borrow_mut(|m| m.remove(&(w as isize))) {
                SetWindowPos(w, null_mut(), saved.left, saved.top, saved.right - saved.left, saved.bottom - saved.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        KeyAction::Move(target) => {
            if zoomed {
                ShowWindow(w, SW_RESTORE);
            } else {
                let mut raw: RECT = std::mem::zeroed();
                if GetWindowRect(w, &mut raw) != 0 {
                    PRE_SNAP.with_borrow_mut(|m| {
                        if m.len() > 128 { m.clear(); }
                        m.entry(w as isize).or_insert(raw);
                    });
                }
            }
            let vis2 = super::frame(w);
            let mut raw2: RECT = std::mem::zeroed();
            let dst = if GetWindowRect(w, &mut raw2) != 0 {
                compensate_frame(target, raw2, vis2)
            } else {
                target
            };
            SetWindowPos(w, null_mut(), dst.left, dst.top, dst.right - dst.left, dst.bottom - dst.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// Computes which snap zone `pt` hits on a monitor `(mon, work)` and the target visible rectangle.
pub fn snap_zone(pt: POINT, mon: RECT, work: RECT, edge: i32, corner: i32) -> Option<(Zone, RECT)> {
    let near_left = pt.x <= mon.left + edge;
    let near_right = pt.x >= mon.right - edge - 1;
    let near_top = pt.y <= mon.top + edge;
    let in_top_corner = pt.y <= mon.top + corner;
    let in_bot_corner = pt.y >= mon.bottom - corner;
    let in_left_corner = pt.x <= mon.left + corner;
    let in_right_corner = pt.x >= mon.right - corner;

    let hw = (work.right - work.left) / 2;
    let hh = (work.bottom - work.top) / 2;
    let mid_x = work.left + hw;
    let mid_y = work.top + hh;

    let zone = if (near_left && in_top_corner) || (near_top && in_left_corner) {
        Zone::TopLeft
    } else if (near_right && in_top_corner) || (near_top && in_right_corner) {
        Zone::TopRight
    } else if near_left && in_bot_corner {
        Zone::BottomLeft
    } else if near_right && in_bot_corner {
        Zone::BottomRight
    } else if near_top {
        Zone::Maximize
    } else if near_left {
        Zone::Left
    } else if near_right {
        Zone::Right
    } else {
        return None;
    };

    let target = match zone {
        Zone::Maximize => work,
        Zone::Left => RECT { left: work.left, top: work.top, right: mid_x, bottom: work.bottom },
        Zone::Right => RECT { left: mid_x, top: work.top, right: work.right, bottom: work.bottom },
        Zone::TopLeft => RECT { left: work.left, top: work.top, right: mid_x, bottom: mid_y },
        Zone::BottomLeft => RECT { left: work.left, top: mid_y, right: mid_x, bottom: work.bottom },
        Zone::TopRight => RECT { left: mid_x, top: work.top, right: work.right, bottom: mid_y },
        Zone::BottomRight => RECT { left: mid_x, top: mid_y, right: work.right, bottom: work.bottom },
    };
    Some((zone, target))
}

/// Expands a desired visible `target` rect to compensate for Windows 10/11's invisible DWM resize borders.
pub fn compensate_frame(target: RECT, raw: RECT, visible: RECT) -> RECT {
    let dl = (visible.left - raw.left).clamp(0, 24);
    let dt = (visible.top - raw.top).clamp(0, 24);
    let dr = (raw.right - visible.right).clamp(0, 24);
    let db = (raw.bottom - visible.bottom).clamp(0, 24);
    RECT {
        left: target.left - dl,
        top: target.top - dt,
        right: target.right + dr,
        bottom: target.bottom + db,
    }
}

unsafe extern "system" fn overlay_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { overlay_body(hw, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hw, msg, wp, lp) })
}

unsafe fn overlay_body(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hw, &mut ps);
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(hw, &mut cr);
        let pal = winrust_common::style::pal();
        let fill_col = winrust_common::style::mix(pal.bg, pal.accent, 0.35);
        let bg = CreateSolidBrush(fill_col);
        FillRect(dc, &cr, bg);
        DeleteObject(bg);
        let border = CreateSolidBrush(pal.accent);
        FrameRect(dc, &cr, border);
        let inner = RECT { left: cr.left + 1, top: cr.top + 1, right: cr.right - 1, bottom: cr.bottom - 1 };
        FrameRect(dc, &inner, border);
        DeleteObject(border);
        EndPaint(hw, &ps);
        return 0;
    }
    if msg == WM_ERASEBKGND {
        return 1;
    }
    DefWindowProcW(hw, msg, wp, lp)
}

unsafe fn ensure_overlay() -> HWND {
    let cur = OVERLAY.get();
    if !cur.is_null() && IsWindow(cur) != 0 {
        return cur;
    }
    let inst = GetModuleHandleW(null());
    let cls = super::wide("WinRustSnapPreview");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(overlay_proc),
        hInstance: inst,
        lpszClassName: cls.as_ptr(),
        ..std::mem::zeroed()
    };
    RegisterClassW(&wc);
    let hw = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        cls.as_ptr(),
        null(),
        WS_POPUP,
        0, 0, 1, 1,
        null_mut(), null_mut(), inst, null(),
    );
    if !hw.is_null() {
        SetLayeredWindowAttributes(hw, 0, 125, LWA_ALPHA);
        let round = 2i32; // DWMWCP_ROUND
        DwmSetWindowAttribute(hw, 33, &round as *const _ as *const _, 4);
        OVERLAY.set(hw);
    }
    hw
}

unsafe fn hide_overlay() {
    LAST_ZONE.set(None);
    let ov = OVERLAY.get();
    if !ov.is_null() && IsWindowVisible(ov) != 0 {
        ShowWindow(ov, SW_HIDE);
    }
}

unsafe fn current_zone(w: HWND) -> Option<(Zone, RECT)> {
    if IsWindowVisible(w) == 0 || IsZoomed(w) != 0 || GetWindowLongW(w, GWL_STYLE) as u32 & WS_THICKFRAME == 0 {
        return None;
    }
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return None;
    }
    snap_zone(pt, mi.rcMonitor, mi.rcWork, EDGE_PX, CORNER_PX)
}

pub unsafe fn begin_drag(bar: HWND, w: HWND) {
    DRAG_WIN.set(w);
    hide_overlay();
    if !bar.is_null() && GetWindowLongW(w, GWL_STYLE) as u32 & WS_THICKFRAME != 0 {
        SetTimer(bar, TIMER_ID, 35, None);
    }
}

pub unsafe fn tick(bar: HWND, orig_size: (i32, i32)) {
    let w = DRAG_WIN.get();
    if w.is_null() || IsWindow(w) == 0 || GetAsyncKeyState(VK_LBUTTON as i32) >= 0 {
        end_watch(bar);
        return;
    }
    // Skip preview if the user is resizing the window rather than moving it
    let r = super::frame(w);
    if (r.right - r.left, r.bottom - r.top) != orig_size {
        hide_overlay();
        return;
    }
    let shift = GetAsyncKeyState(VK_SHIFT as i32) < 0;
    let ctrl = GetAsyncKeyState(VK_CONTROL as i32) < 0;
    if super::snapzones::tick_drag(w, shift, ctrl).is_some() {
        LAST_ZONE.set(None);
        hide_overlay();
        return;
    }
    let z = current_zone(w);
    let prev = LAST_ZONE.get();
    let changed = match (prev, z) {
        (Some((z1, r1)), Some((z2, r2))) => z1 != z2 || r1.left != r2.left || r1.top != r2.top || r1.right != r2.right || r1.bottom != r2.bottom,
        (None, None) => false,
        _ => true,
    };
    if !changed {
        return;
    }
    LAST_ZONE.set(z);
    if let Some((_, target)) = z {
        let ov = ensure_overlay();
        if !ov.is_null() {
            let pad = 6;
            let (x, y) = (target.left + pad, target.top + pad);
            let (cw, ch) = ((target.right - target.left - pad * 2).max(16), (target.bottom - target.top - pad * 2).max(16));
            SetWindowPos(ov, w, x, y, cw, ch, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            InvalidateRect(ov, null(), 0);
        }
    } else {
        hide_overlay();
    }
}

pub unsafe fn end_watch(bar: HWND) {
    DRAG_WIN.set(null_mut());
    if !bar.is_null() {
        KillTimer(bar, TIMER_ID);
    }
    hide_overlay();
    super::snapzones::hide_visual();
}

pub unsafe fn has_zone(w: HWND) -> bool {
    super::snapzones::has_active() || current_zone(w).is_some()
}

/// Applies the snapped placement on drop; returns true when a snap was applied.
pub unsafe fn apply_drop(w: HWND) -> bool {
    if super::snapzones::apply_drop(w) {
        return true;
    }
    let Some((zone, target)) = current_zone(w) else { return false };
    if zone == Zone::Maximize {
        ShowWindow(w, SW_MAXIMIZE);
        return true;
    }
    let vis = super::frame(w);
    let mut raw: RECT = std::mem::zeroed();
    let dst = if GetWindowRect(w, &mut raw) != 0 {
        compensate_frame(target, raw, vis)
    } else {
        target
    };
    SetWindowPos(w, null_mut(), dst.left, dst.top, dst.right - dst.left, dst.bottom - dst.top, SWP_NOZORDER | SWP_NOACTIVATE);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_zones_cover_all_edges_and_four_corners() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
        assert_eq!(snap_zone(POINT { x: 960, y: 5 }, mon, work, 10, 72).map(|x| x.0), Some(Zone::Maximize));
        assert_eq!(snap_zone(POINT { x: 4, y: 500 }, mon, work, 10, 72).map(|x| x.0), Some(Zone::Left));
        assert_eq!(snap_zone(POINT { x: 1915, y: 500 }, mon, work, 10, 72).map(|x| x.0), Some(Zone::Right));
        assert_eq!(snap_zone(POINT { x: 4, y: 20 }, mon, work, 10, 72).map(|x| x.0), Some(Zone::TopLeft));
        assert_eq!(snap_zone(POINT { x: 4, y: 1060 }, mon, work, 10, 72).map(|x| x.0), Some(Zone::BottomLeft));
        assert_eq!(snap_zone(POINT { x: 1916, y: 20 }, mon, work, 10, 72).map(|x| x.0), Some(Zone::TopRight));
        assert_eq!(snap_zone(POINT { x: 1916, y: 1060 }, mon, work, 10, 72).map(|x| x.0), Some(Zone::BottomRight));
        assert!(snap_zone(POINT { x: 500, y: 500 }, mon, work, 10, 72).is_none());

        // Quarter geometry exact split
        let (_, tl) = snap_zone(POINT { x: 0, y: 0 }, mon, work, 10, 72).unwrap();
        let (_, br) = snap_zone(POINT { x: 1919, y: 1079 }, mon, work, 10, 72).unwrap();
        assert_eq!((tl.left, tl.top, tl.right, tl.bottom), (0, 0, 960, 516));
        assert_eq!((br.left, br.top, br.right, br.bottom), (960, 516, 1920, 1032));
    }

    #[test]
    fn compensate_frame_expands_by_invisible_dwm_insets() {
        let target = RECT { left: 0, top: 0, right: 960, bottom: 1032 };
        let raw = RECT { left: 93, top: 100, right: 507, bottom: 407 };
        let vis = RECT { left: 100, top: 100, right: 500, bottom: 400 };
        let out = compensate_frame(target, raw, vis);
        assert_eq!((out.left, out.top, out.right, out.bottom), (-7, 0, 967, 1039));
    }

    #[test]
    fn win_arrow_cycles_halves_quarters_maximize_restore_and_minimize() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let floating = RECT { left: 200, top: 120, right: 1000, bottom: 720 };
        let left_half = RECT { left: 0, top: 0, right: 960, bottom: 1040 };
        let top_left = RECT { left: 0, top: 0, right: 960, bottom: 520 };
        let top_right = RECT { left: 960, top: 0, right: 1920, bottom: 520 };

        // Floating -> Win+Left -> Left half -> Win+Up -> TopLeft -> Win+Right -> TopRight
        assert!(matches!(key_snap_action(KeyDir::Left, floating, work, false), KeyAction::Move(r) if r.right == 960 && r.bottom == 1040));
        assert!(matches!(key_snap_action(KeyDir::Up, left_half, work, false), KeyAction::Move(r) if r.right == 960 && r.bottom == 520));
        assert!(matches!(key_snap_action(KeyDir::Right, top_left, work, false), KeyAction::Move(r) if r.left == 960 && r.bottom == 520));
        // TopRight -> Win+Down -> RightHalf
        assert!(matches!(key_snap_action(KeyDir::Down, top_right, work, false), KeyAction::Move(r) if r.left == 960 && r.bottom == 1040));
        // LeftHalf -> Win+Right -> Restore
        assert!(matches!(key_snap_action(KeyDir::Right, left_half, work, false), KeyAction::Restore));
        // Maximized -> Win+Down -> Restore; Floating -> Win+Down -> Minimize; Floating -> Win+Up -> Maximize
        assert!(matches!(key_snap_action(KeyDir::Down, work, work, true), KeyAction::Restore));
        assert!(matches!(key_snap_action(KeyDir::Down, floating, work, false), KeyAction::Minimize));
        assert!(matches!(key_snap_action(KeyDir::Up, floating, work, false), KeyAction::Maximize));
    }
}
