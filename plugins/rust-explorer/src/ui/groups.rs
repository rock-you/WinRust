#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::cell::Cell;

/// `LVM_GETGROUPRECT` `prc->top` selectors (`commctrl.h`).
const LVGGR_GROUP: i32 = 0;
const LVGGR_HEADER: i32 = 1;

/// One heading band in client coordinates: `(bucket, clamped hit/visible rect, logical full height, folded)`.
type HeadingBand = (usize, RECT, i32, bool);

/// Cached grouped heading layout for one `glist` state snapshot.
struct HeadingCache {
    key: (isize, i32, i32, i32, u32, u32), // (hwnd, origin_y, cr.right, cr.bottom, native_view, gen)
    bands: Vec<HeadingBand>,
}

thread_local! {
    static HEADING_GEN: Cell<u32> = const { Cell::new(1) };
    static HEADING_CACHE: RefCell<Option<HeadingCache>> = const { RefCell::new(None) };
    pub(crate) static COL_W: Cell<[i32; 4]> = const { Cell::new([0; 4]) }; // current widths of Date modified, Type, Size, Availability (0: not measured yet)
    pub(crate) static COL_MIN: Cell<[i32; 4]> = const { Cell::new([0; 4]) }; // their smallest widths: the header and the widest value must fit
}

/// Invalidates cached grouped heading geometry (group fold/unfold, rebuild, view/DPI/style change).
pub(crate) fn invalidate_heading_cache() {
    HEADING_GEN.set(HEADING_GEN.get().wrapping_add(1).max(1));
    HEADING_CACHE.with_borrow_mut(|c| *c = None);
}

/// True when `list`'s actual native ListView mode is Small Icons (never trusts a stale global atomic mid-transition).
pub(crate) unsafe fn is_small_native(list: HWND) -> bool {
    SendMessageW(list, LVM_GETVIEW, 0, 0) as u32 == LV_VIEW_SMALLICON
}

/// Queries the native heading rectangle of group `b + 1` via `LVGGR_HEADER` (accurate for both expanded and collapsed
/// groups), falling back to `LVGGR_GROUP` if `LVGGR_HEADER` fails.
unsafe fn native_group_header(list: HWND, b: usize) -> Option<(RECT, bool)> {
    let mut r: RECT = std::mem::zeroed();
    r.top = LVGGR_HEADER;
    if SendMessageW(list, LVM_GETGROUPRECT, b + 1, &mut r as *mut _ as isize) != 0 && r.bottom > r.top {
        return Some((r, true));
    }
    r = std::mem::zeroed();
    r.top = LVGGR_GROUP;
    (SendMessageW(list, LVM_GETGROUPRECT, b + 1, &mut r as *mut _ as isize) != 0).then_some((r, false))
}

/// The grouped view's pictures are padded by a DPI-scaled amount, so its image list follows the DPI. A new list
/// replaces the old one: `reset_thumbs` has the rows ask again.
pub(crate) unsafe fn resize_group_images() {
    let (himl, glist) = ST.with_borrow(|s| (s.ghiml, s.glist));
    let (mut cx, mut cy) = (0, 0);
    let (w, h) = (thumb(), thumb() + sc(GROUP_HEAD_PAD));
    if himl == 0 || ImageList_GetIconSize(himl as _, &mut cx, &mut cy) == 0 || (cx, cy) == (w, h) { return; }
    let _g = overlays::layout_guard(glist);
    let new = crate::replace_normal_imagelist(glist, himl, w, h);
    ST.with_borrow_mut(|s| s.ghiml = new);
    invalidate_heading_cache();
    reset_thumbs();
}

/// How many group numbers the grouped icon list can hold: the eight dates, or one for each type of the folder.
fn group_count() -> usize { ST.with(|c| c.try_borrow().map_or(8, |s| s.groups.len().max(8))) }

/// Sizes the native group boxes so a heading row is one ROW_H tall in large icon mode (folded or not) while Small
/// Icons keeps its compact native header height without adding extra bottom border.
pub(crate) unsafe fn fit_group_metrics(list: HWND) {
    let _g = overlays::layout_guard(list);
    let small = is_small_native(list);
    let mut band = 0;
    for b in 0..group_count() {
        let mut g: LVGROUP = std::mem::zeroed();
        g.cbSize = size_of::<LVGROUP>() as u32;
        g.mask = LVGF_ITEMS;
        g.iGroupId = b as i32 + 1;
        if SendMessageW(list, LVM_GETGROUPINFO, b + 1, &mut g as *mut _ as isize) < 0 { continue; }
        if let Some((hr, true)) = native_group_header(list, b) {
            band = hr.bottom - hr.top;
            break;
        }
        if g.cItems == 0 { continue; }
        let mut r: RECT = std::mem::zeroed();
        r.top = LVGGR_GROUP;
        if SendMessageW(list, LVM_GETGROUPRECT, b + 1, &mut r as *mut _ as isize) == 0 { continue; }
        let mut ir = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
        if SendMessageW(list, LVM_GETITEMRECT, g.iFirstItem as usize, &mut ir as *mut _ as isize) != 0 && ir.top > r.top {
            band = ir.top - r.top;
            break;
        }
    }
    if band <= 0 { band = HDR_H.get(); }
    if band <= 0 { return; }
    HDR_H.set(band);
    let bg = listbg();
    let mut gm: LVGROUPMETRICS = std::mem::zeroed();
    gm.cbSize = size_of::<LVGROUPMETRICS>() as u32;
    gm.mask = LVGMF_BORDERSIZE | LVGMF_BORDERCOLOR;
    gm.Bottom = if small { 0 } else { (sc(ROW_H) - band).max(0) as u32 };
    (gm.crLeft, gm.crTop, gm.crRight, gm.crBottom) = (bg, bg, bg, bg);
    SendMessageW(list, LVM_SETGROUPMETRICS, 0, &gm as *const _ as isize);
    invalidate_heading_cache();
}

/// Computes every group heading's full-width rectangle (`0..cr.right`, covering the native right-edge chevron) and
/// logical unclipped height using `LVM_GETGROUPRECT(LVGGR_HEADER)` and the list's actual native view mode.
unsafe fn compute_heading_bands(list: HWND) -> Vec<HeadingBand> {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    if cr.right <= 0 || cr.bottom <= 0 { return Vec::new(); }
    let small = is_small_native(list);
    let mut header_h = HDR_H.get();
    let fallback = if header_h > 0 { header_h } else { sc(26) };
    let mut found: Vec<(usize, i32, bool, i32)> = Vec::new(); // (bucket, top, folded, natural_bottom)
    for b in 0..group_count() {
        let mut g: LVGROUP = std::mem::zeroed();
        g.cbSize = size_of::<LVGROUP>() as u32;
        g.mask = LVGF_STATE | LVGF_ITEMS;
        g.stateMask = LVGS_COLLAPSED;
        g.iGroupId = b as i32 + 1;
        if SendMessageW(list, LVM_GETGROUPINFO, b + 1, &mut g as *mut _ as isize) < 0 { continue; }
        let Some((hr, exact_hdr)) = native_group_header(list, b) else { continue };
        let folded = g.state & LVGS_COLLAPSED != 0;
        let bottom = if exact_hdr {
            header_h = hr.bottom - hr.top;
            hr.bottom
        } else {
            let mut item_top = None;
            if !folded && g.cItems > 0 {
                let mut ir = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
                if SendMessageW(list, LVM_GETITEMRECT, g.iFirstItem as usize, &mut ir as *mut _ as isize) != 0 && ir.bottom > ir.top && ir.top > hr.top {
                    item_top = Some(ir.top);
                    header_h = ir.top - hr.top;
                }
            }
            item_top.unwrap_or(hr.top + fallback)
        };
        if bottom > hr.top { found.push((b, hr.top, folded, bottom)); }
    }
    if header_h <= 0 { header_h = sc(26); }
    HDR_H.set(header_h);
    // Small icons have no GROUP_HEAD_PAD transparent top padding, so keep their exact native header height.
    // Large grouped thumbnails pad each picture by GROUP_HEAD_PAD, accommodating ROW_H cleanly.
    let target_h = if small { header_h } else { sc(ROW_H).max(header_h) };
    found.sort_by_key(|f| f.1);
    let mut out = Vec::with_capacity(found.len());
    for i in 0..found.len() {
        let (b, top, folded, natural) = found[i];
        let next_top = found.get(i + 1).map_or(i32::MAX, |n| n.1);
        let full_bottom = if small {
            natural.min(next_top)
        } else {
            (top + target_h).min(next_top).max(natural.min(next_top))
        };
        let full_h = (full_bottom - top).max(0);
        let vis_bottom = full_bottom.min(cr.bottom);
        if full_h > 0 && vis_bottom > 0 && top < cr.bottom {
            out.push((b, rc(0, top, cr.right, vis_bottom), full_h, folded));
        }
    }
    out
}

unsafe fn heading_cache_key(list: HWND) -> (isize, i32, i32, i32, u32, u32) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    let mut origin = POINT { x: 0, y: 0 };
    SendMessageW(list, LVM_GETORIGIN, 0, &mut origin as *mut _ as isize);
    (list as isize, origin.y, cr.right, cr.bottom, SendMessageW(list, LVM_GETVIEW, 0, 0) as u32, HEADING_GEN.get())
}

/// Returns cached heading bands for `WM_MOUSEMOVE` hit-testing, or recomputes and stores fresh bands when `refresh`.
unsafe fn heading_bands(list: HWND, refresh: bool) -> Vec<HeadingBand> {
    let key = heading_cache_key(list);
    if !refresh && let Some(hit) = HEADING_CACHE.with_borrow(|c| c.as_ref().filter(|c| c.key == key).map(|c| c.bands.clone())) {
        return hit;
    }
    let bands = compute_heading_bands(list);
    HEADING_CACHE.with_borrow_mut(|c| *c = Some(HeadingCache { key, bands: bands.clone() }));
    bands
}

/// Returns each visible heading as `(group bucket, full-width heading rect, folded)`.
#[cfg(test)]
pub(crate) unsafe fn icon_heading_bands(list: HWND) -> Vec<(usize, RECT, bool)> {
    heading_bands(list, true).into_iter().map(|(b, r, _, folded)| (b, r, folded)).collect()
}

/// Builds the heading rows from the groups' boxes: `found` holds `(bucket, group top, folded, band bottom)` in any
/// order. Each row starts at its group's top and is one `row_h` tall, clamped by the next group and the view's bottom.
#[cfg(test)]
pub(crate) fn heading_rows(mut found: Vec<(usize, i32, bool, i32)>, right: i32, client_bottom: i32, row_h: i32) -> Vec<(usize, RECT, bool)> {
    found.sort_by_key(|f| f.1);
    let mut out = Vec::with_capacity(found.len());
    for i in 0..found.len() {
        let (b, top, folded, natural) = found[i];
        let limit = found.get(i + 1).map_or(client_bottom, |n| n.1).min(client_bottom);
        let bottom = (top + row_h).min(limit).max(natural.min(limit));
        if bottom > top { out.push((b, rc(0, top, right, bottom), folded)); }
    }
    out
}

/// Number of the group whose heading is at client point `(x, y)` of the grouped icon list, if any.
pub(crate) unsafe fn heading_at(list: HWND, x: i32, y: i32) -> Option<usize> {
    heading_bands(list, false).into_iter().find(|(_, band, _, _)| y >= band.top && y < band.bottom && x >= band.left && x < band.right).map(|(b, _, _, _)| b)
}

/// Invalidates only the heading band of group `b` on `list` (avoids full-list repaints on heading hover changes).
pub(crate) unsafe fn invalidate_heading(list: HWND, b: isize) {
    if b < 0 || list.is_null() { return; }
    if let Some((_, r, _, _)) = heading_bands(list, false).into_iter().find(|(id, _, _, _)| *id as isize == b) {
        InvalidateRect(list, &r, 0);
    } else {
        InvalidateRect(list, ptr::null(), 0);
    }
}

/// Paints a group heading in one style for both views: a chevron (folded / unfolded), the title in the accent colour,
/// a hairline underneath and the soft hover tint. Uses the full logical heading rectangle `area` so partial clipping
/// at the viewport edge never shifts the chevron, text, or separator line during scrolling.
pub(crate) unsafe fn draw_group_heading(dc: HDC, area: RECT, title: &str, folded: bool, hot: bool) {
    let bg = listbg();
    fill_rect_solid(dc, &area, bg);
    if hot { fill(dc, area, mix(bg, pal().text, 0.055), 0); }
    SetBkMode(dc, TRANSPARENT as i32);
    let h = area.bottom - area.top;
    let x0 = area.left + sc(14);
    let glyph = kept_font(11, 400, winrust_common::style::icon_face()) as HFONT;
    let ofg = SelectObject(dc, glyph);
    text(dc, if folded { "\u{E76C}" } else { "\u{E70D}" }, rc(x0, area.top + sc(7).min((h - sc(23)).max(0)), x0 + sc(18), area.bottom), pal().dim, DT_LEFT);
    SelectObject(dc, ofg);
    let of = SelectObject(dc, list_fonts().0 as HFONT);
    text(dc, title, rc(x0 + sc(20), area.top + sc(8).min((h - sc(22)).max(0)), area.right, area.bottom), pal().accent, DT_LEFT);
    SelectObject(dc, of);
    fill(dc, rc(area.left + sc(16), area.bottom - 1, area.right - sc(16), area.bottom), pal().line, 0);
}

/// Replace the clipped portion of an expanded label with complete lines and an ellipsis.
/// The native item keeps its text for editing, tooltips and accessibility.
unsafe fn draw_bounded_label(list: HWND, cd: &NMLVCUSTOMDRAW) {
    let dc = cd.nmcd.hdc;
    let i = cd.nmcd.dwItemSpec;
    let mut label = RECT { left: LVIR_LABEL as i32, ..Default::default() };
    if SendMessageW(list, LVM_GETITEMRECT, i, &mut label as *mut _ as isize) == 0 { return; }
    let Some((_, band, _, _)) = heading_bands(list, false).into_iter()
        .find(|(_, r, _, _)| label.top < r.top && r.top < label.bottom) else { return };
    let mut name = [0u16; 260];
    let mut item: LVITEMW = std::mem::zeroed();
    item.pszText = name.as_mut_ptr();
    item.cchTextMax = name.len() as i32;
    let len = SendMessageW(list, LVM_GETITEMTEXTW, i, &mut item as *mut _ as isize);
    if len <= 0 { return; }
    let saved = SaveDC(dc);
    if saved == 0 { return; }
    SelectObject(dc, SendMessageW(list, WM_GETFONT, 0, 0) as _);
    label.bottom = band.top;
    // The draw flags can still say selected after Ctrl+Space leaves only keyboard focus.
    let selected = SendMessageW(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) as u32 & LVIS_SELECTED != 0;
    fill_rect_solid(dc, &label, card_bg(selected, false, GetFocus() == list));
    SetTextColor(dc, pal().text);
    SetBkMode(dc, TRANSPARENT as i32);
    DrawTextW(dc, name.as_ptr(), len as i32, &mut label, DT_NOPREFIX | DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
    RestoreDC(dc, saved);
}

/// Custom draw of the grouped icon list: suppresses layout/measurement notifications (`dwItemType != LVCDI_ITEMSLIST`
/// or empty rects) and active view transitions, records actually painted items during `CDDS_ITEMPREPAINT`, and draws
/// full-width custom headings + visible overlays once on the completed `CDDS_POSTPAINT`.
pub(crate) unsafe fn grouped_icons_draw(lp: LPARAM) -> LRESULT {
    let cd = &*(lp as *const NMLVCUSTOMDRAW);
    let list = cd.nmcd.hdr.hwndFrom;
    if overlays::in_layout(list) { return CDRF_DODEFAULT as isize; }
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => {
            if !overlays::list_surface(cd) { return CDRF_DODEFAULT as isize; }
            overlays::begin_paint_frame(list, cd.nmcd.hdc);
            (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize
        }
        CDDS_ITEMPREPAINT => {
            if cd.dwItemType == overlays::LVCDI_ITEM {
                overlays::record_painted_item(list, cd.nmcd.hdc, cd.nmcd.dwItemSpec);
                if cd.nmcd.uItemState & CDIS_FOCUS != 0 && SendMessageW(list, LVM_GETVIEW, 0, 0) as u32 == LV_VIEW_ICON {
                    // A focused label can grow past the next heading. Limit both the backing and the native
                    // paint to this group, keeping the usual wrapped text and the full item name (#4359).
                    let mut bounds = RECT { left: LVIR_BOUNDS as i32, ..Default::default() };
                    let i = cd.nmcd.dwItemSpec;
                    if SendMessageW(list, LVM_GETITEMRECT, i, &mut bounds as *mut _ as isize) != 0
                        && let Some((_, band, _, _)) = heading_bands(list, false).into_iter()
                            .find(|(_, r, _, _)| bounds.top < r.top && r.top < bounds.bottom)
                        && SaveDC(cd.nmcd.hdc) != 0
                    {
                        IntersectClipRect(cd.nmcd.hdc, bounds.left, bounds.top, bounds.right, band.top);
                        overlays::opaque_selected_backing(list, cd);
                        return CDRF_NOTIFYPOSTPAINT as isize;
                    }
                }
                overlays::opaque_selected_backing(list, cd);
            }
            CDRF_DODEFAULT as isize
        }
        CDDS_ITEMPOSTPAINT => {
            RestoreDC(cd.nmcd.hdc, -1);
            draw_bounded_label(list, cd);
            CDRF_DODEFAULT as isize
        }
        CDDS_POSTPAINT => {
            if !overlays::list_surface(cd) { return CDRF_DODEFAULT as isize; }
            let dc = cd.nmcd.hdc;
            let items = overlays::take_painted_items(list, dc);
            let Some(_guard) = overlays::try_enter_overlay_paint() else { return CDRF_DODEFAULT as isize };
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(list, &mut cr);
            let clip = overlays::clip_rect(dc, cr);
            #[cfg(test)]
            overlays::record_test_overlay_pass(items.len());
            let saved = SaveDC(dc);
            IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom);
            let hot = HDRHOT.get();
            for (b, vis_band, full_h, folded) in heading_bands(list, true) {
                if !overlays::rects_intersect(vis_band, clip) { continue; }
                let full_band = rc(vis_band.left, vis_band.top, vis_band.right, vis_band.top + full_h);
                let title = ST.with(|c| c.try_borrow().ok().and_then(|s| s.groups.get(b).cloned())).unwrap_or_default();
                draw_group_heading(dc, full_band, &title, folded, hot == b as isize);
            }
            overlays::fade_cut_labels(list, dc, clip, &items);
            overlays::draw_link_arrows_for(list, dc, cr, clip, false, &items);
            if !desk() && type_badges::on() { type_badges::draw_for(list, dc, cr, clip, &items); }
            checks::draw_for(list, dc, cr, clip, &items);
            RestoreDC(dc, saved);
            CDRF_DODEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}

/// An image-list icon at about 45 % strength over what is already painted (the row's background).
pub(crate) unsafe fn draw_dimmed(himl: isize, icon: i32, dc: HDC, x: i32, y: i32, w: i32, h: i32) {
    let (mdc, bmp) = (CreateCompatibleDC(dc), CreateCompatibleBitmap(dc, w, h));
    let old = SelectObject(mdc, bmp);
    BitBlt(mdc, 0, 0, w, h, dc, x, y, SRCCOPY);
    ImageList_Draw(himl as _, icon, mdc, 0, 0, ILD_TRANSPARENT);
    let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: crate::clipcue::CUT_ALPHA, AlphaFormat: 0 };
    AlphaBlend(dc, x, y, w, h, mdc, 0, 0, w, h, bf);
    SelectObject(mdc, old);
    DeleteObject(bmp);
    DeleteDC(mdc);
}
