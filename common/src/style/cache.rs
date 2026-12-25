//! Cached readers/writers backed by %ProgramData%\WinRust files; a change is seen within a second (`stale`).
use super::{data_dir, data_file, storage::{read_file_in, write_file_in}};
use std::{
    io,
    path::Path,
    sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed},
};

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The folder's own write time as last seen: it moves whenever a file in it is replaced, which is how `write_file` writes.
struct Folder {
    checked: AtomicU64, // ms
    wrote: AtomicU64,   // its write time, ns
    moved: AtomicU64,   // ms: when a new write time was noticed
}

impl Folder {
    const fn new() -> Folder {
        Folder { checked: AtomicU64::new(0), wrote: AtomicU64::new(0), moved: AtomicU64::new(0) }
    }
    /// A value read at `at` (ms) has to be read again. One look at the folder a second stands in for opening every
    /// settings file each second (15 files, 3 to 9 ms on the bar's thread).
    fn stale(&self, at: u64, now: u64, wrote: impl FnOnce() -> u64) -> bool {
        let age = now.saturating_sub(at);
        if at == 0 || age > 10_000 {
            return true; // a file edited in place does not move the folder's time
        }
        if age <= 1000 {
            return false;
        }
        if now.saturating_sub(self.checked.load(Relaxed)) > 1000 {
            self.checked.store(now, Relaxed);
            let t = wrote();
            if self.wrote.swap(t, Relaxed) != t {
                self.moved.store(now, Relaxed);
            }
        }
        self.moved.load(Relaxed) >= at
    }
}

/// Whether a value of %ProgramData%\WinRust read at `at` may have changed on the disk.
pub(super) fn stale(at: u64) -> bool {
    static DATA: Folder = Folder::new();
    DATA.stale(at, now_ms(), || {
        let t = data_dir().and_then(|d| d.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok());
        t.map_or(0, |d| d.as_nanos() as u64)
    })
}

#[cfg(test)]
#[test]
fn a_value_is_read_again_only_after_the_folder_changed_or_ten_seconds() {
    let f = Folder::new();
    let t = 1_000_000;
    assert!(f.stale(0, t, || 5)); // never read
    assert!(!f.stale(t, t + 900, || unreachable!()));
    assert!(f.stale(t, t + 1100, || 5)); // the first look at the folder: nothing to compare with
    let read = t + 1100;
    assert!(!f.stale(read + 1, read + 2200, || 5));
    assert!(f.stale(read + 1, read + 3300, || 6)); // a file was replaced
    assert!(f.stale(read + 2, read + 3400, || unreachable!())); // another value, the same change, no second look
    assert!(!f.stale(read + 3400, read + 5000, || 6));
    assert!(f.stale(read + 3400, read + 13_500, || 6));
}

pub(super) struct Flag {
    file: &'static str,
    val: AtomicU8, // 0 off, 1 on, MAX not read yet
    at: AtomicU64,
}

impl Flag {
    pub(super) const fn new(file: &'static str) -> Flag {
        Flag { file, val: AtomicU8::new(u8::MAX), at: AtomicU64::new(0) }
    }
    pub(super) fn get_in(&self, dir: Option<&Path>, default: impl FnOnce() -> bool) -> bool {
        if self.val.load(Relaxed) == u8::MAX || stale(self.at.load(Relaxed)) {
            let on = read_file_in(dir, self.file).map_or_else(default, |s| s.trim() == "1");
            self.val.store(on as u8, Relaxed);
            self.at.store(now_ms().max(1), Relaxed);
        }
        self.val.load(Relaxed) == 1
    }
    pub(super) fn get(&self, default: impl FnOnce() -> bool) -> bool {
        self.get_in(data_dir().as_deref(), default)
    }
    pub(super) fn set_in(&self, dir: Option<&Path>, on: bool) -> io::Result<()> {
        write_file_in(dir, self.file, if on { "1" } else { "0" })?;
        self.val.store(on as u8, Relaxed);
        self.at.store(now_ms().max(1), Relaxed);
        Ok(())
    }
    pub(super) fn set(&self, on: bool) -> io::Result<()> {
        self.set_in(data_dir().as_deref(), on)
    }
    pub(super) fn invalidate(&self) {
        self.val.store(u8::MAX, Relaxed);
        self.at.store(0, Relaxed);
    }
    /// Back to the default: the file goes, the next `get` asks the default again.
    pub(super) fn clear(&self) {
        self.invalidate();
        if let Some(f) = data_file(self.file) {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// A small integer setting in %ProgramData%\WinRust\<file>, read again when it changed (`stale`).
pub(super) struct CachedU8 {
    file: &'static str,
    val: AtomicU8,
    at: AtomicU64,
}

impl CachedU8 {
    pub(super) const fn new(file: &'static str, init: u8) -> CachedU8 {
        CachedU8 { file, val: AtomicU8::new(init), at: AtomicU64::new(0) }
    }
    pub(super) fn get_in(&self, dir: Option<&Path>, parse: impl FnOnce(Option<String>) -> u8) -> u8 {
        if stale(self.at.load(Relaxed)) {
            self.val.store(parse(read_file_in(dir, self.file)), Relaxed);
            self.at.store(now_ms().max(1), Relaxed);
        }
        self.val.load(Relaxed)
    }
    pub(super) fn get(&self, parse: impl FnOnce(Option<String>) -> u8) -> u8 {
        self.get_in(data_dir().as_deref(), parse)
    }
    pub(super) fn set_in(&self, dir: Option<&Path>, val: u8, text: &str) -> io::Result<()> {
        write_file_in(dir, self.file, text)?;
        self.val.store(val, Relaxed);
        self.at.store(now_ms().max(1), Relaxed);
        Ok(())
    }
    pub(super) fn set(&self, val: u8, text: &str) -> io::Result<()> {
        self.set_in(data_dir().as_deref(), val, text)
    }
    pub(super) fn invalidate(&self) {
        self.at.store(0, Relaxed);
    }
}

/// A structured setting in %ProgramData%\WinRust\<file>, read again when it changed (`stale`).
pub(super) struct Cached<T> {
    file: &'static str,
    val: std::sync::Mutex<T>,
    at: AtomicU64,
}

impl<T: Clone> Cached<T> {
    pub(super) const fn new(file: &'static str, init: T) -> Cached<T> {
        Cached { file, val: std::sync::Mutex::new(init), at: AtomicU64::new(0) }
    }
    pub(super) fn get_in(&self, dir: Option<&Path>, parse: impl FnOnce(Option<&str>) -> T) -> T {
        let mut slot = self.val.lock().unwrap_or_else(|e| e.into_inner());
        if stale(self.at.load(Relaxed)) {
            *slot = parse(read_file_in(dir, self.file).as_deref());
            self.at.store(now_ms().max(1), Relaxed);
        }
        slot.clone()
    }
    pub(super) fn get(&self, parse: impl FnOnce(Option<&str>) -> T) -> T {
        self.get_in(data_dir().as_deref(), parse)
    }
    pub(super) fn store(&self, val: T) {
        *self.val.lock().unwrap_or_else(|e| e.into_inner()) = val;
        self.at.store(now_ms().max(1), Relaxed);
    }
    pub(super) fn invalidate(&self) {
        self.at.store(0, Relaxed);
    }
}

