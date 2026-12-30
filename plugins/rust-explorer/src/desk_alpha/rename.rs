//! The desktop's inline rename box in live layered mode: SysListView32's EDIT control is a child of the layered
//! desktop list and the compositor draws its text itself. The box follows the desktop label's own wrap width and
//! GDI font (the same `wrap_label` / label mask code), wraps the whole name instead of forcing one line, and is
//! centred on the icon; the native EDIT is kept on the same rect so clicks and arrow keys line up with the text.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use super::font::desktop_logfont_for_dpi;
use crate::w;
use std::{cell::{Cell, RefCell}, ptr};

thread_local! {
    /// The EDIT control's font (same face/size as the drawn desktop labels); replaced on the next rename.
    static EDIT_FONT: Cell<isize> = const { Cell::new(0) };
    /// The drawn/client rect of the rename box: the list view may move its EDIT child while typing, so the
    /// compositor draws the box at this fixed rect and puts the native EDIT back on it.
    static BOX: RefCell<Option<RECT>> = const { RefCell::new(None) };
    /// (icon centre x, label top, label wrap width, desktop width, monitor DPI) of the item being renamed.
    static ANCHOR: RefCell<Option<(i32, i32, i32, i32, u32)>> = const { RefCell::new(None) };
    static BLINK_ON: Cell<bool> = const { Cell::new(true) };
    static BLINK_TIMER: Cell<bool> = const { Cell::new(false) };
}

pub(super) const BLINK_TIMER_ID: usize = 0x0D57;
const BLINK_MS: u32 = 530;

pub(super) fn box_rect() -> Option<RECT> { BOX.with_borrow(|b| *b) }
pub(super) fn anchor_dpi() -> u32 { ANCHOR.with_borrow(|a| a.map_or_else(crate::ui::dpi_default, |(_, _, _, _, dpi)| dpi)) }
pub(super) fn blink_on() -> bool { BLINK_ON.get() }
pub(super) fn blink_toggle() { BLINK_ON.set(!BLINK_ON.get()); }
pub(crate) fn reset_blink() { BLINK_ON.set(true); }
pub(super) unsafe fn blink_start(list: HWND) {
    if !BLINK_TIMER.replace(true) {
        BLINK_ON.set(true);
        SetTimer(list, BLINK_TIMER_ID, BLINK_MS, None);
    }
}
pub(super) unsafe fn blink_stop(list: HWND) {
    if BLINK_TIMER.replace(false) { KillTimer(list, BLINK_TIMER_ID); }
    BOX.with_borrow_mut(|b| *b = None);
    ANCHOR.with_borrow_mut(|a| *a = None);
}

unsafe fn box_for(lines: i32, line_h: i32) -> Option<RECT> {
    let (cx, lbl_top, max_lbl_w, cw, _) = ANCHOR.with_borrow(|a| *a)?;
    let (pad_x, pad_y) = (crate::ui::sc(8).max(6), crate::ui::sc(4).max(2));
    let box_w = (max_lbl_w + pad_x * 2).max(crate::ui::sc(64));
    let box_h = (line_h * lines.max(1) + pad_y * 2).max(crate::ui::sc(24));
    let left = (cx - box_w / 2).clamp(crate::ui::sc(4), (cw - box_w - crate::ui::sc(4)).max(crate::ui::sc(4)));
    let top = (lbl_top - pad_y).max(crate::ui::sc(2));
    let r = RECT { left, top, right: left + box_w, bottom: top + box_h };
    BOX.with_borrow_mut(|b| *b = Some(r));
    Some(r)
}

/// Recomputes the box for the current text (it grows by a line when the name wraps further) and returns it.
pub(super) unsafe fn box_for_text(text: &str) -> Option<RECT> {
    let (_, _, max_lbl_w, _, dpi) = ANCHOR.with_borrow(|a| *a)?;
    let layout = super::edit_box::layout_edit_text(text, max_lbl_w, dpi)?;
    box_for(layout.lines.len() as i32, layout.line_h)
}

/// True when the drawn snapshot's anchor for `item` disagrees with the list's live icon centre: the snapshot
/// predates a reload, so the anchor belongs to another icon and the box would open there.
/// Compared on both centre axes: a reload can shift rows within the same desktop column, where `cx` alone
/// still agrees and the box would open on another row.
fn anchor_is_stale(items: &[ItemLayout], item: usize, live: Option<(i32, i32)>, icon_px: i32) -> bool {
    match items.iter().find(|it| it.idx == item) {
        Some(it) => live.is_none_or(|(cx, cy)| (it.cx - cx).abs() > 1 || (it.iy + icon_px / 2 - cy).abs() > 1),
        None => true,
    }
}

/// Places the rename EDIT control over the desktop label: full displayed name, centred on the icon, wrapped to the
/// label's own width (like the label), and remembers its rect so the list view cannot shrink or move it while typing.
pub(crate) unsafe fn begin_rename(list: HWND, edit: HWND, item: usize, is_dir: bool, name: &str) {
    let shown = crate::shown_name(name, true);
    // fill posts WM_DESK_RENDER (async) while the new-item flow opens the edit at once, so the drawn snapshot can
    // still hold the pre-reload rows: the anchor found for `item` is then another icon's place, and the box opened
    // there while the file itself appeared at its new cell. Rebuild the layout when it disagrees with the live
    // list; if that cannot run, fall back to the native item rect like a missing anchor would.
    let mut lr = RECT { left: LVIR_ICON as i32, ..std::mem::zeroed() };
    let live = (SendMessageW(list, LVM_GETITEMRECT, item, &mut lr as *mut _ as isize) != 0 && lr.right > lr.left)
        .then(|| ((lr.left + lr.right) / 2, (lr.top + lr.bottom) / 2));
    let was_stale = STATE.with_borrow(|s| anchor_is_stale(&s.items, item, live, s.icon_px));
    if was_stale { super::render::render_core(list, None, None); }
    let (cw, anchor) = STATE.with_borrow(|s| {
        (s.cw.max(1), s.items.iter().find(|it| it.idx == item).filter(|it| !anchor_is_stale(std::slice::from_ref(it), item, live, s.icon_px)).map(|it| (it.cx, it.lbl_top, it.max_lbl_w, it.m.dpi)))
    });
    let dpi = anchor.map_or_else(crate::ui::dpi_default, |(_, _, _, dpi)| dpi);
    let lf = desktop_logfont_for_dpi(dpi);
    let hf = CreateFontIndirectW(&lf);
    if hf.is_null() {
        crate::ui::select_rename_stem(edit, is_dir, name);
        return;
    }
    let old = EDIT_FONT.replace(hf as isize);
    SendMessageW(edit, WM_SETFONT, hf as usize, 1);
    if old != 0 && old != hf as isize { DeleteObject(old as HGDIOBJ); }
    let (cx, lbl_top, max_lbl_w) = match anchor {
        Some((cx, top, w, _)) => (cx, top, w.max(24)),
        None => {
            let mut r = RECT { left: LVIR_ICON as i32, ..std::mem::zeroed() };
            if SendMessageW(list, LVM_GETITEMRECT, item, &mut r as *mut _ as isize) == 0 {
                (cw / 2, crate::ui::sc(40), crate::ui::sc(160))
            } else {
                ((r.left + r.right) / 2, r.bottom + crate::ui::sc(4), crate::ui::sc(160))
            }
        }
    };
    ANCHOR.with_borrow_mut(|a| *a = Some((cx, lbl_top, max_lbl_w, cw, dpi)));
    let Some(er) = box_for_text(&shown) else { return; };
    reset_blink();
    crate::ui::EDIT_ROW.set(item as isize);
    crate::ui::EDIT_RECT.set(er);
    let style = GetWindowLongPtrW(edit, GWL_STYLE);
    SetWindowLongPtrW(edit, GWL_STYLE, style & !(WS_BORDER as isize));
    let pad_x = crate::ui::sc(8).max(6);
    SendMessageW(edit, 0x00D3, 0x0003, ((pad_x & 0xFFFF) | ((pad_x & 0xFFFF) << 16)) as isize);
    SetWindowPos(edit, ptr::null_mut(), er.left, er.top, er.right - er.left, er.bottom - er.top,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    // Select only the stem of the *displayed* name, after the list view has filled the box: for `a.b.c.R` that is
    // `a.b.c` (last dot only); a name without an extension (or a folder) is selected whole.
    let stem = crate::ui::stem_utf16_len(&shown, is_dir);
    let _ = crate::wm::LABEL_FULL.post(edit as isize, (w(&shown), stem));
    HideCaret(edit);
}
/// One blink of the caret: only the box is painted again.
pub(super) unsafe fn blink_tick(list: HWND) {
    blink_toggle();
    let dirty = box_rect().map(|r| RECT { left: r.left - 2, top: r.top - 2, right: r.right + 2, bottom: r.bottom + 2 });
    super::render::render_core(list, dirty, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(idx: usize, cx: i32) -> ItemLayout {
        ItemLayout {
            idx, name: "n".into(), sys_idx: 0, link: false, badge: None, thumb_path: None, cx, iy: 10, lbl_top: 60, max_lbl_w: 68,
            tile: RECT { left: 0, top: 0, right: 76, bottom: 98 }, sel: false, drop_lit: false, clip: 0,
            m: Metrics { icon_px: 48, dpi: 96, cell_w: 76, pad_top: 6, gap: 5, pad_bot: 6, pad_x: 4, rim: 10 },
        }
    }

    #[test]
    fn a_snapshot_anchor_that_disagrees_with_the_live_icon_is_stale() {
        // The snapshot was drawn before the reload: index 1 held another icon then, and the new row took the index.
        let items = vec![drawn(0, 100), drawn(1, 300)];
        let (icon_px, cy) = (48, 10 + 48 / 2); // the fixture draws a 48 px icon on iy 10
        assert!(!anchor_is_stale(&items, 1, Some((300, cy)), icon_px), "an agreeing anchor is fresh");
        assert!(!anchor_is_stale(&items, 1, Some((301, cy)), icon_px), "within a pixel the layout agrees with itself");
        assert!(anchor_is_stale(&items, 1, Some((400, cy)), icon_px), "the live icon sits elsewhere: the anchor is another icon's place");
        assert!(anchor_is_stale(&items, 2, Some((400, cy)), icon_px), "a row the snapshot does not know (the new file) has no anchor");
        assert!(anchor_is_stale(&items, 1, None, icon_px), "no live rect to compare: never trust the snapshot");
        assert!(anchor_is_stale(&[], 0, Some((100, 34)), icon_px));
    }

    #[test]
    fn a_same_column_shifted_row_is_stale() {
        // A reload can move rows within one desktop column (the usual top-to-bottom layout): cx still agrees,
        // the vertical centre does not, and cx alone would trust the anchor of another row.
        let mut items = vec![drawn(0, 100), drawn(1, 100)];
        items[1].iy = 108; // one cell below the fixture's first-row iy of 10
        assert!(!anchor_is_stale(&items, 1, Some((100, items[1].iy + 24)), 48), "the anchor of the row that holds the icon is fresh");
        assert!(anchor_is_stale(&items, 1, Some((100, items[0].iy + 24)), 48), "same column, the live icon sits one row up: the anchor is another row's place");
        assert!(!anchor_is_stale(&items, 1, Some((100, items[1].iy + 25)), 48), "within a pixel the vertical centre agrees with itself");
        assert!(anchor_is_stale(&items, 1, Some((100, items[1].iy + 26)), 48), "two pixels off vertically is another row's place");
    }
}
