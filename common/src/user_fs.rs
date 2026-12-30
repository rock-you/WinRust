//! `std::fs` for the signed-in user's own files, for programs that run elevated without a UAC prompt (the bar, the task
//! manager). The user can turn a folder in their profile into a junction to a system folder: every call here has only the
//! user's rights (`launch::with_user_rights`), so it cannot write or delete more than they could. In a program with normal
//! rights it is `std::fs`. Not for %ProgramData%\WinRust: those files are the administrators'.
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::GENERIC_READ,
    Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE, GetFinalPathNameByHandleW},
};

/// Several file calls at once. Only file calls: see `with_user_rights`.
pub fn run<T>(f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    crate::launch::with_user_rights(f).unwrap_or_else(|| Err(io::ErrorKind::PermissionDenied.into()))
}

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    run(|| fs::write(path, bytes))
}

/// `style::write_atomic_bytes`: the whole file or the old one.
pub fn write_atomic(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    run(|| crate::style::write_atomic_bytes(path.as_ref(), bytes.as_ref()))
}

/// The file, made if missing, to add to its end.
pub fn append(path: impl AsRef<Path>) -> io::Result<File> {
    run(|| OpenOptions::new().create(true).append(true).open(path))
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    run(|| fs::remove_file(path))
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    run(|| fs::rename(from, to))
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    run(|| fs::copy(from, to))
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    run(|| fs::create_dir_all(path))
}

/// A new, empty file for Windows' own code (Media Foundation, GDI+, COM) that takes a path and writes with this program's
/// rights. An old file at `path` goes. As long as the handle is open neither the file nor a folder above it can be renamed or
/// deleted, and the path returned has no links in it: it leads to this file and no other.
pub fn hold_new(path: &Path) -> io::Result<(File, PathBuf)> {
    let held = run(|| {
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        // reading only: the one who writes may refuse to share the file with another writer
        OpenOptions::new().write(true).create_new(true).access_mode(GENERIC_READ).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(path)
    })?;
    let mut buf = vec![0u16; 32_768];
    let n = unsafe { GetFinalPathNameByHandleW(held.as_raw_handle() as _, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    let real = PathBuf::from(std::ffi::OsString::from_wide(plain(&mut buf[..n])));
    Ok((held, real))
}

/// `\\?\C:\x` as `C:\x` and `\\?\UNC\server\x` as `\\server\x`: GDI+ and Media Foundation know only these.
fn plain(path: &mut [u16]) -> &[u16] {
    let starts = |p: &[u16], s: &str| p.iter().copied().take(s.len()).eq(s.encode_utf16());
    if starts(path, r"\\?\UNC\") {
        path[6] = b'\\' as u16;
        &path[6..]
    } else if starts(path, r"\\?\") && path.get(5) == Some(&(b':' as u16)) {
        &path[4..]
    } else {
        path
    }
}

/// Has `save` write a file beside `path` (see `hold_new`), which then takes the place of `path`. False: nothing changed.
pub fn write_by(path: &Path, save: impl FnOnce(&Path) -> bool) -> bool {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let Some(name) = path.file_name() else { return false };
    let mut tmp = std::ffi::OsString::from(".");
    tmp.push(name);
    tmp.push(format!(".{}.{}.tmp", std::process::id(), SEQ.fetch_add(1, Relaxed)));
    let tmp = path.with_file_name(tmp);
    let Ok((held, real)) = hold_new(&tmp) else { return false };
    let saved = save(&real);
    drop(held); // a held file cannot be renamed
    let done = saved && rename(&tmp, path).is_ok();
    if !done {
        let _ = remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winrust-user-fs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_long_path_becomes_a_plain_one() {
        for (long, short) in [(r"\\?\C:\a\b.txt", r"C:\a\b.txt"), (r"\\?\UNC\server\a.txt", r"\\server\a.txt"), (r"\\?\Volume{1}\a", r"\\?\Volume{1}\a"), (r"C:\a", r"C:\a")] {
            let mut p: Vec<u16> = long.encode_utf16().collect();
            assert_eq!(String::from_utf16_lossy(plain(&mut p)), short);
        }
    }

    #[test]
    fn a_held_file_cannot_be_swapped_and_its_path_has_no_junction() {
        let dir = folder("held");
        let (real_dir, link) = (dir.join("real"), dir.join("link"));
        fs::create_dir(&real_dir).unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&real_dir).output().unwrap();
        assert!(made.status.success(), "{made:?}");

        let (held, real) = hold_new(&link.join("a.bin")).unwrap();
        assert!(!real.components().any(|c| c.as_os_str() == "link"), "{real:?}");
        fs::write(&real, b"by another writer").unwrap();
        assert!(fs::remove_file(&real).is_err());
        assert!(fs::rename(&real_dir, dir.join("moved")).is_err(), "nor can its folder be moved away");
        drop(held);
        assert_eq!(fs::read(real_dir.join("a.bin")).unwrap(), b"by another writer");

        fs::remove_dir(&link).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_was_not_saved_leaves_the_old_one() {
        let dir = folder("by");
        let f = dir.join("a.txt");
        assert!(write_by(&f, |p| fs::write(p, "one").is_ok()));
        assert!(!write_by(&f, |p| { fs::write(p, "half").unwrap(); false }));
        assert_eq!(fs::read_to_string(&f).unwrap(), "one");
        assert!(write_by(&f, |p| fs::write(p, "two").is_ok()));
        assert_eq!(fs::read_to_string(&f).unwrap(), "two");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing is left beside it");
        fs::remove_dir_all(dir).unwrap();
    }
}
