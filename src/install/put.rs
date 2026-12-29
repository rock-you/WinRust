//! Copies an unpacked plugin exe into place. Also a test target (std and the t!/tf! texts only).
use std::{fs, io, path::{Path, PathBuf}, thread, time::Duration};
use winrust_common::tf;

#[path = "staging.rs"]
pub(crate) mod staging;

/// The unpacked exe is still there. An antivirus may delete it between unpacking and copying; the copy would then fail
/// with "cannot find the file" next to the destination's name, as if the installed program were missing.
pub(crate) fn staged(src: &Path) -> Result<(), String> {
    if src.is_file() {
        return Ok(());
    }
    Err(tf!("{}: распакованного файла нет, возможно, его удалил антивирус", "{}: the unpacked file is gone, an antivirus may have removed it", ar: "{}: اختفى الملف المفكوك ضغطه، وربما أزاله برنامج مكافحة الفيروسات", ja: "{}: 展開したファイルがありません。ウイルス対策ソフトが削除した可能性があります", pt: "{}: o arquivo descompactado sumiu; talvez um antivírus o tenha removido", zh: "{}：解压的文件不见了，可能已被杀毒软件删除", es: "{}: el archivo desempaquetado ya no está; puede que un antivirus lo haya eliminado", de: "{}: Die entpackte Datei fehlt; möglicherweise hat ein Antivirenprogramm sie entfernt", fr: "{} : le fichier décompressé a disparu ; un antivirus l’a peut-être supprimé", tr: "{}: çıkarılan dosya yok; bir antivirüs programı onu silmiş olabilir", tw: "{}：解壓縮的檔案不見了，可能已被防毒軟體刪除", uk: "{}: розпакованого файлу немає, можливо, його видалив антивірус", pl: "{}: rozpakowany plik zniknął, mógł go usunąć antywirus", src.display()))
}

/// taskkill can return before Windows or an antivirus scan releases a file.
fn retry<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..30 {
        match op() {
            Err(e) if matches!(e.raw_os_error(), Some(32 | 5)) => thread::sleep(Duration::from_millis(200)),
            result => return result,
        }
    }
    op()
}

/// swap_all owns <name>.new and can run concurrently. The PID lets cleanup skip live installers.
fn reserve(dst: &Path) -> io::Result<PathBuf> {
    for n in 0..staging::SLOTS {
        let tmp = dst.with_added_extension(format!("install-{}-{n}", std::process::id()));
        match fs::File::create_new(&tmp) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => return result.map(|_| tmp),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// A failed direct copy can delete the installed exe. Retry the copy into one reserved
/// sibling, then retry only the rename while Windows releases the previous executable.
pub(crate) fn put(src: &Path, dst: &Path) -> Result<(), String> {
    staged(src)?;
    for stale in staging::leftovers(dst) {
        let _ = retry(|| fs::remove_file(&stale));
    }
    let tmp = retry(|| reserve(dst)).map_err(|e| format!("{}: {e}", dst.display()))?;
    retry(|| fs::copy(src, &tmp))
        .map_err(|e| staged(src).err().unwrap_or_else(|| format!("{}: {e}", dst.display())))
        .and_then(|_| retry(|| fs::rename(&tmp, dst)).map_err(|e| format!("{}: {e}", dst.display())))
        .map_err(|mut err| {
            if let Err(e) = retry(|| fs::remove_file(&tmp)) && e.kind() != io::ErrorKind::NotFound {
                err.push_str(&format!("; {}: {e}", tmp.display()));
            }
            err
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("winrust-put-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn copies_the_unpacked_exe() {
        let d = dir("copy");
        let (src, dst) = (d.join("tmp.exe"), d.join("installed.exe"));
        fs::write(&src, b"new").unwrap();
        fs::write(&dst, b"old").unwrap();
        put(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"new");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn read_failure_keeps_the_installed_exe_and_cleans_up_the_partial_copy() {
        let d = dir("locked-source");
        let (src, dst) = (d.join("tmp.exe"), d.join("installed.exe"));
        fs::write(&src, vec![1; 1024 * 1024]).unwrap();
        fs::write(&dst, b"old").unwrap();
        let locked = fs::File::open(&src).unwrap();
        locked.lock().unwrap(); // opening the source succeeds, reading its bytes fails
        assert!(put(&src, &dst).is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"old");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
        drop(locked);
        put(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), fs::read(&src).unwrap());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn blocked_rename_leaves_the_original_and_removes_the_staged_copy() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("blocked-rename");
        let (src, dst) = (d.join("tmp.exe"), d.join("installed.exe"));
        fs::write(&src, b"new").unwrap();
        fs::write(&dst, b"old").unwrap();
        let busy = fs::OpenOptions::new().read(true).share_mode(3).open(&dst).unwrap(); // read/write, no delete
        assert!(put(&src, &dst).is_err());
        drop(busy);
        assert_eq!(fs::read(&dst).unwrap(), b"old");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn rename_retries_until_the_installed_exe_is_released() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("retry-rename");
        let (src, dst) = (d.join("tmp.exe"), d.join("installed.exe"));
        fs::write(&src, b"new").unwrap();
        fs::write(&dst, b"old").unwrap();
        let busy = fs::OpenOptions::new().read(true).share_mode(3).open(&dst).unwrap();
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(400));
            drop(busy);
        });
        put(&src, &dst).unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn first_install_retries_stale_cleanup_and_skips_active_staging_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("collision");
        let (src, dst) = (d.join("tmp.exe"), d.join("installed.exe"));
        let other = dst.with_added_extension(format!("install-{}-0", std::process::id()));
        let abandoned = dst.with_added_extension("install-4294967295-0");
        fs::write(&abandoned, b"partial").unwrap();
        let busy = fs::OpenOptions::new().read(true).share_mode(3).open(&abandoned).unwrap();
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(400));
            drop(busy);
        });
        fs::write(&other, b"unrelated").unwrap();
        fs::write(&src, b"new").unwrap();
        put(&src, &dst).unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"new");
        assert_eq!(fs::read(&other).unwrap(), b"unrelated");
        assert!(!abandoned.exists());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 3);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_missing_source_is_named_not_the_installed_copy() {
        let d = dir("gone");
        let (src, dst) = (d.join("plugin-launcher-tmp-1").join("rust-explorer.exe"), d.join("rust-explorer.exe"));
        fs::write(&dst, b"old").unwrap();
        let e = put(&src, &dst).unwrap_err();
        assert!(e.starts_with(&src.display().to_string()), "{e}");
        assert!(!e.contains(&dst.display().to_string()), "{e}");
        assert!(e.contains("антивирус"), "tests run in Russian: {e}");
        assert_eq!(fs::read(&dst).unwrap(), b"old", "the installed copy is left alone");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn staged_accepts_only_a_file() {
        let d = dir("staged");
        assert!(staged(&d).is_err(), "a folder is not an exe");
        fs::write(d.join("a.exe"), b"x").unwrap();
        assert!(staged(&d.join("a.exe")).is_ok());
        let _ = fs::remove_dir_all(&d);
    }
}
