//! One-pass directory enumeration through FindFirstFileExW with the large-fetch flag: a row's data (name,
//! size, write time, attributes) rides on the find handle, so a folder of 100k entries costs one enumeration
//! instead of a stat per file. Names are cut at the first NUL — the rest of a win32 buffer is garbage, not
//! part of the name. Find order is roughly alphabetical on NTFS, but callers must not rely on it.
#![allow(dead_code)]
use std::{path::Path, time::SystemTime};

/// One directory entry as the enumeration saw it (no following of links: a junction reports as a directory
/// with a link's size, like Explorer shows it).
pub struct Entry { pub name: String, pub size: u64, pub time: u64, pub dir: bool, pub hidden: bool, pub reparse: bool }

const REPARSE: u32 = 0x400; // FILE_ATTRIBUTE_REPARSE_POINT
const DIRECTORY: u32 = 0x10; // FILE_ATTRIBUTE_DIRECTORY
const HIDDEN: u32 = 0x2; // FILE_ATTRIBUTE_HIDDEN

/// The FILETIME ticks of a win32 find-data timestamp pair (what `Row.time` holds).
pub fn ticks(ft: (u32, u32)) -> u64 { ((ft.1 as u64) << 32) | ft.0 as u64 }

/// Everything directly under `dir`, in find order, "." and ".." gone. None = `dir` itself is unreadable.
pub fn entries(dir: &Path) -> Option<Vec<Entry>> {
    use windows_sys::Win32::{Foundation::{GetLastError, INVALID_HANDLE_VALUE}, Storage::FileSystem::*};
    let mut pat = dir.as_os_str().to_os_string();
    pat.push("\\*");
    let wide: Vec<u16> = pat.to_string_lossy().encode_utf16().chain([0]).collect();
    let mut out = vec![];
    unsafe {
        let mut fd: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileExW(wide.as_ptr(), FindExInfoBasic, &mut fd as *mut _ as _, FindExSearchNameMatch, std::ptr::null(), FIND_FIRST_EX_LARGE_FETCH);
        if h == INVALID_HANDLE_VALUE {
            // an empty directory answers no entries; a missing or denied one cannot be opened at all
            return if GetLastError() == windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND { Some(out) } else { None };
        }
        loop {
            let len = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(fd.cFileName.len());
            let name = String::from_utf16_lossy(&fd.cFileName[..len]);
            if name != "." && name != ".." {
                let a = fd.dwFileAttributes;
                out.push(Entry {
                    name,
                    size: (fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64,
                    time: ticks((fd.ftLastWriteTime.dwLowDateTime, fd.ftLastWriteTime.dwHighDateTime)),
                    dir: a & DIRECTORY != 0,
                    hidden: a & HIDDEN != 0,
                    reparse: a & REPARSE != 0,
                });
            }
            if FindNextFileW(h, &mut fd) == 0 {
                FindClose(h);
                break;
            }
        }
    }
    Some(out)
}

/// The write time of `p` as ticks, for cache validation. None = unreadable (never cache against that).
pub fn write_time(p: &Path) -> Option<u64> {
    fs::metadata(p).ok()?.modified().ok().map(|t| {
        t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
    })
}

use std::fs;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn tmp(tag: &str) -> PathBuf { std::env::temp_dir().join(format!("rx-enum-{tag}-{}", std::process::id())) }

    #[test]
    fn entries_list_sizes_times_and_flags_in_one_pass() {
        let d = tmp("basic");
        let _ = fs::create_dir_all(d.join("sub"));
        fs::write(d.join("a.txt"), "hello").unwrap(); // 5 bytes
        fs::write(d.join("b.bin"), [0u8; 70000]).unwrap();
        let mut es = entries(&d).unwrap();
        es.sort_by(|a, b| a.name.cmp(&b.name));
        let names: Vec<&str> = es.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "b.bin", "sub"]);
        let a = es.iter().find(|e| e.name == "a.txt").unwrap();
        assert_eq!((a.size, a.dir, a.hidden), (5, false, false));
        let b = es.iter().find(|e| e.name == "b.bin").unwrap();
        assert_eq!(b.size, 70000);
        let s = es.iter().find(|e| e.name == "sub").unwrap();
        assert!(s.dir && s.size == 0);
        assert!(es.iter().all(|e| e.time > 0));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn dot_and_dotdot_never_appear_and_an_empty_dir_is_not_an_error() {
        let d = tmp("empty");
        fs::create_dir_all(&d).unwrap();
        let es = entries(&d).unwrap();
        assert!(es.is_empty());
        assert!(entries(&d.join("missing")).is_none());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unicode_names_survive_the_utf16_roundtrip() {
        let d = tmp("uni");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("报告_文档.docx"), "x").unwrap();
        let es = entries(&d).unwrap();
        assert_eq!(es.len(), 1);
        assert_eq!(es[0].name, "报告_文档.docx");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ticks_reassembles_a_filetime_from_both_halves() {
        assert_eq!(ticks((1, 0)), 1);
        assert_eq!(ticks((0, 1)), 1 << 32);
        assert_eq!(ticks((u32::MAX, 7)), (7u64 << 32) | u32::MAX as u64);
    }
}
