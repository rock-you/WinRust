//! The Caelestia style's colours from the wallpaper (Material You). Every program showing the style reads them; the bar
//! and Settings make them (`make`). They have their own per-user files, so colors.txt is never touched.

use super::palette::parse_colors;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

#[cfg(feature = "caelestia")]
mod make;
#[cfg(feature = "caelestia")]
pub use make::{Scheme, refresh};

const COLORS: &str = "caelestia-colors.txt";

static KEPT: Mutex<Option<(Instant, [u32; 8])>> = Mutex::new(None);

fn env_file(var: &str, rest: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(|d| PathBuf::from(d).join(rest))
}

fn read_colors() -> [u32; 8] {
    parse_colors(&env_file("LOCALAPPDATA", COLORS).and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
}

fn is_light(bg: u32) -> bool {
    bg != u32::MAX && (bg & 255) + ((bg >> 8) & 255) + ((bg >> 16) & 255) > 382
}

/// The saved colours (COLORREF, u32::MAX = none), read again after a second or a `reload`.
pub(super) fn colors() -> [u32; 8] {
    #[cfg(feature = "caelestia")]
    make::watch();
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, c)) = *kept {
        if at.elapsed().as_millis() < 1000 { return c; }
    }
    let c = read_colors();
    *kept = Some((Instant::now(), c));
    c
}

pub(super) fn light() -> bool {
    is_light(colors()[0])
}

pub(super) fn invalidate() {
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}
