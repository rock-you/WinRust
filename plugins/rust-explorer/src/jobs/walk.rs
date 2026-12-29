use super::*;
use crate::exact as fs;
use std::{path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}};
use winrust_common::{t};
use crate::undo::UndoAction;

/// What a job posts back to the window as WM_JOB: the error (if any), an undo record for a finished file
/// operation, and whether a failed job already changed the disk (so older undo entries must be blocked).
/// `cut`: a cut that fully arrived, with its clipboard sequence number (the clipboard may be emptied now).
/// `taken`: files taken out of an archive, to open (true) or for the clipboard.
pub(crate) struct JobDone { pub err: Option<String>, pub undo: Option<UndoAction>, pub invalidate_undo: bool, pub cut: Option<u32>, pub taken: Option<(Vec<PathBuf>, bool)> }

pub(crate) enum JobProduct { Undo(UndoAction), Moved(UndoAction, u32), Partial(UndoAction, String, bool), Taken(Vec<PathBuf>, bool), Invalidate, None }

pub(super) struct JobError { pub(super) message: String, pub(super) invalidate_undo: bool }

impl From<String> for JobError {
    fn from(message: String) -> Self { Self { message, invalidate_undo: false } }
}

pub(super) fn begin(h: isize, what: String) -> Option<Arc<Progress>> {
    if RUNNING.swap(true, Relaxed) {
        // one job at a time; a confirmed delete or pack must not just vanish
        crate::warn(h as _, t!("Дождитесь окончания текущей операции и повторите.", "Wait for the running operation to finish, then try again.", ar: "انتظر انتهاء العملية الجارية، ثم حاول مرة أخرى.", ja: "実行中の操作が終わってから、もう一度お試しください。", pt: "Aguarde o término da operação atual e tente novamente.", zh: "请等待当前操作完成后重试。", es: "Espera a que termine la operación en curso y vuelve a intentarlo.", de: "Warten Sie, bis der laufende Vorgang beendet ist, und versuchen Sie es erneut.", fr: "Attendez la fin de l’opération en cours, puis réessayez.", tr: "Süren işlemin bitmesini bekleyip tekrar deneyin.", tw: "請等目前的作業完成後再試一次。", uk: "Дочекайтеся завершення поточної операції та повторіть спробу.", pl: "Poczekaj na zakończenie trwającej operacji i spróbuj ponownie."));
        return None;
    }
    let p = Progress::new(what);
    LAST_CANCELLED.store(false, Relaxed);
    LAST_FAILED.store(false, Relaxed);
    *FINISHED.lock().unwrap_or_else(|e| e.into_inner()) = None; // a new job: the previous final snapshot is no longer relevant
    *JOB.lock().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
    if !unsafe { crate::progress::show(&p.what) } {
        *JOB.lock().unwrap_or_else(|e| e.into_inner()) = None;
        RUNNING.store(false, Relaxed);
        return None; // never start a job that could wait for a missing dialog
    }
    Some(p)
}

pub(super) fn complete(p: &Progress, failed: bool) {
    LAST_CANCELLED.store(p.cancelled(), Relaxed);
    LAST_FAILED.store(failed, Relaxed);
    *FINISHED.lock().unwrap_or_else(|e| e.into_inner()) = Some(snapshot_of(p, false));
    *JOB.lock().unwrap_or_else(|e| e.into_inner()) = None;
    RUNNING.store(false, Relaxed);
    unsafe { crate::progress::job_ended(); }
}

pub(super) fn job_done(r: Result<JobProduct, JobError>) -> JobDone {
    let (mut cut, mut taken) = (None, None);
    let (err, undo, invalidate_undo) = match r {
        Ok(JobProduct::Undo(undo)) => (None, Some(undo), false),
        Ok(JobProduct::Moved(undo, seq)) => { cut = Some(seq); (None, Some(undo), false) }
        Ok(JobProduct::Partial(undo, err, invalidate_undo)) => (Some(err), Some(undo), invalidate_undo),
        Ok(JobProduct::Taken(files, open)) => { taken = Some((files, open)); (None, None, false) }
        Ok(JobProduct::Invalidate) => (None, None, true),
        Ok(JobProduct::None) => (None, None, false),
        Err(e) => (Some(e.message), None, e.invalidate_undo),
    };
    JobDone { err, undo, invalidate_undo, cut, taken }
}

/// Runs a worker and posts its error and undo record back as WM_JOB.
pub(super) fn spawn(h: isize, what: String, f: impl FnOnce(&Arc<Progress>) -> Result<JobProduct, JobError> + Send + 'static) -> bool {
    let Some(p) = begin(h, what) else { return false };
    let ticker = std::thread::spawn({
        let p = p.clone();
        move || {
            // repaint the status line a few times a second while the job runs
            while RUNNING.load(Relaxed) {
                unsafe { crate::ui::status_dirty(h as _) };
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            drop(p);
        }
    });
    std::thread::spawn(move || {
        background_io(); // the whole job (walking, copying, deleting) stays friendly to the UI and other apps
        let r = f(&p);
        complete(&p, matches!(r, Err(_) | Ok(JobProduct::Partial(..))));
        let _ = ticker.join();
        let _ = crate::wm::JOB.post(h, job_done(r));
    });
    true
}

// ---------- walking ----------

/// A file or folder to create: (source, path relative to the destination, size; None = folder).
pub(super) type Entry = (PathBuf, PathBuf, Option<u64>);

pub fn is_folder_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| std::os::windows::fs::FileTypeExt::is_symlink_dir(&m.file_type()))
}

/// Everything under `src`, folders before their contents. Links and junctions to folders are not followed (no loops).
/// The files are asked for their sizes: what a folder says can be old (hard links, files being written), and packing reads
/// files up to a certain size into memory.
pub(super) fn walk(src: &Path, rel: PathBuf, out: &mut Vec<Entry>) -> std::io::Result<()> {
    let first = out.len();
    walk_in(src, rel, out, None, false)?;
    for (path, _, size) in &mut out[first..] {
        if let Some(size) = size && let Ok(m) = fs::metadata(path) { *size = m.len(); }
    }
    Ok(())
}

/// Like `walk`, but stops early (returning no error) as soon as `stop` is set, so cancelling a huge tree is quick.
/// `links`: folder links are listed as folders (never entered), so a delete removes the link itself.
pub(super) fn walk_in(src: &Path, rel: PathBuf, out: &mut Vec<Entry>, stop: Option<&AtomicBool>, links: bool) -> std::io::Result<()> {
    walk_in_with(src, rel, out, stop, links, None)
}

#[cfg(test)]
thread_local! { static ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// The metadata of one path: opens it, which is slow for the thousands of files of a big folder.
fn ask(p: &Path) -> std::io::Result<std::fs::Metadata> {
    #[cfg(test)]
    ASKED.set(ASKED.get() + 1);
    fs::symlink_metadata(p)
}

/// Like `walk_in`, and records the first skipped directory link into `skipped_link` when `links` is false.
pub(super) fn walk_in_with(
    src: &Path,
    rel: PathBuf,
    out: &mut Vec<Entry>,
    stop: Option<&AtomicBool>,
    links: bool,
    skipped_link: Option<&mut Option<PathBuf>>,
) -> std::io::Result<()> {
    walk_known(src, rel, None, out, stop, links, skipped_link)
}

/// `known`: what its folder says about `src`, for a file that is no link. A folder is asked itself right before it is read: it
/// may have become a junction since it was listed.
fn walk_known(
    src: &Path,
    rel: PathBuf,
    known: Option<std::fs::Metadata>,
    out: &mut Vec<Entry>,
    stop: Option<&AtomicBool>,
    links: bool,
    mut skipped_link: Option<&mut Option<PathBuf>>,
) -> std::io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    if stop.is_some_and(|s| s.load(Relaxed)) {
        return Ok(());
    }
    let listed = known.is_some();
    let md = known.map_or_else(|| ask(src), Ok)?;
    let is_dir_link = std::os::windows::fs::FileTypeExt::is_symlink_dir(&md.file_type());
    if links && is_dir_link {
        out.push((src.to_path_buf(), rel, None));
    } else if md.is_dir() {
        out.push((src.to_path_buf(), rel.clone(), None));
        for e in fs::read_dir(src)? {
            let e = e?;
            if stop.is_some_and(|s| s.load(Relaxed)) {
                break;
            }
            let (name, known) = (e.file_name(), e.metadata().ok().filter(|m| m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0));
            walk_known(&src.join(&name), rel.join(&name), known, out, stop, links, skipped_link.as_deref_mut())?;
        }
    } else if !links && (is_dir_link || (md.file_type().is_symlink() && fs::metadata(src).is_ok_and(|m| m.is_dir()))) {
        // a directory link (including a broken or inaccessible junction): skipped on purpose
        if let Some(slot) = skipped_link {
            if slot.is_none() { *slot = Some(src.to_path_buf()); }
        }
    } else {
        // a delete removes a link itself, so count its own size (as symlink_metadata reports), not its target's
        let size = if links || listed { md.len() } else { fs::metadata(src).map_or(md.len(), |m| m.len()) };
        out.push((src.to_path_buf(), rel, Some(size)));
    }
    Ok(())
}

/// `name`, or "name (2).ext", "name (3).ext"... the first that does not exist in `dir`.
pub fn free_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    free_name_beside(dir, name, is_dir, &mut std::collections::HashSet::new())
}

/// Like `free_name`, but also skips the names already handed out to this batch (`taken`, lowercased), so pasting two
/// sources from different folders that share a name never gives both the same destination.
pub(super) fn free_name_beside(dir: &Path, name: &str, is_dir: bool, taken: &mut std::collections::HashSet<String>) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !is_dir && !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    for n in 1.. {
        let candidate = if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") };
        let key = candidate.to_lowercase();
        if !taken.contains(&key) {
            let p = dir.join(&candidate);
            if fs::symlink_metadata(&p).is_err() {
                taken.insert(key);
                return p;
            }
        }
    }
    unreachable!()
}

/// Whether `path` is `base` or lies under it, comparing components the way Windows does (case aside).
pub(super) fn path_inside(path: &Path, base: &Path) -> bool {
    let mut path = path.components();
    for b in base.components() {
        match path.next() {
            Some(p) if p.as_os_str().to_string_lossy().to_lowercase() == b.as_os_str().to_string_lossy().to_lowercase() => {}
            _ => return false,
        }
    }
    true
}

/// `paths` without those that lie inside another one of them: deleting the folder takes them along. A selection in search
/// results can hold both. The order stays; case is ignored, as in `path_inside`.
pub(super) fn outermost(paths: &[PathBuf]) -> Vec<PathBuf> {
    let key = |p: &PathBuf| PathBuf::from(p.to_string_lossy().to_lowercase());
    let all: std::collections::HashSet<PathBuf> = paths.iter().map(key).collect();
    paths.iter().filter(|p| !key(p).ancestors().skip(1).any(|a| all.contains(a))).cloned().collect()
}

/// Whether `to` is `src` or lies under it, comparing both lexical spellings and canonical targets (junctions, mapped
/// drives, UNC aliases, `\\?\` prefixes).
fn same_or_inside(to: &Path, to_c: Option<&Path>, src: &Path) -> bool {
    if path_inside(to, src) {
        return true;
    }
    to_c.zip(fs::canonicalize(src).ok())
        .is_some_and(|(to_c, src_c)| path_inside(to_c, &src_c))
}

/// Plain paths on a drive (not shell items like a phone or a library), and the destination not inside a source.
pub fn can_fast_copy(from: &[PathBuf], to: &Path) -> bool {
    if !(fs::is_dir(to) && to.has_root() && !from.is_empty()) {
        return false;
    }
    let to_c = fs::canonicalize(to).ok();
    from.iter().all(|p| {
        if !p.has_root() { return false; }
        let Ok(md) = fs::symlink_metadata(p) else { return false };
        // Plain regular files cannot contain `to`; skip canonicalize (which opens a handle per file) for them.
        if !md.is_dir() && !md.file_type().is_symlink() { return true; }
        !same_or_inside(to, to_c.as_deref(), p)
    })
}

/// `p` is the very item sitting at `dst` (same folder, maybe spelled differently: clipboard and address bar can differ).
pub(crate) fn is_itself(p: &Path, dst: &Path) -> bool {
    fs::canonicalize(p).ok().zip(fs::canonicalize(dst).ok()).is_some_and(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

/// Some source's name is already taken in `to` by another item, or two sources share a name (case aside).
/// Copying a file into the folder it sits in is no clash: our copier gives the new file " (2)" (Explorer's " - Copy"),
/// while the shell refuses with "source and destination names are the same". A file from elsewhere with a taken name,
/// or colliding names within the same batch, goes to the shell, which asks what to do (#433).
pub fn clashes(from: &[PathBuf], to: &Path) -> bool {
    let mut seen = std::collections::HashSet::with_capacity(from.len());
    from.iter().any(|p| {
        let Some(name) = p.file_name() else { return false };
        if !seen.insert(name.to_string_lossy().to_lowercase()) {
            return true;
        }
        let dst = to.join(name);
        fs::symlink_metadata(&dst).is_ok() && !is_itself(p, &dst)
    })
}

/// The destination accepts new files without elevation (otherwise the shell copy asks for it).
pub fn writable(dir: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
    let t = dir.join(format!(".winrust-{}.tmp", std::process::id()));
    fs::OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_DELETE_ON_CLOSE).open(fs::exact(&t)).is_ok()
}

/// Same volume: a move is a rename there, the shell does that instantly.
pub fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
    root(a).is_some() && root(a) == root(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::process::Command::new("cmd").creation_flags(0x0800_0000).args(["/c", "rmdir", "/s", "/q"]).arg(format!(r"\\?\{}", self.0.display())).output();
        }
    }
    fn dir(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("winrust-walk-{tag}-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn junction(at: &Path, to: &Path) {
        let ok = std::process::Command::new("cmd").creation_flags(0x0800_0000).args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success();
        assert!(ok, "mklink /J");
    }

    #[test]
    fn a_walk_takes_the_sizes_of_files_from_their_folder() {
        let d = dir("ask");
        let src = d.0.join("src");
        for sub in ["a", "a/b", "empty", "odd.", "gone"] { fs::create_dir_all(src.join(sub)).unwrap(); }
        for (i, name) in ["one.txt", "a/two.txt", "a/b/3 \u{0444}.txt", "odd./x ", "odd./x", "a/nothing"].iter().enumerate() {
            std::fs::write(fs::exact(&src.join(name)), "x".repeat(5 - i)).unwrap();
        }
        let mut perm = fs::metadata(src.join("one.txt")).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&src.join("one.txt"), perm).unwrap();
        junction(&src.join("link"), &d.0);
        junction(&src.join("broken"), &src.join("gone"));
        fs::remove_dir(src.join("gone")).unwrap();

        for links in [false, true] {
            let (mut found, mut skipped) = (vec![], None);
            ASKED.set(0);
            walk_in_with(&src, "src".into(), &mut found, None, links, Some(&mut skipped)).unwrap();
            assert_eq!(ASKED.get(), 7, "the 5 folders, link and broken, none of the 6 files; links={links}");
            for (path, rel, size) in &found {
                let md = fs::symlink_metadata(path).unwrap();
                assert_eq!(*size, md.is_file().then_some(md.len()), "{}", path.display());
                assert_eq!(*rel, Path::new("src").join(path.strip_prefix(&src).unwrap()));
            }
            assert!(found[1..].iter().all(|e| found.iter().position(|f| Some(f.0.as_path()) == e.0.parent()) < found.iter().position(|f| f.0 == e.0)), "folders come first");
            assert_eq!(found.len(), if links { 13 } else { 11 }); // src and its 4 folders, 6 files, the 2 links of a delete
            assert_eq!(skipped, (!links).then(|| src.join("broken")));
        }
    }

    #[test]
    fn a_file_grown_under_its_other_name_is_packed_with_its_real_size() {
        use std::io::Write;
        let d = dir("grown");
        let (a, b) = (d.0.join("a/file"), d.0.join("b/file"));
        fs::create_dir_all(d.0.join("a")).unwrap();
        fs::create_dir_all(d.0.join("b")).unwrap();
        std::fs::write(&a, "1").unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        std::fs::OpenOptions::new().append(true).open(&a).unwrap().write_all(&[b'2'; 999]).unwrap(); // the folder of b still says 1
        let mut found = vec![];
        walk(&d.0.join("b"), "b".into(), &mut found).unwrap();
        assert_eq!(found[1], (b, PathBuf::from("b").join("file"), Some(1000)));
    }
}
