//! Desktop-user download state. Never take an Explorer target from a marker.
use std::{fs, io::Read, path::{Path, PathBuf}};
use winrust_common::{dev_updates::DevBuild, install::desktop_dev_downloads_dir, launch::as_user};

fn ordinary(path: &Path, directory: bool) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.file_attributes() & 0x400 == 0 && if directory { m.is_dir() } else { m.is_file() }
    })
}

fn safe_dir(dir: &Path) -> bool {
    dir.is_absolute() && dir.ancestors().collect::<Vec<_>>().into_iter().rev().all(|p| ordinary(p, true))
}

fn marker(dir: &Path, name: &str) -> Option<String> {
    let path = dir.join(name);
    if !safe_dir(dir) || !ordinary(&path, false) { return None; }
    let mut text = String::new();
    fs::File::open(path).ok()?.take(16385).read_to_string(&mut text).ok()?;
    (text.len() <= 16384).then_some(text)
}

fn expected_zip(dir: &Path, b: &DevBuild) -> PathBuf {
    dir.join(format!("WinRust-{}-{}-run{}.zip", b.arch.label(), b.short_sha().to_ascii_lowercase(), b.run_number))
}

fn checked_zip(dir: &Path, b: &DevBuild, supplied: &Path) -> Option<PathBuf> {
    let expected = expected_zip(dir, b);
    (supplied == expected && safe_dir(dir) && ordinary(&expected, false)).then_some(expected)
}

pub fn find_existing_zip(b: &DevBuild) -> Option<PathBuf> {
    let dir = desktop_dev_downloads_dir();
    as_user(|| checked_zip(&dir, b, &expected_zip(&dir, b))).flatten()
}

pub fn open_folder(b: &DevBuild, zip: &Path) {
    let dir = desktop_dev_downloads_dir();
    if as_user(|| checked_zip(&dir, b, zip)).flatten().is_some() {
        let _ = winrust_common::launch::program(&dir.to_string_lossy());
    }
}

pub fn clear_status(dir: &Path) {
    let _ = as_user(|| {
        if safe_dir(dir) {
            let path = dir.join("last-download-status.txt");
            if ordinary(&path, false) { let _ = fs::remove_file(path); }
        }
    });
}

pub fn read_helper_status(dir: &Path, build: &DevBuild) -> Option<(bool, Option<PathBuf>, Option<String>)> {
    as_user(|| read_status(dir, build)).flatten()
}

fn read_status(dir: &Path, build: &DevBuild) -> Option<(bool, Option<PathBuf>, Option<String>)> {
    let raw = marker(dir, "last-download-status.txt")?;
    let (mut done, mut ok, mut rid, mut aid, mut zip, mut err) = (false, false, 0u64, 0u64, String::new(), String::new());
    for l in raw.lines() {
        if let Some(v) = l.strip_prefix("done=") { done = v.trim() == "1"; }
        else if let Some(v) = l.strip_prefix("ok=") { ok = v.trim() == "1"; }
        else if let Some(v) = l.strip_prefix("run_id=") { rid = v.trim().parse().unwrap_or(0); }
        else if let Some(v) = l.strip_prefix("artifact_id=") { aid = v.trim().parse().unwrap_or(0); }
        else if let Some(v) = l.strip_prefix("zip=") { zip = v.trim().to_string(); }
        else if let Some(v) = l.strip_prefix("error=") { err = v.trim().to_string(); }
    }
    if !done || rid != build.run_id || aid != build.artifact_id { return None; }
    let p = checked_zip(dir, build, Path::new(&zip));
    let e = (!err.is_empty()).then_some(err);
    Some((ok && p.is_some(), p, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::dev_updates::Arch;

    #[test]
    fn status_only_accepts_the_expected_build_in_its_own_directory() {
        let dir = std::env::temp_dir().join(format!("winrust-marker-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let b = DevBuild {
            run_id: 22, run_number: 11, commit_sha: "a".repeat(40), arch: Arch::X64,
            artifact_id: 34, artifact_name: String::new(), size_bytes: 1, sha256: String::new(),
            download_url: String::new(), expires_at: None,
        };
        let good = expected_zip(&dir, &b);
        fs::write(&good, b"test").unwrap();
        let marker = dir.join("last-download-status.txt");
        let check = |p: &Path, id| {
            fs::write(&marker, format!("done=1\nok=1\nrun_id=22\nartifact_id={id}\nzip={}\n", p.display())).unwrap();
            read_status(&dir, &b).is_some_and(|(ok, zip, _)| ok && zip == Some(good.clone()))
        };
        assert!(check(&good, 34));
        assert!(!check(&good, 35));
        assert!(!check(&marker, 34));
        assert!(!check(&std::env::current_exe().unwrap(), 34));
        fs::remove_file(&good).unwrap();
        assert!(!check(&good, 34));
        fs::remove_file(marker).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
