//! Copy history belongs to the files that arrived. A path can refer to entirely different work by Ctrl+Z.
use super::{UndoAction, run::UndoOutcome};
use crate::{desk, exact as fs, jobs, sh, HWND};
use std::{hash::{DefaultHasher, Hash, Hasher}, os::windows::io::AsRawHandle, path::{Path, PathBuf}};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandleEx};

#[derive(Clone, Debug)]
pub(crate) struct CopyRecord {
    pub(super) src: PathBuf,
    pub(crate) dst: PathBuf,
    stamp: Option<Stamp>,
}

/// The copy workers finish in arbitrary order. Count entries and combine their path-specific
/// fingerprints independently of enumeration order, keeping only one stamp per top-level item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stamp { count: u64, sum: u64 }

impl Stamp {
    fn add(mut self, entry: u64) -> Self {
        self.count += 1;
        self.sum = self.sum.wrapping_add(entry);
        self
    }
}

/// Keep the volume and file IDs as well as the name. NTFS change time catches same-size edits
/// even if an editor restores the write time. For folders, compare children instead of timestamps.
fn entry(path: &Path, rel: &Path) -> Option<(u64, bool, i64)> {
    if fs::beyond_shell(path) { return None; }
    let (file, id) = desk::rename_entry(path)?;
    let mut info = FILE_BASIC_INFO::default();
    if unsafe { GetFileInformationByHandleEx(file.as_raw_handle() as _, FileBasicInfo,
        (&raw mut info).cast(), size_of::<FILE_BASIC_INFO>() as u32) } == 0
        || info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 { return None; }
    let md = file.metadata().ok()?;
    let mut hash = DefaultHasher::new();
    rel.hash(&mut hash); // not the whole path: the shell may spell a short (8.3) folder in full
    id.hash(&mut hash);
    md.is_dir().hash(&mut hash);
    if !md.is_dir() {
        if !md.is_file() { return None; }
        (md.len(), info.LastWriteTime, info.ChangeTime).hash(&mut hash);
    }
    Some((hash.finish(), md.is_dir(), info.ChangeTime))
}

fn snapshot(root: &Path, running: &impl Fn() -> bool) -> Option<Stamp> {
    let mut stamp = Stamp::default();
    let mut pending = vec![root.to_owned()];
    let mut folders = Vec::new();
    while let Some(path) = pending.pop() {
        if !running() { return None; }
        let rel = path.strip_prefix(root.parent()?).ok()?;
        let (hash, dir, changed) = entry(&path, rel)?;
        stamp = stamp.add(hash);
        if dir {
            for child in fs::read_dir(&path).ok()? {
                if !running() { return None; }
                pending.push(path.join(child.ok()?.file_name()));
            }
            folders.push((rel.to_owned(), path, hash, changed));
        }
    }
    // A file may have arrived in an already enumerated folder while checking its descendants.
    for (rel, path, hash, changed) in folders.into_iter().rev() {
        if !running() || entry(&path, &rel)? != (hash, true, changed) { return None; }
    }
    Some(stamp)
}

/// The built-in copier knows exactly which entries it created. A new file arriving during
/// the job must not silently become part of the undo record.
type Stamps = std::collections::HashMap<std::ffi::OsString, Option<Stamp>>;
#[derive(Default, Clone)]
pub(crate) struct Tracker(std::sync::Arc<std::sync::Mutex<Stamps>>);

impl Tracker {
    pub(crate) fn copied(&self, relative: &Path, dst: &Path) {
        let Some(top) = relative.iter().next() else { return };
        let hash = entry(dst, relative);
        let mut stamps = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let stamp = stamps.entry(top.to_owned()).or_insert(Some(Stamp::default()));
        *stamp = stamp.zip(hash).map(|(s, (hash, _, _))| s.add(hash));
    }

    pub(crate) fn finish(&self, pairs: Vec<(PathBuf, PathBuf)>) -> Vec<CopyRecord> {
        let mut stamps = self.0.lock().unwrap_or_else(|e| e.into_inner());
        pairs.into_iter().map(|(src, dst)| {
            let stamp = dst.file_name().and_then(|n| stamps.remove(n)).flatten();
            CopyRecord { src, dst, stamp }
        }).collect()
    }
}

#[cfg(test)]
pub(crate) fn capture(pairs: Vec<(PathBuf, PathBuf)>, running: impl Fn() -> bool) -> Vec<CopyRecord> {
    pairs.into_iter().map(|(src, dst)| {
        let stamp = snapshot(&dst, &running);
        CopyRecord { src, dst, stamp }
    }).collect()
}

impl CopyRecord {
    pub(crate) fn unchanged(&self, running: impl Fn() -> bool) -> bool {
        self.stamp.is_some() && self.stamp == snapshot(&self.dst, &running)
    }
}

/// The record of a new file at `path` that is written and closed.
pub(crate) fn made(path: &Path) -> CopyRecord {
    let stamp = path.file_name().and_then(|n| entry(path, Path::new(n))).map(|(hash, _, _)| Stamp::default().add(hash));
    CopyRecord { src: PathBuf::new(), dst: path.to_owned(), stamp }
}

/// The archive goes to the bin, not away: what was packed may be gone by now. Redo would pack what the files hold today.
pub(super) fn undo_packed(h: HWND, archive: &CopyRecord) -> UndoOutcome {
    let out = undo(h, std::slice::from_ref(archive));
    UndoOutcome { remaining: out.remaining.map(|_| UndoAction::Packed(archive.clone())), completed: None, error: out.error }
}

pub(super) fn undo(h: HWND, items: &[CopyRecord]) -> UndoOutcome {
    let (result, skipped) = jobs::undo_copies(h as isize, items);
    let deleted: std::collections::HashSet<_> = result.deleted.into_iter().collect();
    let mut remaining = Vec::new();
    let mut completed = Vec::new();
    for item in items {
        if deleted.contains(&item.dst) {
            completed.push(item.clone());
        } else if !skipped.contains(&item.dst) {
            remaining.push(item.clone());
        }
    }
    UndoOutcome {
        remaining: (!remaining.is_empty()).then_some(UndoAction::Copy(remaining)),
        completed: (!completed.is_empty()).then_some(UndoAction::Copy(completed)),
        error: match result.outcome { sh::Outcome::Failed(e) => Some(e), _ => None },
    }
}
