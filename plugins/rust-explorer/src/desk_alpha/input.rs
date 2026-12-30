use super::*; use super::hit::{activate_drawn, answer_hit_test, hit_item, native_hit, remap_tile_lp, right_down_drawn, right_up_on_icon}; use super::label::{mark_surface_dirty, request_render}; use super::render::{render_core};
use std::mem::size_of;
use crate::{desk, put};
use crate::wm::WM_DESK_RENDER;
use super::WM_MOUSELEAVE;

// ---------- Selection, Marquee, and Subclass ----------

pub(super) unsafe fn current_selection(list: HWND) -> Vec<usize> {
    let (mut out, mut i) = (vec![], -1isize);
    loop { i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize); if i < 0 { break; } out.push(i as usize); }
    out
}

/// Deselects everything without a repaint per item; returns what to repaint.
pub(super) unsafe fn clear_selection(list: HWND) -> RECT {
    {
        let _suppress = SuppressPostGuard::new();
        let mut it: LVITEMW = std::mem::zeroed();
        it.stateMask = LVIS_SELECTED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize);
    }
    apply_item_sel(list, |_| false, false)
}

/// Computes desktop tile selection state for a WM_LBUTTONDOWN inside the drawn Win11 tile rect
/// when the pointer misses SysListView32's narrower native icon/label hit-test box.
/// Returns `(selected_indices, new_selection_mark, collapse_to_clicked_on_release)`.
pub(super) fn tile_click_selection(current: &[usize], anchor: Option<usize>, idx: usize, ctrl: bool, shift: bool) -> (Vec<usize>, Option<usize>, bool) {
    let was_sel = current.contains(&idx);
    if shift {
        let a = anchor.unwrap_or(idx);
        let (lo, hi) = (a.min(idx), a.max(idx));
        let mut next: Vec<usize> = if ctrl { current.to_vec() } else { vec![] };
        for i in lo..=hi {
            if !next.contains(&i) { next.push(i); }
        }
        next.sort_unstable();
        (next, None, false)
    } else if ctrl {
        let mut next = current.to_vec();
        if let Some(pos) = next.iter().position(|&i| i == idx) {
            next.remove(pos);
        } else {
            next.push(idx);
            next.sort_unstable();
        }
        (next, Some(idx), false)
    } else if was_sel {
        // Keep multi-selection intact while DragDetect runs so dragging moves all selected icons.
        (current.to_vec(), None, current.len() > 1)
    } else {
        (vec![idx], Some(idx), false)
    }
}

pub(super) struct SuppressPostGuard(bool);
impl SuppressPostGuard {
    pub(super) fn new() -> Self {
        Self(SUPPRESS_POST.replace(true))
    }
}
impl Drop for SuppressPostGuard {
    fn drop(&mut self) {
        SUPPRESS_POST.set(self.0);
    }
}

pub(super) unsafe fn apply_selection(list: HWND, next: &[usize], focus: usize, mark: Option<usize>) {
    let _suppress = SuppressPostGuard::new();
    let mut clear: LVITEMW = std::mem::zeroed();
    clear.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    put(list, LVM_SETITEMSTATE, usize::MAX, &clear as *const _ as isize);
    let mut sel: LVITEMW = std::mem::zeroed();
    sel.stateMask = LVIS_SELECTED;
    sel.state = LVIS_SELECTED;
    for &i in next {
        put(list, LVM_SETITEMSTATE, i, &sel as *const _ as isize);
    }
    let mut foc: LVITEMW = std::mem::zeroed();
    foc.stateMask = LVIS_FOCUSED;
    foc.state = LVIS_FOCUSED;
    put(list, LVM_SETITEMSTATE, focus, &foc as *const _ as isize);
    if let Some(m) = mark {
        put(list, LVM_SETSELECTIONMARK, 0, m as isize);
    }
}

/// Handles a click in the extra Win11 tile area without forging WM_LBUTTONDOWN coordinates:
/// passing a remapped icon center to SysListView32 poisons its internal DragDetect (any 1 px
/// jitter relative to the real cursor immediately fires LVN_BEGINDRAG and eats double-clicks).
/// Intentional trade-off: returning 0 from WM_LBUTTONDOWN without forwarding means slow-clicking
/// an already-selected item in the extra tile margin won't start inline rename (LVS_EDITLABELS);
/// clicking the label directly or pressing F2 still does.
unsafe fn tile_lbutton_down(h: HWND, wp: WPARAM, pt: POINT, idx: usize) {
    use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT};
    SetFocus(h);
    let ctrl = (wp & MK_CONTROL.0 as usize) != 0;
    let shift = (wp & MK_SHIFT.0 as usize) != 0;
    let cur = current_selection(h);
    let raw_mark = put(h, LVM_GETSELECTIONMARK, 0, 0);
    let anchor = if raw_mark >= 0 {
        Some(raw_mark as usize)
    } else {
        usize::try_from(put(h, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize)).ok()
    };
    let (next, mark, collapse_on_click) = tile_click_selection(&cur, anchor, idx, ctrl, shift);
    let can_drag = next.contains(&idx);
    if next != cur || mark.is_some() {
        apply_selection(h, &next, idx, mark);
    } else {
        let mut foc: LVITEMW = std::mem::zeroed();
        foc.stateMask = LVIS_FOCUSED;
        foc.state = LVIS_FOCUSED;
        put(h, LVM_SETITEMSTATE, idx, &foc as *const _ as isize);
    }
    request_render(h);
    if !can_drag { return; }
    let mut screen_pt = pt;
    let dragged = ClientToScreen(h, &mut screen_pt) != 0 && DragDetect(h, screen_pt) != 0;
    // DragDetect runs a nested modal loop during which the window can close or items can reload.
    if IsWindow(h) == 0 { return; }
    let count = put(h, LVM_GETITEMCOUNT, 0, 0);
    if count <= 0 || idx >= count as usize {
        request_render(h);
        return;
    }
    if dragged {
        let parent = GetParent(h);
        if !parent.is_null() {
            let mut nmlv: NMLISTVIEW = std::mem::zeroed();
            let id_from = GetDlgCtrlID(h) as u32 as usize;
            nmlv.hdr = NMHDR { hwndFrom: h, idFrom: id_from, code: LVN_BEGINDRAG };
            nmlv.iItem = idx as i32;
            nmlv.ptAction = pt;
            SendMessageW(parent, WM_NOTIFY, id_from, &mut nmlv as *mut _ as isize);
        }
    } else if collapse_on_click {
        apply_selection(h, &[idx], idx, Some(idx));
    }
    if IsWindow(h) != 0 {
        request_render(h);
    }
}

unsafe fn apply_item_sel(list: HWND, mut want_fn: impl FnMut(&ItemLayout) -> bool, sync_list: bool) -> RECT {
    let (mut changes, mut dirty) = (vec![], RECT { left: 0, top: 0, right: 0, bottom: 0 });
    STATE.with_borrow_mut(|s| {
        let (cw, ch) = (s.cw, s.ch);
        for it in s.items_mut() {
            let want = want_fn(it);
            if want != it.sel {
                dirty = rect_union(dirty, it.select(want, cw, ch));
                if sync_list { changes.push((it.idx, want)); }
            }
        }
    });
    if !changes.is_empty() {
        let _suppress = SuppressPostGuard::new();
        for (idx, want) in changes {
            let mut lvi: LVITEMW = std::mem::zeroed();
            lvi.stateMask = LVIS_SELECTED; lvi.state = if want { LVIS_SELECTED } else { 0 };
            put(list, LVM_SETITEMSTATE, idx, &lvi as *const _ as isize);
        }
    }
    dirty
}

pub(super) unsafe extern "system" fn desk_list_sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if let Some(r) = super::msg_guard::guard(m, wp, lp) { return r; }
    let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
    match m {
        WM_NCCALCSIZE => return 0, // desktop icon view spans the full virtual screen; never reserve scrollbar non-client strips
        WM_STYLECHANGING if wp == GWL_STYLE as usize => {
            let ss = &mut *(lp as *mut STYLESTRUCT);
            ss.styleNew &= !(WS_HSCROLL | WS_VSCROLL);
        }
        // the desktop's own code asks what is at a point (the context menu, a drop through hit::drop_row): on a monitor with another
        // scale that is the tile as drawn, which the list does not know
        LVM_HITTEST => if let Some(hit) = answer_hit_test(lp) { return hit; },
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            // Always render with a fresh snapshot (dirty_opt = None -> need_full): a partial rcPaint used stale `items`
            // positions, and live mode validated before an early-return render that drew nothing, so icons vanished.
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(h, &mut ps);
            if LIVE_MODE.get() { EndPaint(h, &ps); render_core(h, None, None); }
            else {
                if !hdc.is_null() { render_core(h, None, Some(hdc)); }
                EndPaint(h, &ps);
            }
            return 0;
        }
        WM_PRINTCLIENT if !LIVE_MODE.get() => { if !(wp as HDC).is_null() { render_core(h, None, Some(wp as HDC)); } return 0; }
        WM_DESK_RENDER => { STATE.with_borrow_mut(|s| s.pending = false); render_core(h, None, None); return 0; }
        m if m == crate::rowicons::WM_ICON => { crate::rowicons::drain(h); return 0; }
        WM_TIMER if wp == crate::rowicons::DRAIN_TIMER => { crate::rowicons::drain(h); return 0; }
        WM_TIMER if wp == super::rename::BLINK_TIMER_ID => { super::rename::blink_tick(h); return 0; }
        WM_SIZE => { let r = DefSubclassProc(h, m, wp, lp); mark_surface_dirty(); render_core(h, None, None); return r; }
        WM_LBUTTONDOWN => {
            crate::fences::clear_selections(); let hit = hit_item(h, pt); // clicking the desktop or one of its icons cancels fence highlights
            if hit < 0 {
                SetFocus(h); SetCapture(h);
                let keep = GetKeyState(VK_CONTROL as i32) < 0 || GetKeyState(VK_SHIFT as i32) < 0;
                let base = if keep { current_selection(h) } else { vec![] };
                let mut dirty = if keep { RECT { left: 0, top: 0, right: 0, bottom: 0 } } else { clear_selection(h) };
                if let Some(hr) = STATE.with_borrow_mut(|s| { let old = s.hot; s.marquee = Some((pt, pt)); s.marquee_base = base; s.hot = -1; s.items.iter().find(|it| it.idx as isize == old).map(|it| rect_inflate(it.tile, 6)) }) {
                    dirty = rect_union(dirty, hr);
                }
                if !rect_empty(dirty) { render_core(h, Some(dirty), None); }
                return 0;
            }
            if native_hit(h, pt) == hit {
                let r = DefSubclassProc(h, m, wp, lp);
                request_render(h);
                return r;
            }
            tile_lbutton_down(h, wp, pt, hit as usize);
            return 0;
        }
        WM_LBUTTONDBLCLK => {
            let hit = hit_item(h, pt);
            if hit < 0 || activate_drawn(h, pt, hit) { return 0; }
            let r = DefSubclassProc(h, m, wp, remap_tile_lp(h, lp, hit));
            request_render(h);
            return r;
        }
        WM_RBUTTONDOWN => {
            crate::fences::clear_selections(); let hit = hit_item(h, pt);
            if right_down_drawn(h, pt, hit) { return 0; }
            let r = DefSubclassProc(h, m, wp, if hit >= 0 { remap_tile_lp(h, lp, hit) } else { lp });
            request_render(h);
            return r;
        }
        WM_MOUSEMOVE => {
            let step = STATE.with_borrow_mut(|s| s.marquee.as_mut().map(|(st, cur)| { let old = norm_rect(*st, *cur); *cur = pt; (old, norm_rect(*st, pt), s.marquee_base.clone()) }));
            if let Some((old_r, new_r, base)) = step {
                let d = rect_union(rect_union(rect_inflate(old_r, 3), rect_inflate(new_r, 3)), apply_item_sel(h, |it| rects_intersect(new_r, it.tile) || base.contains(&it.idx), true));
                render_core(h, Some(d), None);
                return 0;
            }
            let i = hit_item(h, pt);
            let hover_d = STATE.with_borrow_mut(|s| {
                let old = s.hot;
                if old == i { return None; }
                s.hot = i;
                let mut d = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                for t in [old, i] { if let Some(it) = s.items.iter().find(|it| it.idx as isize == t) { d = rect_union(d, rect_inflate(it.tile, 6)); } }
                Some(d)
            });
            if let Some(d) = hover_d {
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
                if !rect_empty(d) { render_core(h, Some(d), None); }
            }
            return DefSubclassProc(h, m, wp, lp);
        }
        WM_MOUSELEAVE => {
            if let Some(d) = STATE.with_borrow_mut(|s| { let old = s.hot; s.hot = -1; s.items.iter().find(|it| it.idx as isize == old).map(|it| rect_inflate(it.tile, 6)) }) {
                render_core(h, Some(d), None);
            }
            return DefSubclassProc(h, m, wp, lp);
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if let Some((a, b)) = STATE.with_borrow_mut(|s| { s.marquee_base.clear(); s.marquee.take() }) {
                if m == WM_LBUTTONUP && GetCapture() == h { ReleaseCapture(); }
                render_core(h, Some(rect_inflate(norm_rect(a, b), 4)), None);
                return 0;
            }
            let r = DefSubclassProc(h, m, wp, lp); request_render(h); return r;
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            if let Some((a, b)) = STATE.with_borrow_mut(|s| { s.marquee_base.clear(); s.marquee.take() }) {
                if GetCapture() == h { ReleaseCapture(); }
                render_core(h, Some(rect_inflate(norm_rect(a, b), 4)), None);
                return 0;
            }
        }
        // a press between the tiles that ended on an icon: no menu. On empty space the release makes the menu, as anywhere on the desktop
        WM_RBUTTONUP if right_up_on_icon(h, pt) => return 0,
        WM_RBUTTONUP | WM_SETFOCUS | WM_KILLFOCUS | WM_KEYDOWN | WM_CHAR => { let r = DefSubclassProc(h, m, wp, lp); request_render(h); return r; }
        _ => {}
    }
    let _ = desk::dragging();
    DefSubclassProc(h, m, wp, lp)
}
