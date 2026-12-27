//! Disk cache for list thumbnails: one small file per picture row, keyed by path + size + write time.
//! Without it every visit to a folder of raws or videos decodes the same bytes again. The format is
//! deliberate: 12 header bytes ("RXT1", width, height) then raw BGRA rows — no encoder, no crate, and a
//! cache hit is a single read into a DIB section. Files live in %APPDATA%\rust-explorer\thumb-cache\.
use std::{fs, path::{Path, PathBuf}};

const MAGIC: u32 = 0x31545852; // "RXT1" little-endian

/// The cache folder, created on demand.
pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\thumb-cache")
}

fn hash(path: &Path, len: u64, mtime: u64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |b: u8| { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); };
    for b in path.to_string_lossy().as_bytes() { mix(*b); }
    for b in len.to_le_bytes() { mix(b); }
    for b in mtime.to_le_bytes() { mix(b); }
    h
}

fn hash_sized(path: &Path, len: u64, mtime: u64, w: i32, h: i32) -> u64 {
    let mut v = hash(path, len, mtime);
    for b in (w as u32).to_le_bytes() { v ^= b as u64; v = v.wrapping_mul(0x100000001b3); }
    for b in (h as u32).to_le_bytes() { v ^= b as u64; v = v.wrapping_mul(0x100000001b3); }
    v
}

/// The cache file's name for one row: the key in hex.
#[cfg(test)]
pub fn name(path: &Path, len: u64, mtime: u64) -> String {
    format!("{:016x}.bin", hash(path, len, mtime))
}

fn sized_name(path: &Path, len: u64, mtime: u64, w: i32, h: i32) -> String {
    format!("{:016x}.bin", hash_sized(path, len, mtime, w, h))
}

/// Reads a cached tile: (width, height, BGRA bytes). None = miss or junk.
pub fn load(path: &Path, len: u64, mtime: u64, edge: i32) -> Option<(i32, i32, Vec<u8>)> {
    load_in(&dir(), path, len, mtime, edge)
}

fn load_in(d: &Path, path: &Path, len: u64, mtime: u64, edge: i32) -> Option<(i32, i32, Vec<u8>)> {
    let raw = fs::read(d.join(sized_name(path, len, mtime, edge, edge))).ok()?;
    if raw.len() < 12 || raw.len() % 4 != 0 { return None; }
    let u32at = |i: usize| raw.get(i..i + 4).and_then(|s| <[u8; 4]>::try_from(s).ok()).map(u32::from_le_bytes);
    if u32at(0) != Some(MAGIC) { return None; }
    let (w, h) = (u32at(4)? as i32, u32at(8)? as i32);
    if w <= 0 || h <= 0 || w > 512 || h > 512 { return None; }
    let need = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if raw.len().checked_sub(12)? != need { return None; }
    Some((w, h, raw[12..].to_vec()))
}

/// Writes a tile; a full disk or a race loses one thumbnail, not the folder listing.
pub fn store(path: &Path, len: u64, mtime: u64, w: i32, h: i32, bgra: &[u8]) {
    store_in(&dir(), path, len, mtime, w, h, bgra);
    static STORES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    if STORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed).wrapping_add(1) % 256 == 0 {
        std::thread::spawn(prune);
    }
}

fn store_in(d: &Path, path: &Path, len: u64, mtime: u64, w: i32, h: i32, bgra: &[u8]) {
    if w <= 0 || h <= 0 || w > 512 || h > 512 { return; }
    let Some(need) = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)) else { return };
    if bgra.len() != need { return; }
    let mut buf = Vec::with_capacity(12 + bgra.len());
    buf.extend_from_slice(&MAGIC.to_le_bytes());
    buf.extend_from_slice(&(w as u32).to_le_bytes());
    buf.extend_from_slice(&(h as u32).to_le_bytes());
    buf.extend_from_slice(bgra);
    let key = sized_name(path, len, mtime, w, h);
    if fs::create_dir_all(d).is_ok() {
        let tmp = d.join(format!("{key}.{}.tmp", std::process::id()));
        if fs::write(&tmp, &buf).is_ok() && fs::rename(&tmp, d.join(&key)).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}

/// The folder is capped: past `CAP` files the oldest go, until `KEEP` remain. Run from a background thread.
pub fn prune() {
    const CAP: usize = 2048;
    const KEEP: usize = 1536;
    let Ok(rd) = fs::read_dir(dir()) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd.flatten()
        .filter(|e| e.path().extension().is_some_and(|e| e == "bin"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= CAP { return; }
    files.sort_by_key(|(t, _)| *t);
    let excess = files.len() - KEEP;
    for (_, p) in files.into_iter().take(excess) { let _ = fs::remove_file(p); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf { std::env::temp_dir().join(format!("rx-thumb-test-{}-{name}", std::process::id())) }

    #[test]
    fn key_changes_with_size_and_time_and_differs_per_path() {
        let a = Path::new(r"C:\a.png");
        let base = name(a, 10, 100);
        assert_eq!(base, name(a, 10, 100)); // stable
        assert_ne!(base, name(a, 11, 100)); // a rewrite re-keys
        assert_ne!(base, name(a, 10, 101));
        assert_ne!(base, name(Path::new(r"C:\b.png"), 10, 100));
    }

    #[test]
    fn store_then_load_roundtrips_the_tile() {
        let d = tmp("roundtrip");
        let p = Path::new(r"C:\x\y.jpg");
        let bgra = vec![7u8; 96 * 96 * 4];
        store_in(&d, p, 5, 6, 96, 96, &bgra);
        let (w, h, out) = load_in(&d, p, 5, 6, 96).expect("roundtrip");
        assert_eq!((w, h), (96, 96));
        assert_eq!(out, bgra);
        assert!(load_in(&d, p, 5, 6, 128).is_none()); // zoom size change misses instead of wrong tile
        assert!(load_in(&d, p, 5, 7, 96).is_none());
        assert!(load_in(&d, p, 9, 6, 96).is_none());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn junk_files_are_misses_not_panics() {
        let d = tmp("junk");
        let p = Path::new(r"C:\junk.png");
        let _ = fs::create_dir_all(&d);
        let f = d.join(sized_name(p, 1, 1, 96, 96));
        let _ = fs::write(&f, b"not a tile");
        assert!(load_in(&d, p, 1, 1, 96).is_none());
        let _ = fs::write(&f, [0u8; 11]); // too short for the header
        assert!(load_in(&d, p, 1, 1, 96).is_none());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn store_rejects_a_size_mismatch() {
        let d = tmp("mismatch");
        let p = Path::new(r"C:\mismatch.png");
        store_in(&d, p, 1, 1, 10, 10, &[0u8; 3]); // 300 bytes declared, 3 given
        assert!(load_in(&d, p, 1, 1, 10).is_none());
        let _ = fs::remove_dir_all(d);
    }
}
