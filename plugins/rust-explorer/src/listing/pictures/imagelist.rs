//! ComCtl32 v6 image lists shared by real thumbnails and placeholder icons.

use super::MOST;
use crate::{GROUP_HEAD_PAD, ui};
use std::cell::RefCell;
use std::collections::HashMap;
use windows_sys::Win32::UI::Controls::{ILC_COLOR32, ImageList_Create, ImageList_Destroy, ImageList_SetIconSize};

const MAX_GROUP: usize = 32;

// ImageList_SetIconSize changes the dimensions but retains the original cGrow. Both lists belong to the UI thread.
thread_local! { static GROUPS: RefCell<HashMap<isize, usize>> = RefCell::new(HashMap::new()); }

fn slot_bytes(w: i32, h: i32) -> usize {
    (w.max(1) as usize).saturating_mul(h.max(1) as usize).saturating_mul(4)
}

/// Target an 8 MiB initial strip (16 MiB growth). At 256 px this gives seven reallocations up to 479 images.
/// Large HiDPI cells use smaller groups to keep the last growth step affordable.
fn imagelist_group(bytes: usize) -> usize {
    ((8 << 20) / bytes).clamp(4, MAX_GROUP) & !3
}

fn group_of(himl: isize) -> usize {
    GROUPS.with_borrow(|groups| groups.get(&himl).copied().unwrap_or(MAX_GROUP))
}

pub(crate) unsafe fn create_imagelist(w: i32, h: i32) -> isize {
    let bytes = slot_bytes(w, h);
    let g = imagelist_group(bytes);
    if g > MOST / bytes { return 0; }
    let p = (g - 2) as i32; // ComCtl32 v6 rounds cInitial and cGrow to ((p + 5) & !3) == g
    let himl = unsafe { ImageList_Create(w.max(1), h.max(1), ILC_COLOR32, p, p) } as isize;
    if himl != 0 { GROUPS.with_borrow_mut(|groups| groups.insert(himl, g)); }
    himl
}

/// Even the first allocation after a resize must fit, before there is an image to query.
pub(crate) unsafe fn resize_imagelist(himl: isize, w: i32, h: i32) -> bool {
    himl != 0 && group_of(himl) <= MOST / slot_bytes(w, h) && unsafe { ImageList_SetIconSize(himl as _, w, h) != 0 }
}

pub(crate) unsafe fn destroy_imagelist(himl: isize) {
    GROUPS.with_borrow_mut(|groups| groups.remove(&himl));
    unsafe { ImageList_Destroy(himl as _); }
}

/// The backing strip grows in steps of 2g (g, 3g, 5g, ...), including one scratch slot.
/// Placeholders may use at most a quarter of the remaining slots.
pub(crate) fn slot_budgets(himl: isize, px: i32, grouped: bool) -> (usize, usize) {
    let bytes = slot_bytes(px, if grouped { px + ui::sc(GROUP_HEAD_PAD) } else { px });
    let g = group_of(himl);
    let limit = MOST / bytes;
    if limit < g { return (0, 0); }
    let total = g + ((limit - g) / (2 * g)) * (2 * g) - 1;
    (total, (total / 4).clamp(1, 256))
}

/// Actual native GDI backing bitmap bytes (`hbmImage` + optional `hbmMask`) currently allocated by `himl`.
pub(super) unsafe fn imagelist_backing_bytes(himl: isize) -> Option<usize> {
    use windows_sys::Win32::Graphics::Gdi::{BITMAP, GetObjectW, HBITMAP};
    use windows_sys::Win32::UI::Controls::{IMAGEINFO, ImageList_GetImageInfo};
    if himl == 0 { return None; }
    let mut ii: IMAGEINFO = unsafe { std::mem::zeroed() };
    if unsafe { ImageList_GetImageInfo(himl as _, 0, &mut ii) } == 0 { return None; }
    let bmp_bytes = |hbmp: HBITMAP| -> usize {
        if hbmp.is_null() { return 0; }
        let mut bm: BITMAP = unsafe { std::mem::zeroed() };
        if unsafe { GetObjectW(hbmp as _, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as _) } == 0 { return 0; }
        (bm.bmWidthBytes.max(0) as usize).saturating_mul(bm.bmHeight.unsigned_abs() as usize)
    };
    Some(bmp_bytes(ii.hbmImage).saturating_add(bmp_bytes(ii.hbmMask)))
}

/// Guard both the logical slot count and the actual DIB before ImageList_Add can trigger another allocation.
pub(crate) unsafe fn at_capacity(himl: isize, count: usize, px: i32, grouped: bool) -> bool {
    if count >= slot_budgets(himl, px, grouped).0 { return true; }
    if count == 0 { return false; }
    let Some(bytes) = (unsafe { imagelist_backing_bytes(himl) }) else { return true };
    let slot = slot_bytes(px, if grouped { px + ui::sc(GROUP_HEAD_PAD) } else { px });
    if bytes == 0 || bytes > MOST { return true; }
    count + 1 >= bytes / slot && 2 * group_of(himl) > (MOST - bytes) / slot
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ptr, time::{Duration, Instant}};
    use windows_sys::Win32::{Graphics::Gdi::{CreateBitmap, DeleteObject}, UI::Controls::*};

    fn fill(himl: isize, px: i32, grouped: bool) -> (usize, Vec<usize>) {
        let h = if grouped { px + ui::sc(GROUP_HEAD_PAD) } else { px };
        let (cap, placeholders) = slot_budgets(himl, px, grouped);
        assert!(placeholders * 4 <= cap && placeholders >= 2, "{px}x{h} budget=({cap}, {placeholders})");
        let mut allocations = Vec::new();
        let mut slow = 0;
        unsafe {
            let bmp = CreateBitmap(px, h, 1, 32, ptr::null());
            assert!(!bmp.is_null());
            let start = Instant::now();
            for i in 0..cap {
                assert!(!at_capacity(himl, i, px, grouped), "{px}x{h} premature cap at {i}/{cap}");
                let before = Instant::now();
                assert_eq!(ImageList_Add(himl, bmp, ptr::null_mut()), i as i32);
                if before.elapsed() > Duration::from_millis(6) { slow += 1; }
                let bytes = imagelist_backing_bytes(himl).expect("backing bitmap readable");
                assert!(bytes > 0 && bytes <= MOST, "{px}x{h} at {i}/{cap}: {bytes} bytes");
                if allocations.last() != Some(&bytes) { allocations.push(bytes); }
            }
            assert!(at_capacity(himl, cap, px, grouped));
            DeleteObject(bmp);
            println!("{px}x{h}: {cap} adds, {} reallocations, {} bytes, {slow} adds over 6 ms, {:?}",
                allocations.len() - 1, allocations.last().unwrap(), start.elapsed());
        }
        (cap, allocations)
    }

    #[test]
    fn native_imagelist_backing_storage_stays_within_128_mib_across_dpis() {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
            for (edge, dpi, grouped) in [(48, 96, false), (96, 96, false), (128, 96, false), (256, 96, false),
                                         (256, 192, true), (256, 288, true), (256, 384, true)] {
                ui::set_dpi(dpi);
                let px = ui::sc(edge);
                let h = if grouped { px + ui::sc(GROUP_HEAD_PAD) } else { px };
                let himl = create_imagelist(px, h);
                assert_ne!(himl, 0);
                let (cap, allocations) = fill(himl, px, grouped);
                destroy_imagelist(himl);
                if px == 256 {
                    assert_eq!(cap, 479);
                    assert_eq!(allocations, [32, 96, 160, 224, 288, 352, 416, 480].map(|n| n * slot_bytes(px, h)));
                }
            }
            ui::set_dpi(96);
        }
    }

    #[test]
    fn resize_fallback_keeps_the_original_growth_step_and_rejects_an_oversized_first_strip() {
        unsafe {
            for existing in [0, 100] {
                let himl = create_imagelist(128, 128);
                assert_ne!(himl, 0);
                let bmp = CreateBitmap(128, 128, 1, 32, ptr::null());
                for i in 0..existing { assert_eq!(ImageList_Add(himl, bmp, ptr::null_mut()), i); }
                DeleteObject(bmp);
                assert!(resize_imagelist(himl, 512, 512));
                let (cap, allocations) = fill(himl, 512, false);
                assert_eq!(cap, 95);
                assert_eq!(allocations, [32 << 20, 96 << 20]);
                assert!(!resize_imagelist(himl, 1024, 1104));
                destroy_imagelist(himl);
            }
        }
    }
}
