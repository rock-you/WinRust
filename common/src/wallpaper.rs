//! The wallpaper as the BMP the rust-explorer desktop paints (%LOCALAPPDATA%\rs-shell\wallpaper.bmp). rs-shell makes it at
//! sign-in; the desktop makes it again when the wallpaper changes while it runs (#188).
use std::{path::{Path, PathBuf}, ptr, time::SystemTime};

mod screens;
pub use screens::{clear_screens, screens, set_everywhere, set_screen};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// GDI+ decodes any format it knows and saves a BMP (what the desktop paints without explorer's transcoder).
fn to_bmp(src: &str, dst: &Path) -> bool {
    use windows_sys::{core::GUID, Win32::Graphics::GdiPlus::*};
    const BMP: GUID = GUID { data1: 0x557C_F400, data2: 0x1A04, data3: 0x11D3, data4: [0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E] }; // image/bmp encoder
    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        if GdiplusStartup(&mut token, &input, ptr::null_mut()) != 0 { return false; }
        let (mut img, mut ok) = (ptr::null_mut(), false);
        if GdipLoadImageFromFile(wide(src).as_ptr(), &mut img) == 0 {
            ok = GdipSaveImageToFile(img, wide(&dst.to_string_lossy()).as_ptr(), &BMP, ptr::null()) == 0;
            GdipDisposeImage(img);
        }
        GdiplusShutdown(token);
        ok && std::fs::metadata(dst).is_ok_and(|m| m.len() > 0)
    }
}

fn value() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(r"Control Panel\Desktop").as_ptr(), wide("WallPaper").as_ptr(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    if r != 0 { return None; }
    buf.truncate((len as usize / 2).saturating_sub(1));
    Some(String::from_utf16_lossy(&buf)).filter(|s| !s.trim().is_empty())
}

/// Whether Windows is set to a solid colour (`BackgroundType` 1): there is no picture, and Explorer's cached
/// TranscodedWallpaper is only the last picture and must not come back.
fn solid_color() -> bool {
    crate::reg::get_dword(BACKGROUND, "BackgroundType") == Some(1)
}

/// The picture to show: the WallPaper value, else Explorer's own decoded copy (Spotlight, slideshow and a moved or deleted
/// source still leave it). None = a solid colour.
fn pick_source(value: Option<PathBuf>, transcoded: Option<PathBuf>, solid: bool, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    if let Some(p) = value.filter(|p| exists(p)) { return Some(p); }
    if solid { return None; }
    transcoded.filter(|p| exists(p))
}

fn source() -> Option<PathBuf> {
    let transcoded = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"));
    pick_source(value().map(PathBuf::from), transcoded, solid_color(), |p| p.is_file())
}

fn copy_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join("rs-shell").join("wallpaper.bmp"))
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// How a static desktop wallpaper is laid over the screens, matching Windows' `HKCU\Control Panel\Desktop`
/// (`WallpaperStyle` and `TileWallpaper`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit { Fill, Fit, Stretch, Tile, Center, Span }

impl Fit {
    /// All six Windows wallpaper fit modes, in the order Settings offers them.
    pub const ALL: [Fit; 6] = [Fit::Fill, Fit::Fit, Fit::Stretch, Fit::Tile, Fit::Center, Fit::Span];

    /// `(WallpaperStyle, TileWallpaper)` registry values for this fit mode.
    pub const fn reg_values(self) -> (&'static str, &'static str) {
        match self {
            Fit::Fill => ("10", "0"),
            Fit::Fit => ("6", "0"),
            Fit::Stretch => ("2", "0"),
            Fit::Tile => ("0", "1"),
            Fit::Center => ("0", "0"),
            Fit::Span => ("22", "0"),
        }
    }
}

/// Decodes `WallpaperStyle` and `TileWallpaper` from `Control Panel\Desktop` into a `Fit`.
pub fn fit_of(style: Option<&str>, tile: Option<&str>) -> Fit {
    let style = style.map(str::trim);
    let tile = tile.map_or("0", str::trim);
    match (style, tile) {
        (Some("22"), _) => Fit::Span,
        (Some("10"), _) => Fit::Fill,
        (Some("6"), _) => Fit::Fit,
        (Some("2"), _) => Fit::Stretch,
        (None | Some("0" | ""), "1") => Fit::Tile,
        (Some("0"), _) => Fit::Center,
        _ => Fit::Fill,
    }
}

const DESKTOP_KEY: &str = r"HKCU\Control Panel\Desktop";

/// Reads the wallpaper fit mode from a registry key (`HKCU\Control Panel\Desktop` in production).
pub fn read_fit_from(key: &str) -> Fit {
    fit_of(crate::reg::get_text(key, "WallpaperStyle").as_deref(), crate::reg::get_text(key, "TileWallpaper").as_deref())
}

/// Writes `fit`'s `WallpaperStyle` and `TileWallpaper` pair to a registry key, rolling back on partial failure.
pub fn write_fit_to(key: &str, fit: Fit) -> bool {
    let (style, tile) = fit.reg_values();
    let old_style = crate::reg::get_text(key, "WallpaperStyle");
    if !crate::reg::set_text(key, "WallpaperStyle", style) {
        return false;
    }
    if !crate::reg::set_text(key, "TileWallpaper", tile) {
        match old_style {
            Some(old) => { let _ = crate::reg::set_text(key, "WallpaperStyle", &old); }
            None => { let _ = crate::reg::delete_value(key, "WallpaperStyle"); }
        }
        return false;
    }
    true
}

/// Reads the user's current wallpaper fit mode from `HKCU\Control Panel\Desktop`.
pub fn fit() -> Fit {
    read_fit_from(DESKTOP_KEY)
}

/// Writes `fit` to `HKCU\Control Panel\Desktop` and notifies Windows and `rust-explorer` to redraw the wallpaper.
pub fn set_fit(fit: Fit) -> bool {
    if !write_fit_to(DESKTOP_KEY, fit) {
        return false;
    }
    notify_fit_change();
    true
}

/// Tells Windows (when Explorer is the shell) and `rust-explorer` (when it is the desktop) to re-apply the wallpaper fit.
fn notify_fit_change() {
    if let Some(p) = value().filter(|p| Path::new(p).is_file()) {
        if set(&p) {
            return;
        }
    }
    // No regular WallPaper file (e.g. per-monitor overrides or transcoded fallback) or SPI failed:
    // broadcast WM_SETTINGCHANGE(SPI_SETDESKWALLPAPER) on a worker thread so rust-explorer reloads immediately.
    std::thread::spawn(|| {
        use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SPI_SETDESKWALLPAPER, SendMessageTimeoutW, WM_SETTINGCHANGE};
        let what = wide(r"Control Panel\Desktop");
        unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETDESKWALLPAPER as usize, what.as_ptr() as isize, SMTO_ABORTIFHUNG, 2000, ptr::null_mut()) };
    });
}

/// Sets the Windows desktop wallpaper to the given image file (any format GDI+ decodes).
pub fn set(path: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW};
    let w = wide(path);
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, w.as_ptr() as *mut _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) != 0 }
}

/// Changes when another picture is chosen or the current one is rewritten.
pub fn stamp() -> (Option<PathBuf>, Option<SystemTime>) {
    let src = source();
    let time = src.as_deref().and_then(modified);
    (src, time)
}

/// Whether GDI+ can open the picture. One it cannot read would leave the desktop black.
pub fn readable(p: &Path) -> bool {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        if GdiplusStartup(&mut token, &input, ptr::null_mut()) != 0 {
            return false;
        }
        let mut img = ptr::null_mut();
        let ok = GdipLoadImageFromFile(wide(&p.to_string_lossy()).as_ptr(), &mut img) == 0;
        if ok { GdipDisposeImage(img); }
        GdiplusShutdown(token);
        ok
    }
}

const BACKGROUND: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers";

/// Windows is set to a desktop slideshow (0 = picture, 1 = solid colour, 2 = slideshow, 3 = Spotlight).
pub fn slideshow() -> bool {
    crate::reg::get_dword(BACKGROUND, "BackgroundType") == Some(2)
}

/// The user chose one picture: the slideshow must not replace it at its next turn (#1934).
pub fn end_slideshow() {
    if slideshow() { crate::reg::set_dword(BACKGROUND, "BackgroundType", 0); }
}

/// What the desktop shows: the common picture, then each screen's own, with the time each file was written.
pub type Stamps = Vec<(String, Option<PathBuf>, Option<SystemTime>)>;

/// Changes when `stamp` does, for the common picture or for a screen's own.
pub fn stamps() -> Stamps {
    let (src, time) = stamp();
    let own = screens().into_iter().map(|(key, p)| { let time = modified(&p); (key, Some(p), time) });
    [(String::new(), src, time)].into_iter().chain(own).collect()
}

/// `stamp` for the screen `key`: its own picture, else the common one (also when its own file is gone).
pub fn screen_stamp(key: &str) -> (Option<PathBuf>, Option<SystemTime>) {
    let own = screens().into_iter().find(|(k, p)| k.eq_ignore_ascii_case(key) && p.is_file());
    own.map_or_else(stamp, |(_, p)| { let time = modified(&p); (Some(p), time) })
}

/// The picture file as an HBITMAP the caller deletes. 0 = missing, or not a picture GDI+ reads.
pub fn bitmap(p: &Path) -> isize {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        if GdiplusStartup(&mut token, &input, ptr::null_mut()) != 0 {
            return 0;
        }
        let (mut img, mut bmp) = (ptr::null_mut(), ptr::null_mut());
        if GdipCreateBitmapFromFile(wide(&p.to_string_lossy()).as_ptr(), &mut img) == 0 {
            GdipCreateHBITMAPFromBitmap(img, &mut bmp, 0xFF00_0000);
            GdipDisposeImage(img.cast());
        }
        GdiplusShutdown(token);
        bmp as isize
    }
}

fn needs_convert(changed: bool, dst_exists: bool, dst_mtime: Option<SystemTime>, src_mtime: Option<SystemTime>, recorded_src: Option<&str>, src: &Path) -> bool {
    changed || !dst_exists || dst_mtime < src_mtime || recorded_src.is_none_or(|r| !r.trim().eq_ignore_ascii_case(&src.to_string_lossy()))
}

fn replace_file(tmp: &Path, dst: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};
    let ok = unsafe { MoveFileExW(wide(&tmp.to_string_lossy()).as_ptr(), wide(&dst.to_string_lossy()).as_ptr(), MOVEFILE_REPLACE_EXISTING) != 0 };
    if !ok { let _ = std::fs::remove_file(tmp); }
    ok
}

/// Makes the BMP and returns the file to show. Writes via a temp file and replaces atomically so a concurrent
/// desktop reload never reads a missing or half-written BMP, and records the source path so switching to an
/// older image before restart is never skipped (#108, #111, #3771).
pub fn bmp(changed: bool) -> Option<PathBuf> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dst = copy_path()?;
    let Some(src) = source() else {
        // a solid colour (or no picture): drop the old BMP so the desktop paints the colour instead of the last picture
        let _ = std::fs::remove_file(&dst);
        let _ = std::fs::remove_file(dst.with_extension("src"));
        return None;
    };
    let src_s = src.to_string_lossy();
    // the system wallpaper may be our own copy (rs-shell sets it): removing it here would delete the source
    if src_s.eq_ignore_ascii_case(&dst.to_string_lossy()) { return Some(src); }
    std::fs::create_dir_all(dst.parent()?).ok()?;
    let stamp = dst.with_extension("src");
    let recorded = std::fs::read_to_string(&stamp).ok();
    let is_bmp = src.extension().is_some_and(|e| e.eq_ignore_ascii_case("bmp"));
    if needs_convert(changed, dst.is_file(), modified(&dst), modified(&src), recorded.as_deref(), &src) {
        let tmp = dst.with_file_name(format!("wallpaper.{}.{}.tmp", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let written = if is_bmp { std::fs::copy(&src, &tmp).is_ok() } else { to_bmp(&src_s, &tmp) };
        if written && replace_file(&tmp, &dst) {
            let _ = std::fs::write(&stamp, src_s.as_bytes());
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    if is_bmp { Some(src) } else { dst.is_file().then_some(dst) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_six_fit_modes_round_trip_through_registry_values() {
        use super::{Fit, fit_of, read_fit_from, wide, write_fit_to};
        let expected = [
            (Fit::Fill, "10", "0"),
            (Fit::Fit, "6", "0"),
            (Fit::Stretch, "2", "0"),
            (Fit::Tile, "0", "1"),
            (Fit::Center, "0", "0"),
            (Fit::Span, "22", "0"),
        ];
        assert_eq!(Fit::ALL.len(), expected.len());
        for (mode, style, tile) in expected {
            assert_eq!(mode.reg_values(), (style, tile));
            assert_eq!(fit_of(Some(style), Some(tile)), mode);
        }

        let sub = format!(r"Software\winrust-wall-fit-test-{}", std::process::id());
        let key = format!(r"HKCU\{sub}");
        for (mode, style, tile) in expected {
            assert!(write_fit_to(&key, mode));
            assert_eq!(crate::reg::get_text(&key, "WallpaperStyle").as_deref(), Some(style));
            assert_eq!(crate::reg::get_text(&key, "TileWallpaper").as_deref(), Some(tile));
            assert_eq!(read_fit_from(&key), mode);
        }
        unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(windows_sys::Win32::System::Registry::HKEY_CURRENT_USER, wide(&sub).as_ptr()) };
        assert_eq!(read_fit_from(&key), Fit::Fill); // missing key defaults to Fill
    }

    #[test]
    fn a_solid_color_desktop_does_not_fall_back_to_the_last_picture() {
        use std::path::{Path, PathBuf};
        use super::pick_source;
        let transcoded = Some(PathBuf::from(r"C:\Users\u\AppData\Roaming\Microsoft\Windows\Themes\TranscodedWallpaper"));
        let picture = Some(PathBuf::from(r"C:\Walls\dark.bmp"));
        let any = |_: &Path| true;
        assert_eq!(pick_source(None, transcoded.clone(), true, any), None); // BackgroundType 1: solid colour, not the cached old picture
        assert_eq!(pick_source(None, transcoded.clone(), false, any), transcoded); // Spotlight or slideshow may use the cached copy
        assert_eq!(pick_source(picture.clone(), transcoded.clone(), true, any), picture); // a real WallPaper value (e.g. our solid BMP) wins
        let only_transcoded = |p: &Path| p == Path::new(r"C:\trans");
        let gone = Some(PathBuf::from(r"C:\gone.jpg"));
        let cached = Some(PathBuf::from(r"C:\trans"));
        assert_eq!(pick_source(gone.clone(), cached.clone(), false, only_transcoded), cached);
        assert_eq!(pick_source(gone, cached, true, only_transcoded), None);
    }

    #[test]
    fn a_missing_picture_gives_no_bitmap() {
        assert_eq!(super::bitmap(std::path::Path::new(r"C:\no such picture.png")), 0);
    }

    #[test]
    fn a_missing_picture_is_not_readable() {
        assert!(!super::readable(std::path::Path::new(r"C:\no such picture.png")));
    }

    #[test]
    fn converts_a_jpeg_to_bmp() {
        let src = r"C:\Windows\Web\Wallpaper\Windows\img0.jpg";
        if !std::path::Path::new(src).is_file() {
            return;
        }
        let dst = std::env::temp_dir().join("winrust-wallpaper-test.bmp");
        let _ = std::fs::remove_file(&dst);
        assert!(super::to_bmp(src, &dst));
        assert_eq!(&std::fs::read(&dst).unwrap()[..2], b"BM");
        let _ = std::fs::remove_file(dst);
    }

    #[test]
    fn needs_convert_catches_source_change_even_when_new_file_is_older() {
        use std::{path::Path, time::{Duration, UNIX_EPOCH}};
        let older = Some(UNIX_EPOCH + Duration::from_secs(100));
        let newer = Some(UNIX_EPOCH + Duration::from_secs(200));
        let a = Path::new(r"C:\Walls\a.jpg");
        let b = Path::new(r"C:\Walls\b.jpg");
        // Same source and up-to-date mtime: skip conversion.
        assert!(!super::needs_convert(false, true, newer, older, Some(r"c:\walls\a.jpg"), a));
        // Explicit change or newer source mtime: must reconvert.
        assert!(super::needs_convert(true, true, newer, older, Some(r"C:\Walls\a.jpg"), a));
        assert!(super::needs_convert(false, true, older, newer, Some(r"C:\Walls\a.jpg"), a));
        // Different source with older mtime: must reconvert instead of keeping stale BMP.
        assert!(super::needs_convert(false, true, newer, older, Some(r"C:\Walls\a.jpg"), b));
        // Missing source stamp or missing dst: must convert.
        assert!(super::needs_convert(false, true, newer, older, None, a));
        assert!(super::needs_convert(false, false, None, older, Some(r"C:\Walls\a.jpg"), a));
    }
}
