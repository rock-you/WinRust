//! Both rs --uninstall and the launcher's rollback can reach pre-existing directories.
use std::{fs, path::{Path, PathBuf}};
use winrust_common::install::owned;

const PROGRAMS: [&str; 2] = ["rs-launcher.exe", "rs.exe"];

// Match update/swap.rs exactly: .new, .old or .old followed by a positive, unpadded u64.
fn swap_file(name: &str) -> bool {
    PROGRAMS.iter().any(|exe| {
        let Some(ext) = name.strip_prefix(exe) else { return false };
        if matches!(ext, ".new" | ".old") { return true; }
        ext.strip_prefix(".old").is_some_and(|n| {
            !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u64>().is_ok()
        })
    })
}

// ntfs::index_path and io_prio::write_snapshot_atomic write index-C.bin and index-C.bin.tmp.
fn snapshot(name: &str) -> bool {
    let name = name.strip_suffix(".tmp").unwrap_or(name);
    name.strip_prefix("index-").and_then(|s| s.strip_suffix(".bin"))
        .is_some_and(|drive| drive.len() == 1 && drive.as_bytes()[0].is_ascii_lowercase())
}

fn files(dir: &Path, matches: impl Fn(&str) -> bool) -> Result<Vec<PathBuf>, String> {
    if !owned::plain_dir(dir)? { return Ok(vec![]); }
    let fail = |e| format!("{}: {e}", dir.display());
    let mut paths = vec![];
    for entry in fs::read_dir(dir).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        if entry.file_name().to_str().is_some_and(|s| matches(&s.to_ascii_lowercase()))
            && entry.file_type().map_err(fail)?.is_file() {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

pub(super) fn uninstall_files(programs: &Path, cache: &Path) -> Result<(), String> {
    // Remove backups first: the next updater sweep could otherwise restore an uninstalled exe.
    let mut paths = files(programs, swap_file)?;
    paths.extend(files(programs, |name| PROGRAMS.contains(&name))?);
    owned::remove(programs, &paths)?;
    owned::remove(cache, &files(cache, snapshot)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_search_programs_swap_files_and_drive_snapshots() {
        let root = std::env::temp_dir().join(format!("rs-uninstall-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let (bin, cache) = (root.join("programs"), root.join("cache"));
        for dir in [&bin, &cache] {
            fs::create_dir(dir).unwrap();
            fs::create_dir(dir.join("documents")).unwrap();
            fs::write(dir.join("documents/keep.txt"), b"personal").unwrap();
        }
        let remove = ["rs.exe", "rs-launcher.exe", "rs.exe.old", "RS.EXE.OLD42", "rs-launcher.exe.new"];
        let keep = ["other.exe", "rs.exe.old01", "rs.exe.old+2", "rs.exe.old.notes", "index-C.bin"];
        for file in remove.into_iter().chain(keep) { fs::write(bin.join(file), b"test").unwrap(); }
        let indexes = ["index-C.bin", "index-z.bin.tmp"];
        let other = ["rs.exe", "index-AB.bin", "index-1.bin", "index-C.bin.bak", "index-C.bin.tmp.tmp"];
        for file in indexes.into_iter().chain(other) { fs::write(cache.join(file), b"test").unwrap(); }
        fs::create_dir(cache.join("index-D.bin")).unwrap();
        uninstall_files(&bin, &cache).unwrap();
        uninstall_files(&bin, &cache).unwrap();
        for file in remove { assert!(!bin.join(file).exists(), "{file}"); }
        for file in indexes { assert!(!cache.join(file).exists(), "{file}"); }
        for file in keep { assert!(bin.join(file).exists(), "{file}"); }
        for file in other { assert!(cache.join(file).exists(), "{file}"); }
        assert!(cache.join("index-D.bin").is_dir());
        for dir in [&bin, &cache] { assert_eq!(fs::read(dir.join("documents/keep.txt")).unwrap(), b"personal"); }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prunes_only_empty_owned_directories() {
        let root = std::env::temp_dir().join(format!("rs-prune-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let (bin, cache) = (root.join("programs"), root.join("cache"));
        fs::create_dir(&bin).unwrap();
        fs::create_dir(&cache).unwrap();
        uninstall_files(&bin, &cache).unwrap();
        assert!(bin.exists() && cache.exists());
        fs::write(bin.join("rs.exe"), b"dummy").unwrap();
        fs::write(cache.join("index-E.bin"), b"dummy").unwrap();
        uninstall_files(&bin, &cache).unwrap();
        assert!(!bin.exists() && !cache.exists());
        fs::remove_dir(root).unwrap();
    }
}
