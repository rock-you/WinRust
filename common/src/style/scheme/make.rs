//! Making the Caelestia colours from the wallpaper (feature `caelestia`, for the programs that generate them).

use super::{COLORS, env_file, invalidate, is_light, read_colors};
use crate::style::{Style, caelestia_ini, write_atomic_bytes};
use material_colors::{color::Rgb, quantize::{Quantizer, QuantizerCelebi}, score::Score, theme::ThemeBuilder};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, Once, atomic::{AtomicBool, Ordering::Relaxed}};
use std::time::Duration;
use windows_sys::Win32::Graphics::GdiPlus as gp;

const STAMP: &str = "caelestia-wallpaper.txt";

/// The first call makes the colours at once, so the first paint has them. A thread then follows the wallpaper and
/// `mode=`, and tells every WinRust window when the colours change.
pub(super) fn watch() {
    static ONCE: Once = Once::new();
    if cfg!(test) { return; }
    ONCE.call_once(|| {
        static CHANGED: AtomicBool = AtomicBool::new(false);
        CHANGED.store(refresh().is_some_and(|r| r.changed), Relaxed);
        // Builder: `thread::spawn` panics when Windows has no memory for a thread
        let _ = std::thread::Builder::new().spawn(|| loop {
            // posted from here: `broadcast` reads the palette, which must not happen inside the first call
            if CHANGED.swap(false, Relaxed) {
                crate::style::broadcast();
            }
            std::thread::sleep(Duration::from_secs(2));
            if crate::style::style() == Style::Caelestia || crate::style::caelestia() {
                CHANGED.store(refresh().is_some_and(|r| r.changed), Relaxed);
            }
        });
    });
}

/// What `refresh` found: `stamp` names the wallpaper and mode the saved colours were made from.
pub struct Scheme {
    pub stamp: String,
    pub light: bool,
    pub changed: bool,
}

/// Makes the colours again if the wallpaper or the mode changed. None = there is no readable wallpaper.
pub fn refresh() -> Option<Scheme> {
    static BUSY: Mutex<()> = Mutex::new(());
    let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let (path, modified) = crate::wallpaper::stamp();
    let path = path?;
    let meta = std::fs::metadata(&path).ok()?;
    let mode = caelestia_ini::path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| caelestia_ini::value(&t, "mode"));
    let chosen = match mode.as_deref() { Some("light") => Some(true), Some("dark") => Some(false), _ => None };
    // Windows' own decoded copy of the picture, stamped too: it can change after the source did
    let decoded = env_file("APPDATA", r"Microsoft\Windows\Themes\TranscodedWallpaper")?;
    let copy = std::fs::metadata(&decoded).ok().map(|m| (m.len(), m.modified().ok()));
    let stamp = format!("{}|{}|{:?}|{copy:?}|{chosen:?}|m3", path.display(), meta.len(), modified);
    let seen = env_file("LOCALAPPDATA", STAMP)?;
    let file = env_file("LOCALAPPDATA", COLORS)?;
    if file.is_file() && std::fs::read_to_string(&seen).is_ok_and(|s| s == stamp) {
        return Some(Scheme { stamp, light: is_light(read_colors()[0]), changed: false });
    }
    // GDI+ cannot read every picture (WebP): Windows' own decoded copy then stands in
    // SAFETY: GDI+ gets buffers and handles owned here
    let pixels = unsafe { sample(&path).or_else(|| sample(&decoded)) }?;
    let (light, colors) = palette(&pixels, chosen);
    let names = ["bg", "line", "hover", "active", "accent", "text", "dim"];
    let text: String = names.iter().zip(colors).map(|(n, c)| format!("{n}={c:06X}\n")).collect();
    write_atomic_bytes(&file, text.as_bytes()).ok()?;
    let _ = write_atomic_bytes(&seen, stamp.as_bytes());
    invalidate();
    Some(Scheme { stamp, light, changed: true })
}

/// The picture shrunk to 64 x 64, as 0xAARRGGBB.
unsafe fn sample(path: &Path) -> Option<Vec<u32>> {
    static START: Once = Once::new();
    const ARGB32: i32 = 0x26200A;
    let name: Vec<u16> = path.to_string_lossy().encode_utf16().chain(Some(0)).collect();
    unsafe {
        START.call_once(|| {
            let mut token = 0;
            let input = gp::GdiplusStartupInput { GdiplusVersion: 1, ..std::mem::zeroed() };
            gp::GdiplusStartup(&mut token, &input, null_mut());
        });
        let mut source: *mut gp::GpBitmap = null_mut();
        if gp::GdipCreateBitmapFromFile(name.as_ptr(), &mut source) != 0 || source.is_null() {
            return None;
        }
        let mut small: *mut gp::GpBitmap = null_mut();
        let mut g: *mut gp::GpGraphics = null_mut();
        let mut pixels = vec![0u32; 64 * 64];
        // && stops at the first failure, so a null bitmap or graphics is never passed on
        let read = gp::GdipCreateBitmapFromScan0(64, 64, 0, ARGB32, null(), &mut small) == 0
            && !small.is_null()
            && gp::GdipGetImageGraphicsContext(small.cast(), &mut g) == 0
            && !g.is_null()
            && gp::GdipDrawImageRectI(g, source.cast(), 0, 0, 64, 64) == 0
            && pixels.iter_mut().enumerate().all(|(i, p)| gp::GdipBitmapGetPixel(small, (i % 64) as i32, (i / 64) as i32, p) == 0);
        if !g.is_null() {
            gp::GdipDeleteGraphics(g);
        }
        if !small.is_null() {
            gp::GdipDisposeImage(small.cast());
        }
        gp::GdipDisposeImage(source.cast());
        read.then_some(pixels)
    }
}

/// (light theme, [bg, line, hover, active, accent, text, dim] as 0xRRGGBB): Material You, as Caelestia does it.
fn palette(pixels: &[u32], chosen: Option<bool>) -> (bool, [u32; 7]) {
    let channel = |p: u32, s: u32| ((p >> s) & 255) as u8;
    let colours: Vec<Rgb> = pixels.iter().map(|&p| Rgb::new(channel(p, 16), channel(p, 8), channel(p, 0))).collect();
    let brightness: f32 = colours.iter().map(|c| 0.299 * f32::from(c.red) + 0.587 * f32::from(c.green) + 0.114 * f32::from(c.blue)).sum();
    let light = chosen.unwrap_or(brightness / (colours.len().max(1) as f32 * 255.0) > 0.55);
    let counted = QuantizerCelebi::quantize(&colours, 128).color_to_count;
    let source = Score::score(&counted, None, None, Some(false)).first().copied().unwrap_or(Rgb::new(0x42, 0x85, 0xF4));
    let schemes = ThemeBuilder::with_source(source).build().schemes;
    let s = if light { schemes.light } else { schemes.dark };
    let hex = |c: Rgb| u32::from(c.red) << 16 | u32::from(c.green) << 8 | u32::from(c.blue);
    (light, [s.surface, s.outline_variant, s.surface_container, s.surface_container_high, s.primary, s.on_surface, s.on_surface_variant].map(hex))
}
