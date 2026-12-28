//! What is at a point of the desktop: the list's own answer and the tiles as drawn. The list has one icon size, so on a
//! monitor with another scale the two differ; there the drawn tile decides.
use super::*;
use super::input::{apply_selection, clear_selection, current_selection};
use super::label::request_render;
use super::render::render_core;

struct NativeHitGuard(bool);
impl NativeHitGuard { fn new() -> Self { Self(NATIVE_HIT.replace(true)) } }
impl Drop for NativeHitGuard { fn drop(&mut self) { NATIVE_HIT.set(self.0); } }

/// The list's own hit test: its icons at the list's one size, not the tiles as drawn.
pub(super) unsafe fn native_hit(list: HWND, pt: POINT) -> isize {
    let _native = NativeHitGuard::new();
    let mut ht: LVHITTESTINFO = std::mem::zeroed();
    ht.pt = pt;
    SendMessageW(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize)
}

/// The item whose tile is at `pt` (a selected tile is drawn last, over its neighbors, so it is asked first), -1 for none;
/// None when there are no tiles yet or they are being changed right now.
fn tile_hit(pt: POINT) -> Option<isize> {
    STATE.with(|s| {
        let s = s.try_borrow().ok()?;
        (!s.items.is_empty()).then(|| s.items.iter().rev().filter(|it| it.sel).chain(s.items.iter().rev().filter(|it| !it.sel)).find(|it| pt.x >= it.tile.left && pt.x < it.tile.right && pt.y >= it.tile.top && pt.y < it.tile.bottom).map_or(-1, |it| it.idx as isize))
    })
}

/// True while some tiles differ in size from what the list itself sees.
fn tiles_scaled() -> bool { STATE.with(|s| s.try_borrow().is_ok_and(|s| s.scaled)) }

/// The tile of a row where the list's own rectangles do not fit what is drawn.
pub fn scaled_tile(row: isize) -> Option<RECT> {
    STATE.with_borrow(|s| s.items.iter().find(|it| s.scaled && it.idx as isize == row).map(|it| it.tile))
}

pub(super) unsafe fn hit_item(list: HWND, pt: POINT) -> isize { tile_hit(pt).unwrap_or_else(|| native_hit(list, pt)) }

/// True where the list would take a click on `hit` (-1: between the tiles) for another item: it sees every icon at its one
/// size, so on a monitor with a lower scale its boxes cover the gaps and even the neighbors.
unsafe fn list_disagrees(list: HWND, pt: POINT, hit: isize) -> bool { tiles_scaled() && native_hit(list, pt) != hit }

pub(super) unsafe fn remap_tile_lp(list: HWND, lp: LPARAM, hit: isize) -> LPARAM {
    let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
    if native_hit(list, pt) == hit { return lp; }
    STATE.with_borrow(|s| s.items.iter().find(|it| it.idx as isize == hit).map_or(lp, |it| ((((it.iy + s.icon_px / 2) as u16) as isize) << 16) | (it.cx as u16) as isize))
}

/// LVM_HITTEST that is not our own question (native_hit), while some tiles differ from the list's: answered from the tiles.
/// None: the list answers.
pub(super) unsafe fn answer_hit_test(lp: LPARAM) -> Option<LRESULT> {
    if lp == 0 || NATIVE_HIT.get() || !tiles_scaled() { return None; }
    let info = &mut *(lp as *mut LVHITTESTINFO);
    let hit = tile_hit(info.pt)?;
    info.flags = if hit >= 0 { LVHT_ONITEMICON } else { LVHT_NOWHERE };
    info.iItem = hit as i32;
    info.iSubItem = 0;
    Some(hit)
}

/// The row a drop at `pt` is for. A selected tile shows its whole name, which can cover the icon below it: a drop there is
/// for that icon, not for the selected tile, which is what is dragged. While no tile differs from the list's, the list answers.
pub unsafe fn drop_row(list: HWND, pt: POINT) -> isize {
    let under = STATE.with(|s| {
        let s = s.try_borrow().ok()?;
        if !s.scaled { return None; }
        s.items.iter().rev().find(|it| !it.sel && PtInRect(&it.tile, pt) != 0).map(|it| it.idx as isize)
    });
    under.unwrap_or_else(|| {
        let mut ht = LVHITTESTINFO { pt, ..std::mem::zeroed() };
        SendMessageW(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize)
    })
}

/// A double-click on the tile of `hit` that the list would give to another item: opens `hit`. False: the list handles it.
pub(super) unsafe fn activate_drawn(h: HWND, pt: POINT, hit: isize) -> bool {
    if !list_disagrees(h, pt, hit) { return false; }
    let id_from = GetDlgCtrlID(h) as u32 as usize;
    let mut nm: NMITEMACTIVATE = std::mem::zeroed();
    nm.hdr = NMHDR { hwndFrom: h, idFrom: id_from, code: LVN_ITEMACTIVATE };
    nm.iItem = hit as i32;
    nm.ptAction = pt;
    SendMessageW(GetParent(h), WM_NOTIFY, id_from, &mut nm as *mut _ as isize);
    true
}

/// A right press where the list would select another item than the one drawn there: selects as the list does; the release
/// opens the menu. False: the list handles it.
pub(super) unsafe fn right_down_drawn(h: HWND, pt: POINT, hit: isize) -> bool {
    let own = list_disagrees(h, pt, hit);
    RIGHT_EMPTY.set(own && hit < 0);
    if !own { return false; }
    SetFocus(h);
    if hit >= 0 {
        if !current_selection(h).contains(&(hit as usize)) { apply_selection(h, &[hit as usize], hit as usize, Some(hit as usize)); }
        request_render(h);
    } else if GetKeyState(VK_CONTROL as i32) >= 0 && GetKeyState(VK_SHIFT as i32) >= 0 {
        let dirty = clear_selection(h);
        if !rect_empty(dirty) { render_core(h, Some(dirty), None); }
    }
    true
}

/// A right release on an icon after a press between the tiles that the list was not told of (right_down_drawn).
pub(super) unsafe fn right_up_on_icon(h: HWND, pt: POINT) -> bool { RIGHT_EMPTY.replace(false) && hit_item(h, pt) >= 0 }
