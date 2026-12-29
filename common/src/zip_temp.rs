//! Cleanup shared by Explorer's ZIP cache and the installer's final sweep.
use std::{fs, io, os::windows::fs::MetadataExt, path::{Path, PathBuf}, time::SystemTime};

fn reparse(m: &fs::Metadata) -> bool {
    m.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
}

// rust-explorer/actions/from_zip.rs writes an empty <pid>-<counter>.done after extraction.
pub fn zip_marker(name: &str) -> bool {
    let Some((pid, counter)) = name.strip_suffix(".done").and_then(|s| s.split_once('-')) else { return false };
    pid.parse::<u32>().is_ok_and(|n| n != 0 && n.to_string() == pid)
        && counter.parse::<usize>().is_ok_and(|n| n.to_string() == counter)
}

// Edits to files opened from a ZIP may exist only here. Keep the whole extraction on any
// uncertainty. Collect entries before deleting so newly added files aren't swept up recursively.
fn unchanged(dir: &Path, since: SystemTime, entries: &mut Vec<(PathBuf, bool)>) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let m = entry.metadata()?;
        if reparse(&m) || m.modified()? > since { return Ok(false); }
        if m.is_dir() && !unchanged(&entry.path(), since, entries)? { return Ok(false); }
        entries.push((entry.path(), m.is_dir()));
    }
    Ok(true)
}

/// Delete only completed, unchanged extractions. Explorer supplies an age cutoff, uninstall visits all.
pub fn remove_extraction(marker: &Path, before: Option<SystemTime>) -> io::Result<()> {
    if !marker.file_name().and_then(|n| n.to_str()).is_some_and(|n| zip_marker(&n.to_ascii_lowercase())) { return Ok(()); }
    let m = fs::symlink_metadata(marker)?;
    if !m.is_file() || reparse(&m) || m.len() != 0 { return Ok(()); }
    let since = m.modified()?;
    if before.is_some_and(|cutoff| since >= cutoff) { return Ok(()); }
    let dir = marker.with_extension("");
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() && !reparse(&meta) => {
            let mut entries = Vec::new();
            if meta.modified()? > since || !unchanged(&dir, since, &mut entries)? { return Ok(()); }
            for (path, folder) in entries {
                if folder {
                    fs::remove_dir(path)?;
                } else {
                    // An editor may have saved while we scanned the other entries.
                    let current = fs::symlink_metadata(&path)?;
                    if reparse(&current) || current.modified()? > since { return Ok(()); }
                    fs::remove_file(path)?;
                }
            }
            fs::remove_dir(dir)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        _ => return Ok(()),
    }
    fs::remove_file(marker)
}
