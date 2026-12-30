//! Registered shell icon overlays (cloud sync, version control, and other ShellIconOverlayIdentifiers).
//! The shell reports an overlay index for each path; the rowicons workers read it and cache the complete
//! icon with that overlay composited in, replacement-drawn over the plain icon at the same size.
#![allow(unsafe_op_in_unsafe_fn)]
use std::{cell::RefCell, collections::HashMap, mem::size_of, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, ptr, rc::Rc, sync::atomic::{AtomicU64, Ordering::Relaxed}, time::{Duration, Instant}};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNE_UPDATEIMAGE, SHIL_LARGE, SHIL_SMALL};
use windows_sys::Win32::{Foundation::*, Graphics::{Gdi::*, GdiPlus::*}, UI::{Shell::*, WindowsAndMessaging::*}};
use crate::desk_icons;

const MAX_ENTRIES: usize = 8192;
const MAX_GLYPHS: usize = 512;
const MAX_FAILED: usize = 512;
const FAILED_RETRY: Duration = Duration::from_secs(2);
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
enum Entry {
    Pending,
    Ready(i32),
}

pub(crate) struct Target<'a> {
    pub dir: &'a Path,
    pub i: usize,
    pub name: &'a str,
    pub path: &'a Path,
}

/// Owned identity of one row's badge query. A drag preview carries this from drag start, so later row reordering
/// or reloads cannot make it paint another file's badge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BadgeRef {
    pub dir: PathBuf,
    pub i: usize,
    pub name: String,
    pub path: PathBuf,
}

impl BadgeRef {
    pub(crate) fn for_row(dir: &Path, i: usize, name: &str) -> Self {
        Self { dir: dir.to_path_buf(), i, name: name.to_string(), path: crate::exact::row_path(dir, name) }
    }

    pub(crate) fn target(&self) -> Target<'_> {
        Target { dir: &self.dir, i: self.i, name: &self.name, path: &self.path }
    }
}

struct CachedBadge {
    gp: *mut GpBitmap,
    _buf: Box<[u32]>,
}
impl Drop for CachedBadge {
    fn drop(&mut self) {
        if !self.gp.is_null() { unsafe { GdipDisposeImage(self.gp as *mut GpImage); } }
    }
}

/// Keeps a cached glyph bitmap alive while desktop compositing holds several of them across a frame.
pub(crate) struct BadgeLease(Rc<CachedBadge>);

impl BadgeLease {
    pub(crate) fn raw(&self) -> *mut GpBitmap { self.0.gp }
}

thread_local! {
    static INDICES: RefCell<HashMap<PathBuf, Entry>> = RefCell::new(HashMap::new());
    static GLYPHS: RefCell<HashMap<(i32, i32), Rc<CachedBadge>>> = RefCell::new(HashMap::new());
    static FAILED: RefCell<HashMap<(i32, i32), Instant>> = RefCell::new(HashMap::new());
    static LISTENING: RefCell<Vec<(isize, u32)>> = const { RefCell::new(Vec::new()) };
}

/// The high nibble of `SHFILEINFOW.iIcon` after SHGFI_OVERLAYINDEX: zero means no overlay, and the shell only has
/// 15 overlay slots (`INDEXTOOVERLAYMASK` keeps the same four bits when compositing).
fn overlay_index(icon_index: i32) -> u8 {
    (((icon_index as u32) >> 24) & 0x0F) as u8
}

/// The plain icon's index in the system image lists.
fn base_index(icon_index: i32) -> i32 {
    icon_index & 0x00FF_FFFF
}

/// Reads the overlay index for one path. Called on a rowicons worker (or as a synchronous fallback when no worker exists).
pub(crate) fn query(path: &Path) -> i32 {
    if crate::exact::beyond_shell(path) { return 0; }
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let flags = SHGFI_SYSICONINDEX | SHGFI_OVERLAYINDEX | SHGFI_ICON | SHGFI_SMALLICON;
    let name: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let found = unsafe {
        SHGetFileInfoW(name.as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, flags)
    };
    if found == 0 { return 0; }
    if !fi.hIcon.is_null() { unsafe { DestroyIcon(fi.hIcon); } }
    if overlay_index(fi.iIcon) == 0 { 0 } else { fi.iIcon }
}

/// Stores one worker result. Returns whether the painted badge changed; a first "no overlay" answer needs no repaint.
pub(crate) fn store(path: &Path, index: i32) -> bool {
    INDICES.with_borrow_mut(|m| {
        let Some(entry) = m.get_mut(path) else { return false; };
        let changed = match *entry {
            Entry::Pending => index != 0,
            Entry::Ready(old) => old != index,
        };
        *entry = Entry::Ready(index);
        changed
    })
}

/// Explicit refresh: association/overlay handler changes and renamed or recreated files invalidate earlier answers.
pub(crate) fn invalidate() {
    forget_answers();
    GLYPHS.with_borrow_mut(HashMap::clear);
    FAILED.with_borrow_mut(HashMap::clear);
}

/// A reload asks the shell again: a cloud-sync or version-control overlay can change while the folder is open.
pub(crate) fn forget_answers() {
    GENERATION.fetch_add(1, Relaxed);
    INDICES.with_borrow_mut(HashMap::clear);
}

pub(crate) fn generation() -> u64 { GENERATION.load(Relaxed) }

/// Ask the shell for association and image-list changes. Registered icons can be installed, removed or reordered
/// while a folder stays open, so answers, glyphs and failed loads must not stay cached for the process lifetime.
pub(crate) unsafe fn listen(hwnd: HWND) {
    if hwnd.is_null() { return; }
    stop(hwnd); // a window is created once; replace any stale registration for the same handle
    use windows::Win32::UI::Shell::{SHChangeNotifyEntry, SHChangeNotifyRegister, SHCNRF_NewDelivery, SHCNRF_ShellLevel};
    // windows-sys leaves the registration API behind its optional Shell_Common feature; use the active windows crate.
    let entry = SHChangeNotifyEntry { pidl: ptr::null_mut(), fRecursive: false.into() };
    let events = (SHCNE_ASSOCCHANGED.0 | SHCNE_UPDATEIMAGE.0) as i32;
    let id = SHChangeNotifyRegister(windows::Win32::Foundation::HWND(hwnd as _), SHCNRF_ShellLevel | SHCNRF_NewDelivery, events, crate::wm::WM_SHELL_BADGES, 1, &entry);
    if id != 0 { LISTENING.with_borrow_mut(|v| v.push((hwnd as isize, id))); }
}

pub(crate) unsafe fn stop(hwnd: HWND) {
    let ids: Vec<u32> = LISTENING.with_borrow_mut(|v| {
        let mut gone = Vec::new();
        v.retain(|&(h, id)| if h == hwnd as isize { gone.push(id); false } else { true });
        gone
    });
    for id in ids { let _ = windows::Win32::UI::Shell::SHChangeNotifyDeregister(id); }
}

enum CacheRefresh {
    Associations,
    Images,
}

fn cache_refresh(event: u32) -> Option<CacheRefresh> {
    if event & SHCNE_ASSOCCHANGED.0 != 0 {
        Some(CacheRefresh::Associations)
    } else if event & SHCNE_UPDATEIMAGE.0 != 0 {
        Some(CacheRefresh::Images)
    } else {
        None
    }
}

/// Drops every pixel/icon cache that can hold a copy of a shell image-list entry. `rowicons::refresh_types` already
/// invalidates this module's badge answers when associations change; UPDATEIMAGE only changes image-list pixels.
fn refresh_pixel_caches() {
    crate::desk_icons::invalidate_cache();
    crate::thumbicons::clear_cache();
    crate::listing::pictures::clear_caches();
}

/// A global shell notification: drop every cache that can hold the old pixels, resolve row icons again and repaint.
/// Associations change type icons (and their overlays); UPDATEIMAGE can replace pixels at an unchanged image index.
pub(crate) unsafe fn changed(h: HWND, wp: usize, lp: isize) {
    let mut event = 0;
    let lock = windows::Win32::UI::Shell::SHChangeNotification_Lock(
        windows::Win32::Foundation::HANDLE(wp as _), lp as u32, None, Some(&mut event),
    );
    if lock.is_invalid() { return; }
    let _ = windows::Win32::UI::Shell::SHChangeNotification_Unlock(lock);
    match cache_refresh(event as u32) {
        Some(CacheRefresh::Associations) => crate::rowicons::refresh_types(),
        Some(CacheRefresh::Images) => invalidate(),
        None => return,
    }
    refresh_pixel_caches();
    let list = crate::ST.with_borrow(|st| st.list);
    if list.is_null() { return; }
    if crate::desk() {
        // The desktop keeps resolved image-list indices in its rows; clearing the pixel cache alone would never ask
        // icon_of for the replacement pixels. A full render resolves these again before pre-warming the new icons.
        crate::ST.with_borrow_mut(|st| {
            for row in st.rows.iter_mut().chain(st.hidden.iter_mut().flatten()) {
                if !row.hdr { row.icon = -1; }
            }
        });
        crate::desk_alpha::request_render(list);
    } else {
        crate::reload_kept(h);
        InvalidateRect(list, ptr::null(), 0);
    }
}

enum Lookup {
    Pending,
    Ready(i32),
}

fn lookup(hwnd: HWND, target: &Target<'_>) -> Lookup {
    let (entry, inserted, cached) = INDICES.with_borrow_mut(|m| {
        if let Some(&entry) = m.get(target.path) { return (entry, false, true); }
        if m.len() >= MAX_ENTRIES {
            // Workers still own Pending answers: dropping one strands its row without a repaint. Evict only completed
            // answers; if every slot is in flight, answer this one synchronously instead of overfilling the cache.
            m.retain(|_, entry| matches!(entry, Entry::Pending));
        }
        if m.len() >= MAX_ENTRIES { return (Entry::Pending, false, false); }
        m.insert(target.path.to_path_buf(), Entry::Pending);
        (Entry::Pending, true, true)
    });
    match entry {
        Entry::Ready(index) => Lookup::Ready(index),
        Entry::Pending if inserted => {
            let queued = crate::rowicons::request_overlay(
                hwnd, target.dir.to_path_buf(), target.i, target.name.to_string(), target.path.to_path_buf(), generation(),
            );
            if queued { return Lookup::Pending; }
            let index = query(target.path);
            store(target.path, index);
            Lookup::Ready(index)
        }
        Entry::Pending if !cached => Lookup::Ready(query(target.path)),
        Entry::Pending => Lookup::Pending,
    }
}

unsafe fn load(icon_index: i32, px: i32) -> Option<(Box<[u32]>, *mut GpBitmap)> {
    let overlay = overlay_index(icon_index);
    if overlay == 0 { return None; }
    let index = base_index(icon_index);
    let preferred = if px <= 16 { SHIL_SMALL as i32 } else { desk_icons::choose_shil(px) };
    // A legacy icon can sit unscaled in the corner of its JUMBO slot. Detect that on the plain icon first and load
    // the overlay from the matching extra-large list instead of discarding or misplacing a 256px composite.
    let preferred = if preferred == SHIL_JUMBO as i32 {
        let plain = desk_icons::shil_icon(SHIL_JUMBO as i32, index);
        let corner = !plain.is_null() && desk_icons::hicon_pixels(plain).is_some_and(|(w, h, argb)| {
            desk_icons::is_jumbo_corner_icon(w, h, &argb, desk_icons::shil_px(SHIL_EXTRALARGE as i32))
        });
        if !plain.is_null() { DestroyIcon(plain); }
        if corner { SHIL_EXTRALARGE as i32 } else { preferred }
    } else {
        preferred
    };
    let mut hi = ptr::null_mut();
    for &shil in shell_sizes(preferred) {
        hi = desk_icons::shil_icon_overlay(shil, index, overlay);
        if !hi.is_null() { break; }
    }
    if hi.is_null() { return None; }
    let pixels = desk_icons::hicon_pixels(hi);
    DestroyIcon(hi);
    let (sw, sh, src) = pixels?;
    desk_icons::scale_to_px(sw, sh, src, px)
}

// Prefer the selected native list, then every smaller list before falling back to the small shell icon.
fn shell_sizes(preferred: i32) -> &'static [i32] {
    match preferred {
        s if s == SHIL_JUMBO as i32 => &[SHIL_JUMBO as i32, SHIL_EXTRALARGE as i32, SHIL_LARGE as i32, SHIL_SMALL as i32],
        s if s == SHIL_EXTRALARGE as i32 => &[SHIL_EXTRALARGE as i32, SHIL_LARGE as i32, SHIL_SMALL as i32],
        s if s == SHIL_LARGE as i32 => &[SHIL_LARGE as i32, SHIL_SMALL as i32],
        _ => &[SHIL_SMALL as i32],
    }
}

fn failure_active(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) < FAILED_RETRY
}

unsafe fn glyph(index: i32, px: i32) -> Option<Rc<CachedBadge>> {
    glyph_with(index, px, |i, px| load(i, px))
}

unsafe fn glyph_with<F>(index: i32, px: i32, load_badge: F) -> Option<Rc<CachedBadge>>
where
    F: FnOnce(i32, i32) -> Option<(Box<[u32]>, *mut GpBitmap)>,
{
    let key = (index, px);
    if let Some(hit) = GLYPHS.with_borrow(|m| m.get(&key).cloned()) { return Some(hit); }
    let now = Instant::now();
    if let Some(at) = FAILED.with_borrow(|m| m.get(&key).copied()) {
        if failure_active(at, now) { return None; }
        FAILED.with_borrow_mut(|m| { m.remove(&key); });
    }
    // Loading can re-enter this thread while the shell pumps messages. Do not put an answer or a failure back into a
    // cache that was invalidated during the call; the caller may still draw the newly loaded glyph once.
    let before = generation();
    let Some((buf, gp)) = load_badge(index, px) else {
        if generation() == before {
            if FAILED.with_borrow(|m| m.len() >= MAX_FAILED) { FAILED.with_borrow_mut(HashMap::clear); }
            FAILED.with_borrow_mut(|m| { m.insert(key, now); });
        }
        return None;
    };
    // Drawing code holds BadgeLease values, so clearing the cache here cannot dispose bitmaps still being drawn.
    let badge = Rc::new(CachedBadge { gp, _buf: buf });
    if generation() == before {
        if GLYPHS.with_borrow(|m| m.len() >= MAX_GLYPHS) { GLYPHS.with_borrow_mut(HashMap::clear); }
        GLYPHS.with_borrow_mut(|m| { m.insert(key, badge.clone()); });
    }
    Some(badge)
}

/// Resolves a badge bitmap and keeps it alive in the returned lease even if later lookups evict its cache entry.
pub(crate) unsafe fn lease(hwnd: HWND, target: &Target<'_>, px: i32) -> Option<BadgeLease> {
    if px <= 0 { return None; }
    let Lookup::Ready(index) = lookup(hwnd, target) else { return None; };
    if index == 0 { return None; }
    glyph(index, px).map(BadgeLease)
}

/// Replaces a row's plain icon with its shell-composited icon at `(x, y, px)`. Starts one background lookup if needed.
pub(crate) unsafe fn draw_for(hwnd: HWND, dc: HDC, target: &Target<'_>, x: i32, y: i32, px: i32) -> bool {
    draw_with(dc, x, y, px, || lease(hwnd, target, px))
}

/// Draw while the caller still owns the lease: an uncached glyph returned after a concurrent invalidation has no
/// other owner, so taking only its raw pointer would free the GDI+ image before this draw.
unsafe fn draw_with(dc: HDC, x: i32, y: i32, px: i32, acquire: impl FnOnce() -> Option<BadgeLease>) -> bool {
    let Some(held) = acquire() else { return false; };
    let gp = held.raw();
    let mut g: *mut GpGraphics = ptr::null_mut();
    let mut drawn = false;
    if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipDrawImageRectI(g, gp as *mut GpImage, x, y, px, px);
        GdipDeleteGraphics(g);
        drawn = true;
    }
    drawn
}

#[cfg(test)]
pub(crate) fn test_seed_pending(path: &Path) {
    INDICES.with_borrow_mut(|m| { m.insert(path.to_path_buf(), Entry::Pending); });
}

#[cfg(test)]
pub(crate) fn test_answer(path: &Path) -> Option<i32> {
    INDICES.with_borrow(|m| match m.get(path) { Some(Entry::Ready(index)) => Some(*index), _ => None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

    struct Com(bool);
    fn com() -> Com {
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() })
    }
    impl Drop for Com {
        fn drop(&mut self) { if self.0 { unsafe { CoUninitialize(); } } }
    }

    #[test]
    fn overlay_index_comes_from_high_byte() {
        assert_eq!(overlay_index(0), 0);
        assert_eq!(overlay_index(110), 0);
        assert_eq!(overlay_index((2 << 24) | 110), 2);
        assert_eq!(overlay_index((15u32 << 24 | 7) as i32), 15);
        assert_eq!(overlay_index((0xFFu32 << 24 | 7) as i32), 15, "the shell overlay mask uses only four bits");
    }

    #[test]
    fn badge_ref_keeps_its_original_row_identity() {
        let dir = Path::new(r"C:\folder");
        let held = BadgeRef::for_row(dir, 2, "report.pdf");
        let target = held.target();
        assert_eq!((target.i, target.name, target.path), (2, "report.pdf", Path::new(r"C:\folder\report.pdf")));
        // A later row at index 2 is a different file; the drag preview still owns the original identity.
        assert_ne!(held, BadgeRef::for_row(dir, 2, "photo.jpg"));
        assert_eq!(held.target().name, "report.pdf");
    }

    #[test]
    fn failed_badge_load_is_retried_after_its_cooldown() {
        let at = Instant::now();
        assert!(failure_active(at, at), "a fresh failure suppresses another lookup");
        assert!(failure_active(at, at + FAILED_RETRY - Duration::from_millis(1)), "still cooling down just before the deadline");
        assert!(!failure_active(at, at + FAILED_RETRY), "a failure must not disable the badge for the process lifetime");
        assert!(!failure_active(at, at + FAILED_RETRY + Duration::from_secs(1)), "stays retryable after the deadline");
    }

    #[test]
    fn shell_sizes_fall_back_through_every_smaller_native_image_list() {
        assert_eq!(shell_sizes(SHIL_JUMBO as i32), &[SHIL_JUMBO as i32, SHIL_EXTRALARGE as i32, SHIL_LARGE as i32, SHIL_SMALL as i32]);
        assert_eq!(shell_sizes(SHIL_EXTRALARGE as i32), &[SHIL_EXTRALARGE as i32, SHIL_LARGE as i32, SHIL_SMALL as i32]);
        assert_eq!(shell_sizes(SHIL_LARGE as i32), &[SHIL_LARGE as i32, SHIL_SMALL as i32]);
        assert_eq!(shell_sizes(SHIL_SMALL as i32), &[SHIL_SMALL as i32]);
    }

    #[test]
    fn shell_cache_refresh_separates_associations_from_image_lists() {
        assert!(matches!(cache_refresh(SHCNE_ASSOCCHANGED.0), Some(CacheRefresh::Associations)));
        assert!(matches!(cache_refresh(SHCNE_UPDATEIMAGE.0), Some(CacheRefresh::Images)));
        assert!(matches!(cache_refresh(SHCNE_ASSOCCHANGED.0 | SHCNE_UPDATEIMAGE.0), Some(CacheRefresh::Associations)));
        assert!(cache_refresh(0).is_none());
    }

    #[test]
    fn shell_reports_the_shortcut_overlay_and_loads_each_native_bitmap_size() {
        let _com = com();
        let path = std::env::temp_dir().join(format!("rx-shell-overlay-{}.url", std::process::id()));
        std::fs::write(&path, "[InternetShortcut]\r\nURL=https://example.com/\r\n").unwrap();
        // A .url is a shortcut; Windows registers the arrow as overlay index 2.
        let mut index = 0;
        for _ in 0..20 {
            index = query(&path);
            if index > 0 { break; }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(index > 0, "Windows should report a link overlay for a .url shortcut");
        assert!(base_index(index) > 0, "the reported image-list index includes the plain icon");
        let _ = std::fs::remove_file(&path);

        unsafe {
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
            inp.GdiplusVersion = 1;
            assert_eq!(GdiplusStartup(&mut tok, &inp, ptr::null_mut()), 0);
            for px in [16i32, 32, 48] {
                let loaded = load(index, px);
                let (buf, gp) = loaded.unwrap_or_else(|| panic!("shortcut overlay bitmap loads at {px}px from the shell image list"));
                GdipDisposeImage(gp as *mut GpImage);
                let base = if px <= 16 {
                    let plain = desk_icons::shil_icon(SHIL_SMALL as i32, base_index(index));
                    assert!(!plain.is_null(), "the plain small icon loads");
                    let (w, h, pixels) = desk_icons::hicon_pixels(plain).expect("the plain small icon has pixels");
                    DestroyIcon(plain);
                    let (base, gp) = desk_icons::scale_to_px(w, h, pixels, px).expect("the plain small icon scales");
                    GdipDisposeImage(gp as *mut GpImage);
                    base
                } else {
                    desk_icons::icon_pixels(base_index(index), px).unwrap_or_else(|| panic!("the plain icon loads at {px}px"))
                };
                assert_eq!(buf.len(), (px * px) as usize, "the composited icon keeps the requested size");
                assert_eq!(base.len(), buf.len());
                let mut bounds = (px, -1, px, -1);
                let mut differing = 0;
                let side = px as usize;
                for y in 0..side { for x in 0..side {
                    if buf[y * side + x] != base[y * side + x] {
                        bounds.0 = bounds.0.min(x as i32);
                        bounds.1 = bounds.1.max(x as i32);
                        bounds.2 = bounds.2.min(y as i32);
                        bounds.3 = bounds.3.max(y as i32);
                        differing += 1;
                    }
                }}
                assert!(buf.iter().any(|&p| p >> 24 > 8), "composited icon contains visible pixels at {px}px");
                assert!(differing > 4, "the composited icon differs from the plain icon at {px}px");
                assert!(bounds.1 < px / 2 && bounds.2 >= px / 2, "the shortcut badge sits in the bottom-left quadrant at {px}px, got {bounds:?}");
            }
            GdiplusShutdown(tok);
        }
    }

    #[test]
    fn invalidation_during_load_keeps_the_one_off_glyph_out_of_caches() {
        let _lock = crate::wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _com = com();
        let path = std::env::temp_dir().join(format!("rx-shell-generation-{}.url", std::process::id()));
        std::fs::write(&path, "[InternetShortcut]\r\nURL=https://example.com/\r\n").unwrap();
        let mut index = 0;
        for _ in 0..20 {
            index = query(&path);
            if index > 0 { break; }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(index > 0, "Windows should report a link overlay for a .url shortcut");
        let _ = std::fs::remove_file(&path);
        invalidate();
        unsafe {
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
            inp.GdiplusVersion = 1;
            assert_eq!(GdiplusStartup(&mut tok, &inp, ptr::null_mut()), 0);
            let loaded = glyph_with(index, 48, |i, px| { invalidate(); load(i, px) });
            assert!(loaded.is_some(), "the caller still receives the glyph loaded before invalidation");
            assert!(GLYPHS.with_borrow(|m| m.is_empty()), "invalidation during load leaves no stale glyph cached");
            drop(loaded);
            let failed = glyph_with(index, 48, |_, _| { invalidate(); None });
            assert!(failed.is_none());
            assert!(FAILED.with_borrow(|m| m.is_empty()), "invalidation during load leaves no stale failure cached");
            GdiplusShutdown(tok);
        }
    }

    #[test]
    fn draw_holds_the_only_lease_after_invalidation_during_load() {
        let _lock = crate::wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _com = com();
        let path = std::env::temp_dir().join(format!("rx-shell-draw-invalidated-{}.url", std::process::id()));
        std::fs::write(&path, "[InternetShortcut]\r\nURL=https://example.com/\r\n").unwrap();
        let mut index = 0;
        for _ in 0..20 {
            index = query(&path);
            if index > 0 { break; }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(index > 0, "Windows should report a link overlay for a .url shortcut");
        invalidate();
        INDICES.with_borrow_mut(|m| { m.insert(path.clone(), Entry::Ready(index)); });
        unsafe {
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
            inp.GdiplusVersion = 1;
            assert_eq!(GdiplusStartup(&mut tok, &inp, ptr::null_mut()), 0);
            let dc = CreateCompatibleDC(ptr::null_mut());
            let bmp = CreateCompatibleBitmap(dc, 64, 64);
            let old = SelectObject(dc, bmp);
            PatBlt(dc, 0, 0, 64, 64, WHITENESS);
            let target = Target { dir: path.parent().unwrap(), i: 0, name: "test.url", path: &path };
            // Same acquire-and-draw path as draw_for; the load invalidates this thread's caches, so the returned
            // lease is the glyph's sole owner and must remain alive until GdipDrawImageRectI has finished.
            let drawn = draw_with(dc, 8, 8, 48, || {
                let Lookup::Ready(index) = lookup(ptr::null_mut(), &target) else { return None; };
                let held = glyph_with(index, 48, |i, px| { invalidate(); load(i, px) }).map(BadgeLease);
                assert!(GLYPHS.with_borrow(|g| g.is_empty()), "invalidation during load must leave no cached second owner");
                assert_eq!(held.as_ref().map_or(0, |b| Rc::strong_count(&b.0)), 1, "the lease is the glyph's only owner");
                held
            });
            assert!(drawn, "the one-off glyph is still valid while its lease is held during the draw");
            let mut painted = 0;
            for y in 0..64 {
                for x in 0..64 {
                    if GetPixel(dc, x, y) != 0x00FF_FFFF { painted += 1; }
                }
            }
            assert!(painted > 20, "GdipDrawImageRectI painted the leased bitmap ({painted} pixels)");
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            invalidate();
            GdiplusShutdown(tok);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn pending_results_are_cached_once_and_invalidation_clears_them() {
        let _lock = crate::wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = Path::new(r"C:\overlay-test\file.bin");
        invalidate();
        INDICES.with_borrow_mut(|m| { m.insert(path.into(), Entry::Pending); });
        assert!(store(path, 3));
        assert!(!store(path, 3));
        assert!(matches!(INDICES.with_borrow(|m| m.get(path).copied()), Some(Entry::Ready(3))));
        INDICES.with_borrow_mut(|m| { m.insert(path.into(), Entry::Pending); });
        assert!(!store(path, 0), "a plain file icon needs no repaint");
        assert!(!store(path, 0), "a cached plain icon is not re-queried");
        forget_answers();
        assert!(INDICES.with_borrow(|m| m.is_empty()));
        INDICES.with_borrow_mut(|m| { m.insert(path.into(), Entry::Ready(3)); });
        invalidate();
        assert!(INDICES.with_borrow(|m| m.is_empty()));
    }

    #[test]
    fn capacity_eviction_keeps_in_flight_answers_and_falls_back_when_all_are_pending() {
        let _lock = crate::wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _com = com();
        invalidate();
        let pending = PathBuf::from(r"C:\overlay-capacity-test\in-flight.bin");
        let ready = |slot: usize| PathBuf::from(format!(r"C:\overlay-capacity-test\done-{slot}.bin"));
        INDICES.with_borrow_mut(|m| {
            m.insert(pending.clone(), Entry::Pending);
            for slot in 1..MAX_ENTRIES { m.insert(ready(slot), Entry::Ready(slot as i32)); }
        });
        let path = std::env::temp_dir().join(format!("rx-shell-capacity-{}.bin", std::process::id()));
        std::fs::write(&path, b"capacity").unwrap();
        let target = Target { dir: path.parent().unwrap(), i: 0, name: "capacity.bin", path: &path };
        assert!(matches!(lookup(ptr::null_mut(), &target), Lookup::Ready(_)), "a new path still gets an answer");
        INDICES.with_borrow(|m| {
            assert!(matches!(m.get(&pending), Some(Entry::Pending)), "capacity eviction must keep an in-flight lookup");
            assert!(matches!(m.get(&path), Some(Entry::Ready(_))), "the completed synchronous answer is cached");
            assert_eq!(m.len(), 2, "completed answers make room for the new one; only the in-flight entry survives");
            assert!(!m.contains_key(&ready(1)), "the old completed answers were evicted");
        });

        invalidate();
        INDICES.with_borrow_mut(|m| {
            for slot in 0..MAX_ENTRIES {
                m.insert(PathBuf::from(format!(r"C:\overlay-capacity-test\pending-{slot}.bin")), Entry::Pending);
            }
        });
        assert!(matches!(lookup(ptr::null_mut(), &target), Lookup::Ready(_)), "all-pending cache answers without dropping a worker's slot");
        INDICES.with_borrow(|m| {
            assert_eq!(m.len(), MAX_ENTRIES, "the full pending cache is not overfilled");
            assert!(!m.contains_key(&path), "the fallback answer needs no cache slot");
            assert!(m.values().all(|entry| matches!(entry, Entry::Pending)));
        });
        invalidate();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_registered_overlay_paints_inside_the_icon_square() {
        let _lock = crate::wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _com = com();
        let path = std::env::temp_dir().join(format!("rx-shell-draw-{}.url", std::process::id()));
        std::fs::write(&path, "[InternetShortcut]\r\nURL=https://example.com/\r\n").unwrap();
        let mut index = 0;
        for _ in 0..20 {
            index = query(&path);
            if index > 0 { break; }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(index > 0, "Windows should report a link overlay for a .url shortcut");
        invalidate();
        INDICES.with_borrow_mut(|m| { m.insert(path.clone(), Entry::Pending); });
        assert!(store(&path, index));
        unsafe {
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
            inp.GdiplusVersion = 1;
            assert_eq!(GdiplusStartup(&mut tok, &inp, ptr::null_mut()), 0);
            let dc = CreateCompatibleDC(ptr::null_mut());
            let bmp = CreateCompatibleBitmap(dc, 64, 64);
            let old = SelectObject(dc, bmp);
            PatBlt(dc, 0, 0, 64, 64, WHITENESS);
            let target = Target { dir: path.parent().unwrap(), i: 0, name: "test.url", path: &path };
            assert!(draw_for(ptr::null_mut(), dc, &target, 8, 8, 48), "draw_for reports that the shell icon was written");
            let mut painted = 0;
            let mut outside = 0;
            for y in 0..64 {
                for x in 0..64 {
                    if GetPixel(dc, x, y) != 0x00FF_FFFF {
                        if (8..56).contains(&x) && (8..56).contains(&y) { painted += 1; } else { outside += 1; }
                    }
                }
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            invalidate();
            GdiplusShutdown(tok);
            assert!(painted > 20, "the shell overlay is visible over the bitmap ({painted} pixels)");
            assert_eq!(outside, 0, "the overlay stays within its icon square");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn lease_keeps_a_glyph_alive_when_the_cache_is_invalidated() {
        let _lock = crate::wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _com = com();
        let path = std::env::temp_dir().join(format!("rx-shell-lease-{}.url", std::process::id()));
        std::fs::write(&path, "[InternetShortcut]\r\nURL=https://example.com/\r\n").unwrap();
        let mut index = 0;
        for _ in 0..20 {
            index = query(&path);
            if index > 0 { break; }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(index > 0, "Windows should report a link overlay for a .url shortcut");
        invalidate();
        INDICES.with_borrow_mut(|m| { m.insert(path.clone(), Entry::Pending); });
        assert!(store(&path, index));
        unsafe {
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
            inp.GdiplusVersion = 1;
            assert_eq!(GdiplusStartup(&mut tok, &inp, ptr::null_mut()), 0);
            let target = Target { dir: path.parent().unwrap(), i: 0, name: "test.url", path: &path };
            let held = lease(ptr::null_mut(), &target, 48).expect("the ready badge is leased to the caller");
            invalidate();
            assert!(GLYPHS.with_borrow(|g| g.is_empty()), "invalidation evicts the shared cache entry");
            assert_eq!(Rc::strong_count(&held.0), 1, "the caller's lease is the remaining owner of the glyph");
            let mut width = 0;
            assert_eq!(GdipGetImageWidth(held.raw() as *mut GpImage, &mut width), 0);
            assert_eq!(width, 48, "the leased bitmap remains valid after eviction");
            drop(held);
            GdiplusShutdown(tok);
        }
        let _ = std::fs::remove_file(&path);
    }
}
