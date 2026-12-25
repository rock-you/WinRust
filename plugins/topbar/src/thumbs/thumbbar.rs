//! Thumbnail-toolbar buttons an app registers for its taskbar button (#1813): ITaskbarList3::ThumbBarAddButtons and
//! ThumbBarUpdateButtons arrive on our task band (our Shell_TrayWnd, the window TaskbandHWND names) as a shared-memory
//! block. We show the buttons under that window's preview, and a click goes back to the app as WM_COMMAND / THBN_CLICKED.

use super::*;
use super::preview_state::PreviewCard;
use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};

/// One marshaled THUMBBUTTON: dwMask@0, iId@4, iBitmap@8, hIcon@12, szTip (260 u16)@16, dwFlags@536, 540 bytes.
const BTN: usize = 540;
const MAX_BTNS: usize = 7; // the taskbar shows no more than seven thumbnail-toolbar buttons
const THB_ICON: u32 = 2;
const THBN_CLICKED: u32 = 0x1800;

#[derive(Clone)]
pub(crate) struct TbButton {
    pub(crate) id: u32,
    pub(crate) icon: isize, // the app's HICON: a GDI handle of the session, valid here and never destroyed by us
}

thread_local! {
    static TB: RefCell<Vec<(isize, Vec<TbButton>)>> = const { RefCell::new(Vec::new()) }; // per app window
}

/// The buttons in one marshaled block: a u32 count, then `cButtons` entries of 540 bytes. Buttons drawn from an image
/// list (THB_BITMAP only) are skipped: ThumbBarSetImageList is not implemented, so there is nothing for us to draw.
pub(crate) fn parse_buttons(b: &[u8]) -> Vec<TbButton> {
    if b.len() < 4 {
        return Vec::new();
    }
    let n = u32::from_le_bytes(b[0..4].try_into().unwrap()).min(MAX_BTNS as u32) as usize;
    (0..n)
        .filter_map(|i| {
            let o = 4 + i * BTN;
            let btn = b.get(o..o + BTN)?;
            let word = |k: usize| u32::from_le_bytes(btn[k..k + 4].try_into().unwrap());
            (word(0) & THB_ICON != 0 && word(12) != 0).then(|| TbButton { id: word(4), icon: word(12) as isize })
        })
        .collect()
}

/// The buttons registered for a window; entries of windows that are gone are dropped.
pub(crate) fn buttons_of(w: HWND) -> Vec<TbButton> {
    TB.with_borrow_mut(|all| {
        all.retain(|&(h, _)| unsafe { IsWindow(h as HWND) != 0 });
        all.iter().find(|(h, _)| *h == w as isize).map_or_else(Vec::new, |(_, b)| b.clone())
    })
}

/// The buttons per card, in card order. A group card has none: only one window owns a thumbnail toolbar.
pub(super) fn for_cards(cards: &[PreviewCard]) -> Vec<Vec<TbButton>> {
    cards.iter().map(|c| c.window_hwnd().map_or_else(Vec::new, buttons_of)).collect()
}

/// ThumbBarAddButtons (add) / ThumbBarUpdateButtons: `wp` is the app's window and `lp` the handle of the block shell32
/// marshaled for it, which only SHLockShared with that window's pid maps into our process.
pub(crate) unsafe fn receive(wp: HWND, lp: LPARAM, add: bool) {
    if wp.is_null() || lp == 0 || IsWindow(wp) == 0 {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(wp, &mut pid);
    let got = if pid == 0 { Vec::new() } else { read_shared(lp, pid) };
    let key = wp as isize;
    TB.with_borrow_mut(|all| {
        if let Some(slot) = all.iter_mut().find(|(h, _)| *h == key) {
            if add {
                slot.1 = got; // the whole list replaces the old one
            } else {
                for b in got {
                    match slot.1.iter_mut().find(|x| x.id == b.id) {
                        Some(x) => *x = b,
                        None => slot.1.push(b),
                    }
                }
            }
        } else if !got.is_empty() {
            all.push((key, got));
        }
        all.retain(|(_, b)| !b.is_empty());
    });
    let pv = super::preview_state::PVWND.get(); // a preview already up repaints with the new buttons
    if !pv.is_null() && IsWindowVisible(pv) != 0 {
        InvalidateRect(pv, null(), 0);
    }
}

unsafe fn read_shared(h: LPARAM, pid: u32) -> Vec<TbButton> {
    let lib = LoadLibraryW(wide("shlwapi.dll").as_ptr());
    if lib.is_null() {
        return Vec::new();
    }
    let (Some(lock), Some(unlock)) = (GetProcAddress(lib, c"SHLockShared".as_ptr().cast()), GetProcAddress(lib, c"SHUnlockShared".as_ptr().cast())) else {
        return Vec::new();
    };
    let lock: unsafe extern "system" fn(HANDLE, u32) -> *mut core::ffi::c_void = std::mem::transmute(lock);
    let unlock: unsafe extern "system" fn(*mut core::ffi::c_void) -> i32 = std::mem::transmute(unlock);
    let p = lock(h as HANDLE, pid);
    if p.is_null() {
        return Vec::new();
    }
    let base = p as *const u8;
    // the shared region's size bounds what we may read: the count at its start is the app's, not a guarantee
    let mut mbi: MEMORY_BASIC_INFORMATION = zeroed();
    let avail = if VirtualQuery(base.cast(), &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
        0
    } else {
        (mbi.BaseAddress as usize + mbi.RegionSize).saturating_sub(base as usize)
    };
    let out = if avail < 4 {
        Vec::new()
    } else {
        let n = base.cast::<u32>().read_unaligned().min(MAX_BTNS as u32) as usize;
        parse_buttons(std::slice::from_raw_parts(base, (4 + n * BTN).min(avail)))
    };
    unlock(p);
    out
}

/// A click goes back to the app the way the taskbar sends it: WM_COMMAND with the button's id and THBN_CLICKED.
pub(crate) unsafe fn click(w: HWND, id: u32) {
    PostMessageW(w, WM_COMMAND, ((THBN_CLICKED << 16) | (id & 0xffff)) as usize, 0);
}

#[cfg(test)]
#[path = "thumbbar_tests.rs"]
mod tests;
