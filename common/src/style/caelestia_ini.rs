//! `%LOCALAPPDATA%\caelestia.ini`: the one reader for every program.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Instant;

pub fn path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("caelestia.ini"))
}

/// The value of `key` in the file's text, trimmed and in lower case.
pub fn value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.trim().trim_start_matches('\u{feff}').split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_ascii_lowercase())
}

/// `text` with `key` set to `v`; every other line stays as it was.
pub fn with_value(text: &str, key: &str, v: &str) -> String {
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| match l.trim().trim_start_matches('\u{feff}').split_once('=') {
            Some((k, _)) if k.trim().eq_ignore_ascii_case(key) => {
                found = true;
                format!("{key}={v}")
            }
            _ => l.to_string(),
        })
        .collect();
    if !found {
        out.push(format!("{key}={v}"));
    }
    out.join("\r\n") + "\r\n"
}

/// Saves `key=v`. A missing file is made; one that cannot be read is left alone.
pub fn try_set(key: &str, v: &str) -> std::io::Result<()> {
    let path = path().ok_or(std::io::ErrorKind::NotFound)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    super::write_atomic_bytes(&path, with_value(&text, key, v).as_bytes())
}

/// `value` of the saved file, re-read every two seconds.
pub fn setting(key: &str) -> Option<String> {
    thread_local! { static KEPT: RefCell<Option<(Instant, String)>> = const { RefCell::new(None) }; }
    KEPT.with_borrow_mut(|kept| {
        if kept.as_ref().is_none_or(|(at, _)| at.elapsed().as_secs() >= 2) {
            let text = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
            *kept = Some((Instant::now(), text));
        }
        value(&kept.as_ref()?.1, key)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_a_value_keeps_the_other_lines() {
        let text = "; note\r\nframe=10\r\nMode = auto\r\n";
        assert_eq!(with_value(text, "mode", "dark"), "; note\r\nframe=10\r\nmode=dark\r\n");
        assert_eq!(with_value("frame=10", "mode", "light"), "frame=10\r\nmode=light\r\n");
        assert_eq!(value(&with_value("", "mode", "light"), "mode").as_deref(), Some("light"));
    }
}
