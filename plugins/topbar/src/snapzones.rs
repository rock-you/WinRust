//! Custom SnapZones layout overlay and multi-zone Shift-drag snapping (#ProductivitySuite).
#![allow(unsafe_op_in_unsafe_fn)]
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};
use winrust_common::config::SnapLayout;

thread_local! {
    static SZ_OV: Cell<HWND> = const { Cell::new(null_mut()) };
    static SZ_MON_WORK: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static SZ_RECTS: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
    static SZ_SELECTED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static SZ_LAYOUT_NAME: RefCell<String> = const { RefCell::new(String::new()) };
    static ACTIVE_IDX: Cell<usize> = const { Cell::new(0) };
}

/// Built-in preset SnapLayouts when user config has none.
pub fn builtin_presets() -> Vec<SnapLayout> {
    winrust_common::config::default_snap_layouts()
}

/// Resolves the active layout cleanly (falling back to built-in presets if needed).
pub fn resolve_active_layout(layouts: &[SnapLayout], active_idx: usize) -> SnapLayout {
    if layouts.is_empty() {
        let defs = builtin_presets();
        return defs[active_idx % defs.len()].clone();
    }
    layouts[active_idx % layouts.len()].clone()
}

/// Converts normalized zone coordinates [0.0..1.0] into pixel RECTs inside `work` with a crisp gap inset.
pub fn resolve_zones(layout: &SnapLayout, work: RECT) -> Vec<RECT> {
    let ww = (work.right - work.left).max(1) as f32;
    let wh = (work.bottom - work.top).max(1) as f32;
    const GAP_PX: i32 = 8;
    let half_gap = GAP_PX / 2;
    layout
        .zones
        .iter()
        .map(|z| {
            let mut l = work.left + (z.x.clamp(0.0, 1.0) * ww).round() as i32;
            let mut t = work.top + (z.y.clamp(0.0, 1.0) * wh).round() as i32;
            let mut r = work.left + ((z.x + z.w).clamp(0.0, 1.0) * ww).round() as i32;
            let mut b = work.top + ((z.y + z.h).clamp(0.0, 1.0) * wh).round() as i32;
            if l > work.left { l += half_gap; } else { l += GAP_PX; }
            if t > work.top { t += half_gap; } else { t += GAP_PX; }
            if r < work.right { r -= half_gap; } else { r -= GAP_PX; }
            if b < work.bottom { b -= half_gap; } else { b -= GAP_PX; }
            if r <= l + 16 { r = l + 16; }
            if b <= t + 16 { b = t + 16; }
            RECT { left: l, top: t, right: r, bottom: b }
        })
        .collect()
}

/// Returns index of the first zone containing `(x, y)`.
pub fn zone_at(rects: &[RECT], x: i32, y: i32) -> Option<usize> {
    rects.iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

/// Computes the bounding union of all selected zone indices (for Ctrl multi-zone merging).
pub fn merge_zone_rects(rects: &[RECT], indices: &[usize]) -> Option<RECT> {
    let mut iter = indices.iter().filter_map(|&i| rects.get(i).copied());
    let mut u = iter.next()?;
    for r in iter {
        u.left = u.left.min(r.left);
        u.top = u.top.min(r.top);
        u.right = u.right.max(r.right);
        u.bottom = u.bottom.max(r.bottom);
    }
    Some(u)
}

/// Cycles to the next SnapZones layout in memory (and persists active_layout to Config).
pub fn cycle_layout() -> usize {
    let mut cfg = winrust_common::config::load();
    let count = if cfg.window_kit.layouts.is_empty() { builtin_presets().len() } else { cfg.window_kit.layouts.len() };
    let next = (ACTIVE_IDX.get() + 1) % count.max(1);
    ACTIVE_IDX.set(next);
    cfg.window_kit.active_layout = next;
    let _ = winrust_common::config::save(&cfg);
    next
}

pub fn sync_from_config() {
    let cfg = winrust_common::config::load();
    let count = if cfg.window_kit.layouts.is_empty() { builtin_presets().len() } else { cfg.window_kit.layouts.len() };
    ACTIVE_IDX.set(cfg.window_kit.active_layout % count.max(1));
}

unsafe fn monitor_work_at_cursor() -> Option<(POINT, RECT)> {
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return None;
    }
    Some((pt, mi.rcWork))
}

unsafe extern "system" fn sz_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hw, &mut ps);
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(hw, &mut cr);
            let (mem, bmp) = (CreateCompatibleDC(dc), CreateCompatibleBitmap(dc, cr.right, cr.bottom));
            let ob = SelectObject(mem, bmp);

            let pal = winrust_common::style::pal();
            // Transparent chroma-key background (RGB(1, 2, 3)) so non-zone spaces stay completely click-through/clear
            let key_bg = CreateSolidBrush(0x0003_0201);
            FillRect(mem, &cr, key_bg);
            DeleteObject(key_bg);

            let work = SZ_MON_WORK.get();
            let rects = SZ_RECTS.with_borrow(|v| v.clone());
            let selected = SZ_SELECTED.with_borrow(|v| v.clone());

            let f = CreateFontW(-super::sc(18), 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, super::wide(winrust_common::style::ui_face()).as_ptr());
            let of = SelectObject(mem, f);
            SetBkMode(mem, TRANSPARENT as i32);

            let idle_fill = winrust_common::style::mix(pal.bg, pal.text, 0.08);
            let sel_fill = winrust_common::style::mix(pal.bg, pal.accent, 0.35);

            for (i, zr) in rects.iter().enumerate() {
                let local = RECT {
                    left: zr.left - work.left + 4,
                    top: zr.top - work.top + 4,
                    right: zr.right - work.left - 4,
                    bottom: zr.bottom - work.top - 4,
                };
                if local.right <= local.left || local.bottom <= local.top {
                    continue;
                }
                let is_sel = selected.contains(&i);
                super::fill(mem, local, if is_sel { pal.accent } else { pal.line }, super::sc(10));
                let inner = RECT { left: local.left + 2, top: local.top + 2, right: local.right - 2, bottom: local.bottom - 2 };
                super::fill(mem, inner, if is_sel { sel_fill } else { idle_fill }, super::sc(8));
                let label = format!("{}", i + 1);
                super::text(mem, &label, inner, if is_sel { pal.text } else { pal.dim }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }

            // Merged union outline if Ctrl selected > 1 zone
            if selected.len() > 1 {
                if let Some(u) = merge_zone_rects(&rects, &selected) {
                    let local_u = RECT { left: u.left - work.left, top: u.top - work.top, right: u.right - work.left, bottom: u.bottom - work.top };
                    let b = CreateSolidBrush(pal.accent);
                    FrameRect(mem, &local_u, b);
                    DeleteObject(b);
                }
            }

            SelectObject(mem, of);
            DeleteObject(f);
            BitBlt(dc, 0, 0, cr.right, cr.bottom, mem, 0, 0, SRCCOPY);
            SelectObject(mem, ob);
            DeleteObject(bmp);
            DeleteDC(mem);
            EndPaint(hw, &ps);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hw, msg, wp, lp)
}

unsafe fn ensure_overlay() -> HWND {
    let cur = SZ_OV.get();
    if !cur.is_null() && IsWindow(cur) != 0 {
        return cur;
    }
    let inst = GetModuleHandleW(null());
    let cls = super::wide("WinRustSnapZones");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(sz_proc),
        hInstance: inst,
        lpszClassName: cls.as_ptr(),
        ..std::mem::zeroed()
    };
    RegisterClassW(&wc);
    let hw = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        cls.as_ptr(),
        super::wide("SnapZones").as_ptr(),
        WS_POPUP,
        0,
        0,
        100,
        100,
        null_mut(),
        null_mut(),
        inst,
        null(),
    );
    if !hw.is_null() {
        SetLayeredWindowAttributes(hw, 0x0003_0201, 200, LWA_COLORKEY | LWA_ALPHA);
        SZ_OV.set(hw);
    }
    hw
}

pub unsafe fn hide_visual() {
    let cur = SZ_OV.get();
    if !cur.is_null() && IsWindow(cur) != 0 {
        ShowWindow(cur, SW_HIDE);
    }
}

pub unsafe fn hide() {
    hide_visual();
    SZ_SELECTED.with_borrow_mut(|s| s.clear());
}

pub fn has_active() -> bool {
    SZ_RECTS.with_borrow(|rects| SZ_SELECTED.with_borrow(|sel| merge_zone_rects(rects, sel).is_some()))
}

/// Updates SnapZones overlay when Shift is held during drag; returns target RECT if a zone is active.
pub unsafe fn tick_drag(drag_win: HWND, shift_held: bool, ctrl_held: bool) -> Option<RECT> {
    let cfg = winrust_common::config::load();
    if !cfg.window_kit.snap_zones_enabled || !shift_held {
        hide();
        return None;
    }
    let Some((pt, work)) = monitor_work_at_cursor() else {
        hide();
        return None;
    };
    let layout = resolve_active_layout(&cfg.window_kit.layouts, ACTIVE_IDX.get());
    let rects = resolve_zones(&layout, work);
    let hit = zone_at(&rects, pt.x, pt.y);

    let changed = SZ_MON_WORK.get().left != work.left
        || SZ_MON_WORK.get().right != work.right
        || SZ_RECTS.with_borrow(|v| v.len() != rects.len())
        || SZ_LAYOUT_NAME.with_borrow(|n| *n != layout.name);

    SZ_MON_WORK.set(work);
    SZ_RECTS.set(rects.clone());
    SZ_LAYOUT_NAME.set(layout.name.clone());

    let mut sel_changed = false;
    SZ_SELECTED.with_borrow_mut(|sel| {
        if let Some(zi) = hit {
            if ctrl_held {
                if !sel.contains(&zi) {
                    sel.push(zi);
                    sel_changed = true;
                }
            } else if sel.as_slice() != [zi] {
                sel.clear();
                sel.push(zi);
                sel_changed = true;
            }
        } else if !ctrl_held && !sel.is_empty() {
            sel.clear();
            sel_changed = true;
        }
    });

    let ov = ensure_overlay();
    if !ov.is_null() {
        let was_vis = IsWindowVisible(ov) != 0;
        if !was_vis || changed {
            SetWindowPos(ov, drag_win, work.left, work.top, work.right - work.left, work.bottom - work.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            InvalidateRect(ov, null(), 0);
        } else if sel_changed {
            InvalidateRect(ov, null(), 0);
        }
    }

    SZ_SELECTED.with_borrow(|sel| merge_zone_rects(&rects, sel))
}

/// Applies pending SnapZones drop if active; returns true if snapped.
pub unsafe fn apply_drop(w: HWND) -> bool {
    let target = SZ_RECTS.with_borrow(|rects| SZ_SELECTED.with_borrow(|sel| merge_zone_rects(rects, sel)));
    hide();
    let Some(target) = target else { return false };
    snap_to_rect(w, target);
    true
}

/// Snaps `w` to `zone_idx` (0-based) of active layout on its current monitor.
pub unsafe fn snap_window_to_zone(w: HWND, zone_idx: usize) {
    if w.is_null() || IsWindow(w) == 0 {
        return;
    }
    let cfg = winrust_common::config::load();
    if !cfg.window_kit.snap_zones_enabled {
        return;
    }
    let mon = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return;
    }
    let layout = resolve_active_layout(&cfg.window_kit.layouts, ACTIVE_IDX.get());
    let rects = resolve_zones(&layout, mi.rcWork);
    if let Some(&target) = rects.get(zone_idx) {
        snap_to_rect(w, target);
    }
}

unsafe fn snap_to_rect(w: HWND, target: RECT) {
    if IsZoomed(w) != 0 {
        ShowWindow(w, SW_RESTORE);
    }
    let vis = super::frame(w);
    let mut raw: RECT = std::mem::zeroed();
    let dst = if GetWindowRect(w, &mut raw) != 0 {
        super::snap::compensate_frame(target, raw, vis)
    } else {
        target
    };
    SetWindowPos(w, null_mut(), dst.left, dst.top, dst.right - dst.left, dst.bottom - dst.top, SWP_NOZORDER | SWP_NOACTIVATE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::config::SnapZoneRect;

    #[test]
    fn resolve_zones_splits_and_insets_cleanly() {
        let layout = SnapLayout {
            name: "Split".into(),
            zones: vec![
                SnapZoneRect { x: 0.0, y: 0.0, w: 0.5, h: 1.0 },
                SnapZoneRect { x: 0.5, y: 0.0, w: 0.5, h: 1.0 },
            ],
        };
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
        let rects = resolve_zones(&layout, work);
        assert_eq!(rects.len(), 2);
        assert_eq!((rects[0].left, rects[0].top, rects[0].right, rects[0].bottom), (8, 8, 956, 1024));
        assert_eq!((rects[1].left, rects[1].top, rects[1].right, rects[1].bottom), (964, 8, 1912, 1024));
        assert_eq!(zone_at(&rects, 100, 100), Some(0));
        assert_eq!(zone_at(&rects, 1200, 100), Some(1));
        assert_eq!(zone_at(&rects, 960, 100), None);
    }

    #[test]
    fn merge_zone_rects_combines_adjacent_zones() {
        let r0 = RECT { left: 10, top: 10, right: 400, bottom: 500 };
        let r1 = RECT { left: 410, top: 10, right: 800, bottom: 500 };
        let u = merge_zone_rects(&[r0, r1], &[0, 1]).unwrap();
        assert_eq!((u.left, u.top, u.right, u.bottom), (10, 10, 800, 500));
    }
}
