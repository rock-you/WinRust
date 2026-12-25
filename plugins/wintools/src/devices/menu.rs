//! The right-click menu of a device: the commands of the Action menu that fit it.
use super::{ctl_h, selected_dev};
use crate::gui::*;
use std::ptr::null;
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};

/// Command ids of the Action menu; 0 = separator.
fn commands(absent: bool, problem: u32) -> &'static [usize] {
    match (absent, problem) {
        (true, _) => &[8],
        (_, 22) => &[1, 0, 6, 7, 0, 8], // disabled
        _ => &[2, 0, 6, 7, 0, 8],
    }
}

/// The right-click menu of a device. `lp`: the screen point, or -1 from the keyboard (the selected row then).
pub(super) fn open(h: HWND, lp: LPARAM) {
    let tree = ctl_h(0);
    let (x, y) = crate::draw::point(lp);
    let mut pt = POINT { x, y };
    if lp as i32 == -1 {
        let item = tree_next(tree, TVGN_CARET, 0);
        send(tree, TVM_ENSUREVISIBLE, 0, item);
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe { (&raw mut r).cast::<HTREEITEM>().write_unaligned(item) }; // the message takes the item in the rectangle's place
        if item == 0 || send(tree, TVM_GETITEMRECT, 1, &mut r as *mut _ as isize) == 0 {
            return;
        }
        pt = POINT { x: r.left, y: r.bottom };
        unsafe { ClientToScreen(tree, &mut pt) };
    } else {
        let mut hit: TVHITTESTINFO = unsafe { std::mem::zeroed() };
        hit.pt = pt;
        unsafe { ScreenToClient(tree, &mut hit.pt) };
        let item = send(tree, TVM_HITTEST, 0, &mut hit as *mut _ as isize);
        if item == 0 || hit.flags & TVHT_ONITEM == 0 {
            return;
        }
        send(tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
    }
    let Some(d) = selected_dev() else { return }; // a class line
    unsafe {
        let m = CreatePopupMenu();
        for &id in commands(d.absent, d.problem) {
            if id == 0 {
                AppendMenuW(m, MF_OWNERDRAW | MF_SEPARATOR, 0, usize::MAX as *const u16); // no such label: theme draws a line
                continue;
            }
            // the label the Action menu already has for this command
            let mut it: MENUITEMINFOW = std::mem::zeroed();
            it.cbSize = size_of::<MENUITEMINFOW>() as u32;
            it.fMask = MIIM_DATA;
            GetMenuItemInfoW(GetMenu(h), id as u32, 0, &mut it);
            AppendMenuW(m, MF_OWNERDRAW, id, it.dwItemData as *const u16);
        }
        crate::theme::menu_bg(m);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, null());
        DestroyMenu(m);
        if cmd != 0 {
            send(h, WM_COMMAND, cmd as usize, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::commands;

    #[test]
    fn the_menu_offers_what_the_state_allows() {
        assert_eq!(commands(true, 0), [8]);
        assert!(commands(false, 22).contains(&1) && !commands(false, 22).contains(&2));
        assert!(commands(false, 0).contains(&2) && !commands(false, 28).contains(&1));
    }
}
