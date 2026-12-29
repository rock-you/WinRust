//! `%LOCALAPPDATA%\caelestia.ini`, shared with the bar. Made with the defaults on first run.

const DEFAULTS: &str = "; Saved changes apply within a few seconds.\r\n\
; size of the dashboard, in percent\r\ndashboard=125\r\n\
; frame thickness and corner roundness, in pixels at 100% scaling\r\nframe=10\r\ncorner=20\r\n\
; shadow strength, 0 to 100\r\nshadow=38\r\n\
; mode=auto, light or dark (Windows and the bar). auto: the wallpaper chooses\r\nmode=auto\r\n\
; one-colour app logos on the bar\r\nlogos=on\r\n";

pub struct Config {
    pub frame: i32,
    pub corner: i32,
    pub shadow: i32,
}

pub fn load() -> Config {
    let text = winrust_common::style::caelestia_ini::path()
        .map(|file| std::fs::read_to_string(&file).unwrap_or_else(|e| {
            // only a missing file is made: one that cannot be read holds the user's choices
            if e.kind() == std::io::ErrorKind::NotFound {
                let _ = winrust_common::style::write_atomic_bytes(&file, DEFAULTS.as_bytes());
            }
            DEFAULTS.to_string()
        }))
        .unwrap_or_default();
    let get = |key: &str| winrust_common::style::caelestia_ini::value(&text, key);
    let number = |key: &str, default: i32, min: i32, max: i32| get(key).and_then(|v| v.parse().ok()).unwrap_or(default).clamp(min, max);
    Config { frame: number("frame", 10, 2, 40), corner: number("corner", 20, 0, 60), shadow: number("shadow", 38, 0, 100) }
}
