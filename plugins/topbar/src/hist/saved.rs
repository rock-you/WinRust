//! The pinned texts outlive a restart (#3684): %LOCALAPPDATA%\WinRust\clipboard-pins.bin, encrypted by Windows for this
//! user (DPAPI), because a pinned text can be a password. Nothing else of the history is written, and the file goes
//! with the last pinned text.

use super::*;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"WinRust\clipboard-pins.bin"))
}

/// The pinned texts in their order, each behind its length in bytes.
pub(super) fn pack(v: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    for e in v.iter().filter(|e| e.pinned) {
        if let Content::Text(s) = &e.content {
            out.extend((s.len() as u32).to_le_bytes()); // MAX_TEXT_UNITS keeps it far below 4 GB
            out.extend(s.as_bytes());
        }
    }
    out
}

/// None when the bytes are not whole: half a list would be written back as the full one.
fn unpack(mut b: &[u8]) -> Option<Vec<Entry>> {
    let mut texts = Vec::new();
    while !b.is_empty() {
        let (len, rest) = b.split_first_chunk::<4>()?;
        let (text, rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        texts.push(std::str::from_utf8(text).ok()?.to_string());
        b = rest;
    }
    let n = texts.len() as u64;
    Some((0..).zip(texts).map(|(i, s)| Entry { content: Content::Text(s), pinned: true, protected: false, order: n - i }).collect())
}

/// Encrypts or decrypts for the current user, without ever showing a window.
fn crypt(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len().try_into().ok()?, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        let ok = if protect {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Some(bytes)
    }
}

pub(super) fn read() -> Vec<Entry> {
    file().and_then(|f| read_from(&f)).unwrap_or_default()
}

fn read_from(f: &Path) -> Option<Vec<Entry>> {
    unpack(&crypt(&std::fs::read(f).ok()?, false)?)
}

/// A disk that refuses costs only the restart: the entries stay in the panel, and the next change writes them all again.
pub(super) fn write(pins: &[u8]) {
    if let Some(f) = file() {
        write_to(&f, pins);
    }
}

fn write_to(f: &Path, pins: &[u8]) {
    if pins.is_empty() {
        let _ = winrust_common::user_fs::remove_file(f);
    } else if let Some(b) = crypt(pins, true) {
        let _ = winrust_common::user_fs::write_atomic(f, &b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hist::store::{push, toggle_pin, toggle_protection};

    #[test]
    fn only_pinned_texts_come_back_in_their_order() {
        let mut v = Vec::new();
        for s in ["one", "\u{43F}\u{430}\u{440}\u{43E}\u{43B}\u{44C}", "three", "four"] {
            push(&mut v, Content::Text(s.into()));
        }
        push(&mut v, Content::Files(vec![r"C:\a.txt".into()]));
        for text in ["one", "\u{43F}\u{430}\u{440}\u{43E}\u{43B}\u{44C}"] {
            let i = v.iter().position(|e| e.content == Content::Text(text.into())).unwrap();
            toggle_pin(&mut v, i);
        }
        let i = v.iter().position(|e| matches!(e.content, Content::Files(_))).unwrap();
        toggle_pin(&mut v, i);
        let i = v.iter().position(|e| e.content == Content::Text("four".into())).unwrap();
        toggle_protection(&mut v, i);

        let dir = std::env::temp_dir().join(format!("winrust-pins-{}", std::process::id()));
        let f = dir.join("clipboard-pins.bin");
        write_to(&f, &pack(&v));
        let raw = std::fs::read(&f).unwrap();
        assert!(!raw.windows(3).any(|w| w == b"one"), "not readable in the file");
        let mut back = read_from(&f).unwrap();
        let pinned: Vec<_> = v.iter().filter(|e| e.pinned && matches!(e.content, Content::Text(_))).map(|e| &e.content).collect();
        assert_eq!(back.iter().map(|e| &e.content).collect::<Vec<_>>(), pinned);
        assert_eq!(pinned.len(), 2);

        push(&mut back, Content::Text("new".into()));
        assert!(back[0].pinned && back[1].pinned && !back[2].pinned, "a copy after the restart goes below the pins");

        write_to(&f, &[]);
        assert!(!f.exists(), "no pins, no file");
        assert!(read_from(&f).is_none());
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn a_damaged_file_is_not_half_read() {
        let e = |s: &str| Entry { content: Content::Text(s.into()), pinned: true, protected: false, order: 1 };
        let whole = pack(&[e("first"), e("second")]);
        assert_eq!(unpack(&whole).unwrap().len(), 2);
        assert!(unpack(&whole[..whole.len() - 1]).is_none());
        assert!(unpack(&[255, 255, 255, 255, 0]).is_none());
        assert!(crypt(b"not ours", false).is_none());
    }
}
