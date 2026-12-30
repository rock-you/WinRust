//! Custom Start button icon: managed AppData copy, path storage, and cached GDI+/.ico rendering.

use super::*;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;
use windows_sys::Win32::Graphics::GdiPlus as gp;
use windows_sys::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, IMAGE_ICON, LR_LOADFROMFILE, LoadImageW};

pub(crate) const PATH_FILE: &str = "topbar-start-icon-path.txt";
const MANAGED_DIR: &str = "WinRust";
const MANAGED_STEM: &str = "start-icon";
const ALLOWED_EXTS: &[&str] = &["ico", "png", "bmp", "jpg", "jpeg", "gif"];
const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000E_200B;
const MAX_CACHE_SIDE: u32 = 256;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

static GENERATION: AtomicU64 = AtomicU64::new(1);
static LAST_SIG: Mutex<Option<FileSig>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileSig {
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
    len: u64,
}

enum Cached {
    Empty,
    Missing,
    Ico { hicon: HICON, req: i32 },
    Raster { img: *mut gp::GpImage, w: u32, h: u32 },
}

impl Drop for Cached {
    fn drop(&mut self) {
        unsafe {
            match *self {
                Self::Ico { hicon, .. } if !hicon.is_null() => { DestroyIcon(hicon); }
                Self::Raster { img, .. } if !img.is_null() => { gp::GdipDisposeImage(img); }
                _ => {}
            }
        }
    }
}

struct CacheSlot {
    rev: u64,
    item: Cached,
}

thread_local! {
    static CACHE: RefCell<CacheSlot> = const { RefCell::new(CacheSlot { rev: 0, item: Cached::Empty }) };
}

fn appdata_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Returns the canonical lowercase extension if `path` is a supported custom Start icon format.
pub(crate) fn normalized_ext(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    ALLOWED_EXTS.iter().copied().find(|&e| e.eq_ignore_ascii_case(ext))
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Rejects UNC (`\\server\share`) and Win32 device (`\\.\`, `\\?\`) paths.
pub(crate) fn is_safe_local_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    !raw.is_empty() && !raw.starts_with(r"\\") && !raw.starts_with("//")
}

fn is_readable_regular_file(path: &Path) -> bool {
    is_safe_local_path(path)
        && std::fs::symlink_metadata(path)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file() && m.len() <= MAX_FILE_BYTES)
}

/// Copies `src` into `<appdata>\WinRust\start-icon.<ext>`, cleans up any stale extension,
/// and records the managed path in `<appdata>\topbar-start-icon-path.txt`.
pub(crate) fn copy_into(appdata: &Path, src: &Path) -> std::io::Result<PathBuf> {
    let ext = normalized_ext(src).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "unsupported image extension"))?;
    if !is_readable_regular_file(src) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "unreadable or oversized image"));
    }
    let dir = appdata.join(MANAGED_DIR);
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{MANAGED_STEM}.{ext}"));
    if !same_file_path(src, &dest) {
        if std::fs::symlink_metadata(&dest).is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = std::fs::remove_file(&dest);
        }
        std::fs::copy(src, &dest)?;
    }
    for &other in ALLOWED_EXTS {
        if other != ext {
            let _ = std::fs::remove_file(dir.join(format!("{MANAGED_STEM}.{other}")));
        }
    }
    std::fs::write(appdata.join(PATH_FILE), dest.to_string_lossy().as_bytes())?;
    Ok(dest)
}

/// Removes the stored path file and any managed `start-icon.<ext>` copies under `appdata`.
pub(crate) fn clear_in(appdata: &Path) {
    let _ = std::fs::remove_file(appdata.join(PATH_FILE));
    let dir = appdata.join(MANAGED_DIR);
    for &ext in ALLOWED_EXTS {
        let _ = std::fs::remove_file(dir.join(format!("{MANAGED_STEM}.{ext}")));
    }
}

/// Reads the persisted custom icon path from `<appdata>\topbar-start-icon-path.txt`.
pub(crate) fn stored_path_in(appdata: &Path) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(appdata.join(PATH_FILE)).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

pub(crate) fn stored_path() -> Option<PathBuf> {
    stored_path_in(&appdata_dir()?)
}

pub(crate) fn install_from(src: &Path) -> Option<PathBuf> {
    let dest = copy_into(&appdata_dir()?, src).ok()?;
    invalidate();
    Some(dest)
}

pub(crate) fn clear() {
    if let Some(dir) = appdata_dir() { clear_in(&dir); }
    invalidate();
}

fn current_sig() -> FileSig {
    let path = stored_path();
    let (modified, len) = path
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map_or((None, 0), |m| (m.modified().ok(), m.len()));
    FileSig { path, modified, len }
}

/// Invalidates all cached custom Start icon handles across bar threads.
/// Releases any cached GDI+ or icon handles held on the current thread (call on bar shutdown).
pub(crate) fn release() {
    CACHE.with_borrow_mut(|cache| { cache.item = Cached::Empty; cache.rev = 0; });
}

pub(crate) fn invalidate() {
    if let Ok(mut guard) = LAST_SIG.lock() { *guard = None; }
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Checks whether the stored custom icon path or file contents changed since the last reload.
pub(crate) fn reload() -> bool {
    let sig = current_sig();
    let changed = LAST_SIG.lock().map_or(true, |mut guard| {
        let diff = guard.as_ref() != Some(&sig);
        if diff { *guard = Some(sig); }
        diff
    });
    if changed { GENERATION.fetch_add(1, Ordering::Relaxed); }
    changed
}

/// Computes the square bounding box side for a custom Start icon, matching the built-in hover/press motion.
pub(crate) fn custom_box(slot: i32, nav_px: Option<i32>, scale: f32, hover: f32, press: f32) -> i32 {
    let scale = scale.max(0.5);
    let margin = (scale as i32).max(1);
    let max_side = (slot - 2 * margin).max(1);
    let base = nav_px.map(|px| px as f32).unwrap_or_else(|| (22.0 * scale).min(slot as f32 * 0.62));
    let side = (base * (1.0 + 0.10 * hover) * (1.0 - 0.15 * press)).round() as i32;
    side.clamp(1, max_side)
}

/// Fits `(src_w, src_h)` into a `box_side x box_side` square centered in `r`, preserving aspect ratio.
pub(crate) fn fit_rect(r: RECT, box_side: i32, src_w: u32, src_h: u32) -> (i32, i32, i32, i32) {
    if src_w == 0 || src_h == 0 || box_side <= 0 {
        return ((r.left + r.right) / 2, (r.top + r.bottom) / 2, 0, 0);
    }
    let (dw, dh) = if src_w >= src_h {
        (box_side, ((box_side as f64 * src_h as f64 / src_w as f64).round() as i32).max(1))
    } else {
        (((box_side as f64 * src_w as f64 / src_h as f64).round() as i32).max(1), box_side)
    };
    ((r.left + r.right - dw) / 2, (r.top + r.bottom - dh) / 2, dw, dh)
}

fn cap_size(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    if w == 0 || h == 0 || max_side == 0 {
        return (0, 0);
    }
    let big = w.max(h);
    if big <= max_side {
        return (w, h);
    }
    let scale = max_side as f64 / big as f64;
    (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1))
}

/// Loads the configured custom icon into memory so no OS file handle remains open on disk.
unsafe fn load_cached(ico_req: i32) -> Cached {
    let Some(path) = stored_path() else { return Cached::Missing };
    let Some(ext) = normalized_ext(&path) else { return Cached::Missing };
    if !is_readable_regular_file(&path) {
        return Cached::Missing;
    }
    let path_str = path.to_string_lossy();
    let wpath = wide(&path_str);
    if ext == "ico" {
        let h = LoadImageW(null_mut(), wpath.as_ptr(), IMAGE_ICON, ico_req, ico_req, LR_LOADFROMFILE);
        return if h.is_null() { Cached::Missing } else { Cached::Ico { hicon: h as HICON, req: ico_req } };
    }
    let mut src: *mut gp::GpImage = null_mut();
    if gp::GdipLoadImageFromFile(wpath.as_ptr(), &mut src) != 0 || src.is_null() {
        return Cached::Missing;
    }
    let (mut w, mut h) = (0u32, 0u32);
    gp::GdipGetImageWidth(src, &mut w);
    gp::GdipGetImageHeight(src, &mut h);
    let (cw, ch) = cap_size(w, h, MAX_CACHE_SIDE);
    if cw == 0 || ch == 0 {
        gp::GdipDisposeImage(src);
        return Cached::Missing;
    }
    let mut bmp: *mut gp::GpBitmap = null_mut();
    if gp::GdipCreateBitmapFromScan0(cw as i32, ch as i32, 0, PIXEL_FORMAT_32BPP_PARGB, null(), &mut bmp) != 0 || bmp.is_null() {
        gp::GdipDisposeImage(src);
        return Cached::Missing;
    }
    let mut g: *mut gp::GpGraphics = null_mut();
    let ok = if gp::GdipGetImageGraphicsContext(bmp as *mut gp::GpImage, &mut g) == 0 && !g.is_null() {
        gp::GdipSetInterpolationMode(g, gp::InterpolationModeHighQualityBicubic);
        gp::GdipSetPixelOffsetMode(g, gp::PixelOffsetModeHalf);
        let drawn = gp::GdipDrawImageRectI(g, src, 0, 0, cw as i32, ch as i32) == 0;
        gp::GdipDeleteGraphics(g);
        drawn
    } else {
        false
    };
    gp::GdipDisposeImage(src);
    if !ok {
        gp::GdipDisposeImage(bmp as *mut gp::GpImage);
        return Cached::Missing;
    }
    Cached::Raster { img: bmp as *mut gp::GpImage, w: cw, h: ch }
}

/// Draws the user's custom Start icon if available. Returns `false` so callers fall back to the theme logo.
pub(crate) unsafe fn draw(dc: HDC, r: RECT, hover: f32, press: f32) -> bool {
    let slot = (r.right - r.left).min(r.bottom - r.top);
    let scale = display_scale();
    let side = custom_box(slot, logo::navigation_px(r), scale, hover, press);
    let ico_req = ((64.0 * scale).round() as i32).clamp(32, 256);
    let rev = GENERATION.load(Ordering::Relaxed);
    CACHE.with_borrow_mut(|cache| {
        let stale_ico = matches!(cache.item, Cached::Ico { req, .. } if req != ico_req);
        if cache.rev != rev || stale_ico {
            cache.item = load_cached(ico_req);
            cache.rev = rev;
        }
        match cache.item {
            Cached::Ico { hicon, .. } => {
                let (x, y, dw, dh) = fit_rect(r, side, 1, 1);
                dw > 0 && dh > 0 && DrawIconEx(dc, x, y, hicon, dw, dh, 0, null_mut(), DI_NORMAL) != 0
            }
            Cached::Raster { img, w, h } => {
                let (x, y, dw, dh) = fit_rect(r, side, w, h);
                if dw <= 0 || dh <= 0 {
                    return false;
                }
                let mut g: *mut gp::GpGraphics = null_mut();
                if gp::GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
                    return false;
                }
                gp::GdipSetInterpolationMode(g, gp::InterpolationModeHighQualityBicubic);
                gp::GdipSetPixelOffsetMode(g, gp::PixelOffsetModeHalf);
                let ok = gp::GdipDrawImageRectI(g, img, x, y, dw, dh) == 0;
                gp::GdipDeleteGraphics(g);
                ok
            }
            Cached::Empty | Cached::Missing => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_ext_accepts_supported_case_insensitively_and_rejects_others() {
        assert_eq!(normalized_ext(Path::new("logo.PNG")), Some("png"));
        assert_eq!(normalized_ext(Path::new("C:\\icons\\app.Ico")), Some("ico"));
        assert_eq!(normalized_ext(Path::new("a.JPEG")), Some("jpeg"));
        assert_eq!(normalized_ext(Path::new("a.bmp")), Some("bmp"));
        assert_eq!(normalized_ext(Path::new("a.gif")), Some("gif"));
        assert_eq!(normalized_ext(Path::new("a.svg")), None);
        assert_eq!(normalized_ext(Path::new("noext")), None);
    }

    #[test]
    fn copy_into_copies_replaces_stale_extension_and_clear_in_removes_both() {
        let base = std::env::temp_dir().join(format!("wr_custom_start_icon_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let src_png = base.join("pick.PNG");
        let src_ico = base.join("pick.ico");
        std::fs::write(&src_png, b"fake-png").unwrap();
        std::fs::write(&src_ico, b"fake-ico").unwrap();

        let copied_png = copy_into(&base, &src_png).unwrap();
        assert_eq!(copied_png, base.join("WinRust").join("start-icon.png"));
        assert_eq!(std::fs::read(&copied_png).unwrap(), b"fake-png");
        assert_eq!(stored_path_in(&base), Some(copied_png.clone()));

        // Selecting a different format removes the stale managed copy.
        let copied_ico = copy_into(&base, &src_ico).unwrap();
        assert_eq!(copied_ico, base.join("WinRust").join("start-icon.ico"));
        assert!(!copied_png.exists());
        assert_eq!(stored_path_in(&base), Some(copied_ico.clone()));

        // Unsupported extensions fail without touching the existing copy.
        assert!(copy_into(&base, &base.join("bad.txt")).is_err());
        assert!(copied_ico.exists());

        clear_in(&base);
        assert!(!copied_ico.exists());
        assert_eq!(stored_path_in(&base), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn fit_rect_and_custom_box_preserve_aspect_ratio_and_stay_within_slot() {
        let r = RECT { left: 0, top: 0, right: 40, bottom: 40 };
        assert_eq!(fit_rect(r, 20, 100, 100), (10, 10, 20, 20));
        assert_eq!(fit_rect(r, 20, 200, 100), (10, 15, 20, 10));
        assert_eq!(fit_rect(r, 20, 100, 200), (15, 10, 10, 20));
        assert_eq!(fit_rect(r, 20, 0, 100), (20, 20, 0, 0));

        let rest = custom_box(40, None, 1.0, 0.0, 0.0);
        let hovered = custom_box(40, None, 1.0, 1.0, 0.0);
        let pressed = custom_box(40, None, 1.0, 0.0, 1.0);
        assert!(hovered > rest && pressed < rest);
        assert_eq!(custom_box(40, Some(28), 1.0, 0.0, 0.0), 28);
        assert!(custom_box(12, Some(32), 1.0, 1.0, 0.0) <= 10);
    }

    #[test]
    fn cap_size_downscales_large_images_preserving_aspect_ratio() {
        assert_eq!(cap_size(64, 64, 256), (64, 64));
        assert_eq!(cap_size(1024, 512, 256), (256, 128));
        assert_eq!(cap_size(512, 1024, 256), (128, 256));
    }

    #[test]
    fn is_safe_local_path_rejects_unc_and_device_paths() {
        assert!(is_safe_local_path(Path::new(r"C:\Users\me\AppData\Roaming\WinRust\start-icon.png")));
        assert!(!is_safe_local_path(Path::new(r"\\attacker\share\icon.ico")));
        assert!(!is_safe_local_path(Path::new(r"\\.\pipe\icon.ico")));
        assert!(!is_safe_local_path(Path::new(r"\\?\C:\icon.ico")));
        assert!(!is_safe_local_path(Path::new("")));
    }
}
