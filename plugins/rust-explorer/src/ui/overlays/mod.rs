//! rust-explorer: custom-draw guards, painted-item tracking, and item overlays (shortcut arrows & check boxes, #2759).
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;

pub(crate) mod checks;

/// `NMLVCUSTOMDRAW.dwItemType` constants from Win32 `commctrl.h`.
pub(crate) const LVCDI_ITEM: u32 = 0x0000_0000;
pub(crate) const LVCDI_GROUP: u32 = 0x0000_0001;
pub(crate) const LVCDI_ITEMSLIST: u32 = 0x0000_0002;

thread_local! {
    static LAYOUT_DEPTH: RefCell<HashMap<isize, u32>> = RefCell::new(HashMap::new());
    static OVERLAY_ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// Balanced stack of active `(list_hwnd, hdc, painted_items)` frames so nested/reentrant paints never clobber outer frames.
    static PAINTED_FRAMES: RefCell<Vec<(isize, isize, Vec<usize>)>> = const { RefCell::new(Vec::new()) };
    #[cfg(test)]
    static TEST_OVERLAY_STATS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

#[cfg(test)]
pub(crate) fn record_test_overlay_pass(items: usize) {
    let (passes, total) = TEST_OVERLAY_STATS.get();
    TEST_OVERLAY_STATS.set((passes + 1, total + items));
}

#[cfg(test)]
pub(crate) fn take_test_overlay_stats() -> (usize, usize) {
    TEST_OVERLAY_STATS.replace((0, 0))
}

/// True when `r` has positive width and height.
#[inline]
pub(crate) fn non_empty_rect(r: RECT) -> bool { r.right > r.left && r.bottom > r.top }

/// True when two rectangles overlap with non-zero area.
#[inline]
pub(crate) fn rects_intersect(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

/// Pure predicate for a whole-list custom-draw surface notification (rejects empty-rect layout/measurement passes
/// and per-item/per-group sub-notifications that arrive outside the final double-buffered frame).
#[inline]
pub(crate) fn list_surface_rect(item_type: u32, r: RECT) -> bool {
    item_type == LVCDI_ITEMSLIST && non_empty_rect(r)
}

/// True when `cd` is a genuine whole-list paint pass (`LVCDI_ITEMSLIST` with a non-empty paint rectangle).
#[inline]
pub(crate) fn list_surface(cd: &NMLVCUSTOMDRAW) -> bool {
    list_surface_rect(cd.dwItemType, cd.nmcd.rc)
}

/// Scoped per-HWND layout guard: suppresses custom-draw overlays & group headings while the list's view mode,
/// image lists, spacing, groups, or rows are being mutated.
pub(crate) struct LayoutGuard(isize);

impl Drop for LayoutGuard {
    fn drop(&mut self) {
        if self.0 == 0 { return; }
        LAYOUT_DEPTH.with_borrow_mut(|m| {
            if let Some(d) = m.get_mut(&self.0) {
                *d = d.saturating_sub(1);
                if *d == 0 { m.remove(&self.0); }
            }
        });
    }
}

pub(crate) fn layout_guard(list: HWND) -> LayoutGuard {
    let key = list as isize;
    if key != 0 {
        LAYOUT_DEPTH.with_borrow_mut(|m| *m.entry(key).or_insert(0) += 1);
    }
    LayoutGuard(key)
}

#[inline]
pub(crate) fn in_layout(list: HWND) -> bool {
    let key = list as isize;
    key != 0 && LAYOUT_DEPTH.with_borrow(|m| m.get(&key).copied().unwrap_or(0) > 0)
}

/// Reentrancy guard preventing nested `NM_CUSTOMDRAW` callbacks triggered by item queries from recursing into overlays.
pub(crate) struct OverlayPaintGuard;

impl Drop for OverlayPaintGuard {
    fn drop(&mut self) { OVERLAY_ACTIVE.set(false); }
}

pub(crate) fn try_enter_overlay_paint() -> Option<OverlayPaintGuard> {
    if OVERLAY_ACTIVE.replace(true) { None } else { Some(OverlayPaintGuard) }
}

/// Pushes a balanced painted-item frame for `(list, dc)` during a valid `CDDS_PREPAINT`.
/// Always pushes a fresh frame (never overwrites top) so even same-DC reentrant paints stay balanced.
pub(crate) fn begin_paint_frame(list: HWND, dc: HDC) {
    let key = (list as isize, dc as isize);
    PAINTED_FRAMES.with_borrow_mut(|stack| {
        if stack.len() >= 16 { stack.remove(0); }
        stack.push((key.0, key.1, Vec::with_capacity(64)));
    });
}

/// Records `item` as painted during the active `CDDS_PREPAINT`..`CDDS_POSTPAINT` frame of `(list, dc)`.
pub(crate) fn record_painted_item(list: HWND, dc: HDC, item: usize) {
    let key = (list as isize, dc as isize);
    PAINTED_FRAMES.with_borrow_mut(|stack| {
        if let Some(frame) = stack.iter_mut().rev().find(|f| (f.0, f.1) == key) {
            frame.2.push(item);
        }
    });
}

/// Consumes and deduplicates the item indices painted in the matching `(list, dc)` frame without disturbing outer frames.
pub(crate) fn take_painted_items(list: HWND, dc: HDC) -> Vec<usize> {
    let key = (list as isize, dc as isize);
    let mut items = PAINTED_FRAMES.with_borrow_mut(|stack| {
        stack.iter().rposition(|f| (f.0, f.1) == key).map_or_else(Vec::new, |idx| stack.remove(idx).2)
    });
    if items.len() > 1 {
        items.sort_unstable();
        items.dedup();
    }
    items
}

/// Dirty clip rectangle of `dc` intersected with `cr`.
pub(crate) unsafe fn clip_rect(dc: HDC, cr: RECT) -> RECT {
    let mut cb: RECT = std::mem::zeroed();
    if GetClipBox(dc, &mut cb) != 0 && non_empty_rect(cb) {
        rc(cb.left.max(cr.left), cb.top.max(cr.top), cb.right.min(cr.right), cb.bottom.min(cr.bottom))
    } else {
        cr
    }
}

/// The square of item `i`'s picture in the icon views, while a part of it shows inside `cr`.
/// The grouped view puts transparent rows above it.
pub(super) unsafe fn picture(list: HWND, i: usize, cr: RECT) -> Option<RECT> {
    let mut r = RECT { left: LVIR_ICON as i32, ..std::mem::zeroed() };
    if SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize) == 0 { return None; }
    if r.bottom <= cr.top || r.right <= cr.left || r.top >= cr.bottom || r.left >= cr.right { return None; }
    if r.bottom - r.top > r.right - r.left + 2 { r.top = r.bottom - (r.right - r.left); }
    Some(r)
}

/// Where a details row's icon starts, from the row's left edge: after its check box, if there are any.
pub(crate) fn icon_x() -> i32 { sc(if checks::on() { 38 } else { 16 }) }

/// Draws the shortcut arrow over the painted .lnk/.url rows `items` that intersect `clip`.
pub(crate) unsafe fn draw_link_arrows_for(list: HWND, dc: HDC, cr: RECT, clip: RECT, details: bool, items: &[usize]) {
    if items.is_empty() || !non_empty_rect(clip) { return; }
    let (mut iw, mut ih) = (0, 0);
    if details {
        let himl = SendMessageW(list, LVM_GETIMAGELIST, LVSIL_SMALL as usize, 0);
        if himl != 0 { ImageList_GetIconSize(himl as _, &mut iw, &mut ih); }
        if iw <= 0 || ih <= 0 { return; }
    }
    let spacing = compact::cur();
    for &i in items {
        let link = ST.with(|c| c.try_borrow().ok().and_then(|st| {
            let r = st.rows.get(i)?;
            (!r.hdr && !(this_pc(&st.dir) && !searching()) && crate::desk_arrow::is_shortcut_name(&r.name)).then_some(())
        }).is_some());
        if !link { continue; }
        if details {
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
            if SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize) != 0 && rects_intersect(r, clip) {
                let (pt, pb) = (r.top + sc(spacing.card_top), r.bottom - sc(spacing.card_bottom));
                let px = iw.min(ih);
                crate::desk_arrow::draw_overlay(dc, r.left + icon_x(), (pt + pb - ih) / 2 + (ih - px), px);
            }
        } else if let Some(r) = picture(list, i, cr) && rects_intersect(r, clip) {
            let px = (r.right - r.left).min(r.bottom - r.top);
            if px > 0 { crate::desk_arrow::draw_overlay(dc, r.left, r.top, px); }
        }
    }
}

/// Custom-draw handler for the ungrouped icon/thumbnail/list view: ignores layout/measurement notifications and
/// active transitions, collects genuinely painted items, and paints overlays once on completed surface POSTPAINT.
pub(crate) unsafe fn icon_list_draw(cd: &NMLVCUSTOMDRAW) -> LRESULT {
    let list = cd.nmcd.hdr.hwndFrom;
    if in_layout(list) { return CDRF_DODEFAULT as isize; }
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => {
            if !list_surface(cd) { return CDRF_DODEFAULT as isize; }
            begin_paint_frame(list, cd.nmcd.hdc);
            (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize
        }
        CDDS_ITEMPREPAINT => {
            if cd.dwItemType == LVCDI_ITEM { record_painted_item(list, cd.nmcd.hdc, cd.nmcd.dwItemSpec); }
            CDRF_DODEFAULT as isize
        }
        CDDS_POSTPAINT => {
            if !list_surface(cd) { return CDRF_DODEFAULT as isize; }
            let items = take_painted_items(list, cd.nmcd.hdc);
            let Some(_guard) = try_enter_overlay_paint() else { return CDRF_DODEFAULT as isize };
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(list, &mut cr);
            let clip = clip_rect(cd.nmcd.hdc, cr);
            #[cfg(test)]
            record_test_overlay_pass(items.len());
            draw_link_arrows_for(list, cd.nmcd.hdc, cr, clip, false, &items);
            if !desk() && type_badges::on() { type_badges::draw_for(list, cd.nmcd.hdc, cr, clip, &items); }
            checks::draw_for(list, cd.nmcd.hdc, cr, clip, &items);
            if let Some(mr) = marquee_rect_for(list) { draw_marquee(cd.nmcd.hdc, cr, mr); }
            CDRF_DODEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_surface_accepts_only_nonempty_itemslist_notifications() {
        let full = rc(0, 0, 800, 600);
        let empty = rc(0, 0, 0, 0);
        assert!(list_surface_rect(LVCDI_ITEMSLIST, full));
        assert!(!list_surface_rect(LVCDI_ITEMSLIST, empty));
        assert!(!list_surface_rect(LVCDI_ITEMSLIST, rc(10, 10, 10, 50)));
        assert!(!list_surface_rect(LVCDI_ITEM, full));
        assert!(!list_surface_rect(LVCDI_ITEM, empty));
        assert!(!list_surface_rect(LVCDI_GROUP, full));
    }

    #[test]
    fn layout_guard_nests_per_hwnd_and_overlay_guard_blocks_reentrancy() {
        let a = 0x1001 as HWND;
        let b = 0x1002 as HWND;
        assert!(!in_layout(a) && !in_layout(b));
        {
            let _g1 = layout_guard(a);
            assert!(in_layout(a) && !in_layout(b));
            {
                let _g2 = layout_guard(a);
                let _gb = layout_guard(b);
                assert!(in_layout(a) && in_layout(b));
            }
            assert!(in_layout(a) && !in_layout(b));
        }
        assert!(!in_layout(a) && !in_layout(b));

        let og = try_enter_overlay_paint().expect("outer overlay pass enters");
        assert!(try_enter_overlay_paint().is_none(), "nested overlay pass is blocked");
        drop(og);
        assert!(try_enter_overlay_paint().is_some(), "re-enters cleanly after drop");
    }

    #[test]
    fn painted_frames_stay_balanced_across_nested_reentrant_paints() {
        let a = 0x2001 as HWND;
        let b = 0x2002 as HWND;
        let dc1 = 0x3001 as HDC;
        let dc2 = 0x3002 as HDC;
        begin_paint_frame(a, dc1);
        record_painted_item(a, dc1, 5);
        // Nested paint on a different DC must not clobber the outer frame.
        begin_paint_frame(a, dc2);
        record_painted_item(a, dc2, 99);
        record_painted_item(b, dc2, 77);
        assert_eq!(take_painted_items(a, dc2), [99]);
        // Nested paint on the EXACT SAME (HWND, HDC) must ALSO stay balanced without clearing the outer frame!
        begin_paint_frame(a, dc1);
        record_painted_item(a, dc1, 42);
        assert_eq!(take_painted_items(a, dc1), [42]);
        record_painted_item(a, dc1, 2);
        record_painted_item(a, dc1, 5);
        assert!(take_painted_items(b, dc1).is_empty());
        assert_eq!(take_painted_items(a, dc1), [2, 5]);
        assert!(take_painted_items(a, dc1).is_empty());
    }
}
