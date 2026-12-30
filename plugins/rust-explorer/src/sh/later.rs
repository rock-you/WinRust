//! Pictures Windows makes later. The first request for one in a cloud folder (OneDrive) is answered with "still being made", also for
//! a file that is on the disk; the shell tells when it is there. Until then, or without that message, the row shows its shared
//! high-DPI icon from `thumbicons` without allocating duplicate per-row fallback bitmaps (#3040).

use std::{path::{Path, PathBuf}, sync::Mutex};
use windows::{core::*, Win32::{Foundation::*, Graphics::Gdi::HBITMAP, System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize}, UI::Shell::{Common::ITEMIDLIST, *}}};
use super::fileop::wide;

/// WTS_E_EXTRACTIONPENDING / WTS_E_FAILEDEXTRACTION / WTS_E_EXTRACTIONTIMEDOUT
const STILL_MADE: HRESULT = HRESULT(0x8004_B205_u32 as i32);
const FAILED_EXTRACTION: HRESULT = HRESULT(0x8004_B200_u32 as i32);

/// Outcome of requesting a genuine Shell thumbnail for a file or folder.
pub(super) enum ThumbFetch {
    Image(HBITMAP),
    /// Cloud / delayed thumbnail provider signaled `WTS_E_EXTRACTIONPENDING`; `WM_PICTURE` will arrive when ready.
    Pending,
    /// Definitive miss: no Shell thumbnail provider/bitmap exists for this item (safe to negatively cache).
    NoThumb,
    /// Transient I/O, locking, or timeout error (must NOT poison the negative cache).
    Transient,
}

/// True when `hr` definitively means the Shell has no thumbnail handler for this item
/// (leaves `E_INVALIDARG`/`S_FALSE` out so size-specific or transient handler rejections can retry).
pub(super) fn is_definitive_no_thumb(hr: HRESULT) -> bool {
    matches!(hr, FAILED_EXTRACTION | E_NOTIMPL | E_NOINTERFACE | REGDB_E_CLASSNOTREG)
}

/// The item's picture, at most `size` on a side, as an HBITMAP the caller deletes. Blocks: for worker threads.
pub fn image(path: &PathBuf, size: i32) -> Option<isize> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let bmp = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(path).as_ptr()), None)
            .and_then(|f| f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT));
        CoUninitialize();
        bmp.ok().map(|b| b.0 as isize)
    }
}

/// The folders listened to for the listing `era`, with the shell's number for each.
struct Heard { era: u32, dirs: Vec<(PathBuf, u32)> }
static HEARD: Mutex<Heard> = Mutex::new(Heard { era: 0, dirs: Vec::new() });

/// True when `bmp` is at least `t` px on its longer edge (rejects stale smaller cached thumbnails from prior zooms).
unsafe fn fits_requested_size(bmp: HBITMAP, t: i32) -> bool {
    let mut bm: windows_sys::Win32::Graphics::Gdi::BITMAP = unsafe { std::mem::zeroed() };
    let ok = unsafe { windows_sys::Win32::Graphics::Gdi::GetObjectW(bmp.0 as _, size_of_val(&bm) as i32, &mut bm as *mut _ as _) != 0 };
    ok && (bm.bmWidth >= t || bm.bmHeight.abs() >= t)
}

/// True when `bmp` is Windows Shell's broken solid-black folder fallback (opaque `0xFF00_0000` corners with
/// zero transparent pixels, e.g. on RamDisk volumes where no thumbnail cache exists).
unsafe fn is_opaque_black_folder_fallback(bmp: HBITMAP) -> bool {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(bmp.0 as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _) == 0 { return false; }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w < 4 || h < 4 || w > 1024 || h > 1024 { return false; }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut px = vec![0u32; (w as usize) * (h as usize)];
        let scr = GetDC(std::ptr::null_mut());
        let got = GetDIBits(scr, bmp.0 as _, 0, h as u32, px.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS);
        ReleaseDC(std::ptr::null_mut(), scr);
        if got == 0 { return false; }
        let (wu, hu) = (w as usize, h as usize);
        let corners_black = px[0] == 0xFF00_0000
            && px[wu - 1] == 0xFF00_0000
            && px[(hu - 1) * wu] == 0xFF00_0000
            && px[hu * wu - 1] == 0xFF00_0000;
        corners_black && !px.iter().any(|&p| (p >> 24) == 0)
    }
}

/// Rejects Windows Shell's solid-black folder fallback so `thumbicons` renders a crisp transparent folder icon instead.
unsafe fn accept_or_reject_folder_thumb(path: &Path, bmp: HBITMAP) -> ThumbFetch {
    if path.is_dir() && unsafe { is_opaque_black_folder_fallback(bmp) } {
        unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp.0 as _) };
        ThumbFetch::NoThumb
    } else {
        ThumbFetch::Image(bmp)
    }
}

/// The picture of `path`, at most `t` pixels on a side. `make`: None only looks into Windows' thumbnail cache, else
/// real thumbnail extraction runs (`SIIGBF_THUMBNAILONLY`).
pub(super) unsafe fn picture(path: &Path, t: i32, make: Option<(isize, u32)>) -> ThumbFetch {
    unsafe {
        let norm = PathBuf::from(path.to_string_lossy().replace('/', "\\"));
        let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(&norm).as_ptr()), None) else {
            return ThumbFetch::Transient;
        };
        if let Some((main, era)) = make { return make_thumb(&f, t, main, era, path); }
        let Ok(bmp) = f.GetImage(SIZE { cx: t, cy: t }, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY) else {
            return ThumbFetch::Transient; // cache miss -> caller upgrades to `make = true`
        };
        if fits_requested_size(bmp, t) { return accept_or_reject_folder_thumb(path, bmp); }
        windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp.0 as _);
        ThumbFetch::Transient
    }
}

/// Requests only a real thumbnail (`SIIGBF_THUMBNAILONLY`) for `path` in listing `era`.
/// Registers pending identity before subscribing, verifies subscription succeeded, and rechecks the cache once
/// afterward (requiring full requested size) to close the race between `GetImage` and `SHChangeNotifyRegister`.
unsafe fn make_thumb(f: &IShellItemImageFactory, t: i32, main: isize, era: u32, path: &Path) -> ThumbFetch {
    let size = SIZE { cx: t, cy: t };
    match unsafe { f.GetImage(size, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY) } {
        Ok(bmp) => unsafe { accept_or_reject_folder_thumb(path, bmp) },
        Err(e) if e.code() == STILL_MADE => {
            if !crate::wm::LISTING.is_live(era) { return ThumbFetch::Transient; }
            crate::listing::pictures::mark_pending_later(era, path);
            if !listen(main, era, path) { return ThumbFetch::Transient; }
            if let Ok(bmp) = unsafe { f.GetImage(size, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY) } {
                if unsafe { fits_requested_size(bmp, t) } { return unsafe { accept_or_reject_folder_thumb(path, bmp) }; }
                unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp.0 as _); }
            }
            ThumbFetch::Pending
        }
        Err(e) if is_definitive_no_thumb(e.code()) => ThumbFetch::NoThumb,
        Err(_) => ThumbFetch::Transient,
    }
}

/// The picture of `path`, at most `size` on a side. While the shell still makes it: a smaller one it has already, if any, and `main`
/// hears when the right one is there. A file that is only in the cloud (not `here`) is not read for it, nor for an icon. Blocks.
pub fn image_so_far(path: &Path, size: i32, here: bool, main: isize, era: u32) -> Option<isize> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let size = SIZE { cx: size, cy: size };
        let bmp = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(&path.to_path_buf()).as_ptr()), None).and_then(|f| {
            f.GetImage(size, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY).or_else(|e| {
                let later = e.code() == STILL_MADE;
                if later { listen(main, era, path); }
                f.GetImage(size, if here && !later { SIIGBF_RESIZETOFIT } else { SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY })
            })
        });
        CoUninitialize();
        bmp.ok().map(|b| b.0 as isize)
    }
}

/// `main` gets WM_PICTURE when a picture in the folder of `path` is there. Generation-scoped so a stale worker
/// never deregisters listeners belonging to the live listing era; returns `true` iff subscription is active.
fn listen(main: isize, era: u32, path: &Path) -> bool {
    let Some(dir) = path.parent() else { return false };
    let mut heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::wm::LISTING.is_live(era) { return false; }
    if heard.era != era {
        heard.era = era;
        heard.dirs.retain(|(d, id)| d == dir || unsafe { !SHChangeNotifyDeregister(*id).as_bool() });
    }
    if heard.dirs.iter().any(|(d, _)| d == dir) { return true; }
    let mut pidl = std::ptr::null_mut();
    unsafe {
        if SHParseDisplayName(PCWSTR(wide(&dir.to_path_buf()).as_ptr()), None, &mut pidl, 0, None).is_err() { return false; }
        let entry = SHChangeNotifyEntry { pidl, fRecursive: false.into() };
        let id = SHChangeNotifyRegister(HWND(main as _), SHCNRF_ShellLevel | SHCNRF_NewDelivery, SHCNE_UPDATEITEM.0 as i32, crate::wm::WM_PICTURE, 1, &entry);
        CoTaskMemFree(Some(pidl as _));
        if id != 0 { heard.dirs.push((dir.to_path_buf(), id)); true } else { false }
    }
}

/// The file a WM_PICTURE is about.
pub unsafe fn picture_path(wp: usize, lp: isize) -> Option<PathBuf> {
    unsafe {
        let mut items: *mut *mut ITEMIDLIST = std::ptr::null_mut();
        let lock = SHChangeNotification_Lock(HANDLE(wp as _), lp as u32, Some(&mut items), None);
        if lock.is_invalid() { return None; }
        let name = if items.is_null() { None } else { SHGetNameFromIDList(*items, SIGDN_FILESYSPATH).ok() };
        let _ = SHChangeNotification_Unlock(HANDLE(lock.0));
        let name = name?;
        let path = name.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(name.0 as _));
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_requested_size_rejects_undersized_cached_bitmaps() {
        use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
        unsafe {
            let small = CreateBitmap(48, 48, 1, 32, std::ptr::null());
            let wide_ok = CreateBitmap(256, 128, 1, 32, std::ptr::null());
            let tall_ok = CreateBitmap(128, 256, 1, 32, std::ptr::null());
            assert!(!fits_requested_size(HBITMAP(small as _), 256));
            assert!(fits_requested_size(HBITMAP(wide_ok as _), 256));
            assert!(fits_requested_size(HBITMAP(tall_ok as _), 256));
            DeleteObject(small as _);
            DeleteObject(wide_ok as _);
            DeleteObject(tall_ok as _);
        }
    }

    #[test]
    fn definitive_no_thumb_excludes_size_specific_or_transient_codes() {
        assert!(is_definitive_no_thumb(FAILED_EXTRACTION));
        assert!(is_definitive_no_thumb(E_NOTIMPL));
        assert!(is_definitive_no_thumb(E_NOINTERFACE));
        assert!(is_definitive_no_thumb(REGDB_E_CLASSNOTREG));
        assert!(!is_definitive_no_thumb(E_INVALIDARG));
        assert!(!is_definitive_no_thumb(S_FALSE));
    }

    #[test]
    fn opaque_black_folder_fallback_distinguishes_solid_black_from_transparent() {
        use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
        unsafe {
            let mut black_box = vec![0xFF00_0000u32; 16 * 16];
            for y in 5..11 {
                for x in 4..12 { black_box[y * 16 + x] = 0xFFFF_CC33; }
            }
            let bmp_bad = CreateBitmap(16, 16, 1, 32, black_box.as_ptr() as _);
            assert!(is_opaque_black_folder_fallback(HBITMAP(bmp_bad as _)));
            DeleteObject(bmp_bad as _);

            let mut good = vec![0x0000_0000u32; 16 * 16];
            for y in 4..12 {
                for x in 4..12 { good[y * 16 + x] = 0xFFFF_CC33; }
            }
            let bmp_good = CreateBitmap(16, 16, 1, 32, good.as_ptr() as _);
            assert!(!is_opaque_black_folder_fallback(HBITMAP(bmp_good as _)));
            DeleteObject(bmp_good as _);
        }
    }
}
