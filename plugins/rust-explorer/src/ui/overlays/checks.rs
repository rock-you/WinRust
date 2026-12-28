//! "Item check boxes" (#2759): a box on the selected items and the one under the pointer; a click on it adds the
//! item to the selection or takes it out, without Ctrl.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;

static ON: AtomicBool = AtomicBool::new(false);
/// Present: folder windows show check boxes, as last picked.
fn marker() -> std::path::PathBuf { crate::compact_marker().with_file_name("folder-checks") }
pub(crate) fn load() { ON.store(marker().exists(), Relaxed); }
#[cfg(test)]
pub(crate) fn set(on: bool) { ON.store(on, Relaxed); }
pub(crate) fn on() -> bool { ON.load(Relaxed) }

/// Remembers the choice for the next windows; this one shows it at once.
pub(crate) fn toggle() {
    crate::flip_marker(&marker());
    load();
    let (main, grouped) = ST.with_borrow(|st| (st.main_list, st.glist));
    for l in [main, grouped] {
        let hdr = unsafe { SendMessageW(l, LVM_GETHEADER, 0, 0) } as HWND;
        for h in [l, hdr].into_iter().filter(|h| !h.is_null()) { unsafe { InvalidateRect(h, ptr::null(), 0) }; }
    }
}

pub(crate) fn label() -> &'static str { t!("Флажки элементов", "Item check boxes", ja: "項目チェック ボックス", pt: "Caixas de seleção de item", zh: "项目复选框", es: "Casillas de elemento", de: "Elementkontrollkästchen", fr: "Cases à cocher des éléments", tr: "Öğe onay kutuları", tw: "項目核取方塊", ko: "항목 확인란", uk: "Прапорці елементів", ar: "مربعات اختيار العناصر", pl: "Pola wyboru elementów") }

const PX: i32 = 16;

/// The box of a details row that starts at `left`, on its card `pill`.
pub(crate) fn row_box(left: i32, pill: RECT) -> RECT {
    let (x, y) = (left + sc(14), (pill.top + pill.bottom - sc(PX)) / 2);
    rc(x, y, x + sc(PX), y + sc(PX))
}

/// The box of item `i` in `list`, in any view; None = it has none.
unsafe fn of(list: HWND, i: usize, cr: RECT) -> Option<RECT> {
    let file = ST.with(|c| c.try_borrow().is_ok_and(|st| (!this_pc(&st.dir) || searching()) && st.rows.get(i).is_some_and(|r| !r.hdr)));
    if !on() || !file { return None; }
    if custom_rows(list) {
        let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
        if SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize) == 0 { return None; }
        return Some(row_box(r.left, card_rect(r, fitted::rows_right(list, cr.right))));
    }
    let r = picture(list, i, cr)?;
    let (x, y) = (r.left + sc(GRID_CARD_X), r.top + sc(GRID_CARD_TOP)); // on the card: a press beside it goes to the window
    Some(rc(x, y, x + sc(PX), y + sc(PX)))
}

/// The box over the whole list, in the header `r` of the Name column; None = the list has no boxes.
pub(crate) fn all_box(r: RECT) -> Option<RECT> {
    let files = ST.with(|c| c.try_borrow().is_ok_and(|st| !this_pc(&st.dir) || searching()));
    (on() && files).then(|| row_box(r.left, r))
}

/// Whether every file and folder of `list` is selected. A group heading does not count.
pub(crate) unsafe fn all_marked(list: HWND) -> bool {
    let Some((n, headings)) = ST.with(|c| c.try_borrow().ok().map(|st| (st.rows.len(), st.rows.iter().enumerate().filter(|(_, r)| r.hdr).map(|(i, _)| i).collect::<Vec<_>>()))) else { return false };
    let marked = headings.iter().filter(|&&i| SendMessageW(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) != 0).count();
    n > headings.len() && SendMessageW(list, LVM_GETSELECTEDCOUNT, 0, 0) as usize - marked == n - headings.len()
}

/// Selects everything in `list`, or nothing.
pub(crate) unsafe fn mark_all(list: HWND, mark: bool) {
    let mut it: LVITEMW = std::mem::zeroed();
    it.stateMask = LVIS_SELECTED;
    it.state = if mark { LVIS_SELECTED } else { 0 };
    SendMessageW(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize);
}

/// A press at `pt` on the header `hdr` of `list`: true if it was on the box, which then took all or none.
pub(crate) unsafe fn press_all(list: HWND, hdr: HWND, pt: POINT) -> bool {
    let mut r: RECT = std::mem::zeroed();
    SendMessageW(hdr, HDM_GETITEMRECT, 0, &mut r as *mut _ as isize);
    let Some(r) = all_box(r).filter(|&r| near(r, pt)) else { return false };
    SetFocus(list);
    mark_all(list, !all_marked(list));
    InvalidateRect(hdr, &r, 0);
    true
}

/// A finger is not that exact.
fn near(r: RECT, pt: POINT) -> bool {
    let d = sc(3);
    pt.x >= r.left - d && pt.x < r.right + d && pt.y >= r.top - d && pt.y < r.bottom + d
}

pub(crate) unsafe fn draw(dc: HDC, r: RECT, checked: bool) {
    fill(dc, r, if checked { pal().accent } else { pal().dim }, sc(4));
    if !checked { return fill(dc, rc(r.left + 1, r.top + 1, r.right - 1, r.bottom - 1), listbg(), sc(3)); }
    let f = kept_font(11, 400, winrust_common::style::icon_face()) as HFONT;
    let old = SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT as i32);
    text(dc, "\u{E73E}", r, listbg(), DT_CENTER);
    SelectObject(dc, old);
}

/// The boxes of the painted icon-view `items`, clipped to `clip`, once the list painted them.
pub(crate) unsafe fn draw_for(list: HWND, dc: HDC, cr: RECT, clip: RECT, items: &[usize]) {
    if !on() || items.is_empty() || !non_empty_rect(clip) { return; }
    let hot = row_hot();
    for &i in items {
        let sel = SendMessageW(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) != 0;
        if !sel && hot != i as isize { continue; }
        if let Some(r) = of(list, i, cr) && rects_intersect(r, clip) { draw(dc, r, sel); }
    }
}

/// A press at `pt`: true if it was on a box, whose item then changed sides.
pub(crate) unsafe fn press(list: HWND, pt: POINT) -> bool {
    let mut ht: LVHITTESTINFO = std::mem::zeroed();
    ht.pt = pt;
    let Ok(i) = usize::try_from(SendMessageW(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize)) else { return false };
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    if !of(list, i, cr).is_some_and(|r| near(r, pt)) { return false; }
    SetFocus(list); // this also ends an open name box
    let sel = SendMessageW(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) != 0;
    let mut it: LVITEMW = std::mem::zeroed();
    it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    it.state = LVIS_FOCUSED | if sel { 0 } else { LVIS_SELECTED };
    SendMessageW(list, LVM_SETITEMSTATE, i, &it as *const _ as isize);
    SendMessageW(list, LVM_SETSELECTIONMARK, 0, i as isize);
    redraw_row(list, i as isize);
    true
}
