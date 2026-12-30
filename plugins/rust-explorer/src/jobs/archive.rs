use super::*;
use super::volume::{seek_penalty};
use super::walk::{Entry, JobError, JobProduct, free_name, spawn, walk};
use crate::exact as fs;
use crate::undo::UndoAction;
use std::{path::{Path, PathBuf}, sync::{atomic::{AtomicU64, Ordering::Relaxed}}};
use winrust_common::{t, tf};

// ---------- ZIP / 7z / TAR / RAR ----------

/// Files at most this big are compressed in memory. At most eight workers and eight queued
/// results keep up to 64 MiB of input each, plus the writer's entry and compression workspace.
const PAR_MAX: u64 = 8 << 20;
const MAX_WORKERS: usize = 8;

/// A file can grow after the walk. Read at most one byte past the limit so the writer
/// can stream it from the start instead of packing a truncated entry.
fn prepare_bounded(name: String, path: &Path) -> std::io::Result<Option<crate::zipx::Prepared>> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    if size > PAR_MAX { return Ok(None); }
    let mut raw = Vec::with_capacity(size as usize + 1);
    file.take(PAR_MAX + 1).read_to_end(&mut raw)?;
    Ok((raw.len() as u64 <= PAR_MAX).then(|| crate::zipx::prepare_bytes(name, path, raw)))
}

pub fn zip(h: isize, from: Vec<PathBuf>, dest: PathBuf) -> bool {
    let what = tf!("Упаковка {}", "Packing {}", ar: "جارٍ حزم {}", ja: "{} を圧縮中", pt: "Compactando {}", zh: "正在压缩 {}", es: "Comprimiendo {}", de: "{} wird gepackt", fr: "Création de l’archive {}", tr: "{} paketleniyor", tw: "正在壓縮 {}", uk: "Пакування {}", pl: "Pakowanie {}", dest.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, what, move |p| zip_job(&from, &dest, p))
}

fn zip_job(from: &[PathBuf], dest: &Path, p: &Progress) -> Result<JobProduct, JobError> {
    match zip_now(from, dest, p) {
        Ok(()) => Ok(JobProduct::Undo(UndoAction::Packed(crate::undo::copies::made(dest)))),
        Err(_) if p.cancelled() => Ok(JobProduct::None),
        Err(e) => Err(e.into()),
    }
}

/// Archive name of an entry: forward slashes, as ZIP wants.
pub(super) fn zip_name(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

pub(super) fn zip_now(from: &[PathBuf], dest: &Path, p: &Progress) -> Result<(), String> {
    let mut entries = vec![];
    let mut taken = std::collections::HashSet::new(); // lowercased: Windows unpacks names that differ in case onto one file
    for src in from {
        let name = src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?.to_string_lossy();
        // search results and the desktop can hold same-named items from different folders: "x.txt", "x (2).txt"...
        let is_dir = fs::is_dir(src);
        let name = (1..).map(|n| crate::new_entry_name(&name, is_dir, n)).find(|n| taken.insert(n.to_lowercase())).unwrap();
        walk(src, PathBuf::from(name), &mut entries).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    entries.retain(|e| e.0 != dest); // packing the folder the archive is written into
    p.total_files.store(entries.iter().filter(|e| e.2.is_some()).count() as u64, Relaxed);
    p.total_bytes.store(entries.iter().filter_map(|e| e.2).sum(), Relaxed);
    // only a file this job made is written and, on failure, removed: the name may have been taken since it was chosen (#2594)
    let file = fs::File::create_new(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    write_zip(file, from, dest, &entries, p).inspect_err(|_| _ = fs::remove_file(dest))
}

fn write_zip(file: std::fs::File, from: &[PathBuf], dest: &Path, entries: &[Entry], p: &Progress) -> Result<(), String> {
    use crate::zipx::{self, Writer};
    let cancelled = || t!("Отменено", "Cancelled", ar: "أُلغي", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消", uk: "Скасовано", pl: "Anulowano").to_string();
    let mut w = Writer::new(std::io::BufWriter::with_capacity(1 << 20, file));
    let err = |e: &dyn std::fmt::Display, path: &Path| format!("{}: {e}", path.display());
    for (src, rel, size) in entries {
        if size.is_none() {
            w.add_dir(&zip_name(rel), zipx::dos_time(src)).map_err(|e| err(&e, src))?;
        }
    }
    let small: Vec<&Entry> = entries.iter().filter(|e| e.2.is_some_and(|s| s <= PAR_MAX)).collect();
    let mut grew = Vec::new();
    let hdd = from.iter().any(|p| seek_penalty(p)) || seek_penalty(dest);
    let available = if hdd { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()) };
    let threads = available.min(MAX_WORKERS).min(small.len());
    let next = AtomicU64::new(0);
    let (tx, rx) = std::sync::mpsc::sync_channel(threads);
    let written: Result<(), String> = std::thread::scope(|s| {
        for _ in 0..threads {
            let tx = tx.clone();
            let (small, next) = (&small, &next);
            s.spawn(move || {
                while let Some(e) = small.get(next.fetch_add(1, Relaxed) as usize) {
                    if !p.wait() { break; }
                    let r = prepare_bounded(zip_name(&e.1), &e.0).map_err(|x| format!("{}: {x}", e.0.display()));
                    if tx.send((*e, r)).is_err() {
                        break; // the writer gave up
                    }
                }
            });
        }
        drop(tx);
        for (entry, r) in rx {
            if !p.wait() { return Err(cancelled()); }
            let Some(f) = r? else { grew.push(entry); continue };
            let n = f.uncompressed_size();
            w.add_prepared(f).map_err(|e| e.to_string())?;
            p.bytes.fetch_add(n, Relaxed);
            p.files.fetch_add(1, Relaxed);
        }
        Ok(())
    });
    written?;
    for (src, rel, _) in entries.iter().filter(|e| e.2.is_some_and(|s| s > PAR_MAX)).chain(grew) {
        if !p.wait() { return Err(cancelled()); }
        p.set_current(rel);
        w.add_stream(zip_name(rel), src, |n| { p.bytes.fetch_add(n, Relaxed); p.wait() }).map_err(|e| err(&e, src))?;
        p.files.fetch_add(1, Relaxed);
    }
    if !p.wait() { return Err(cancelled()); } // the workers only stop: without this an empty archive would stay
    w.finish().map_err(|e| err(&e, dest))?;
    Ok(())
}

pub fn is_archive(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("7z")) || tar_rar::stem(p).is_some()
}

/// Unpacks each archive into a new folder named after it, in the folder given with it.
pub fn extract(h: isize, archives: Vec<(PathBuf, PathBuf)>) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", ar: "جارٍ استخراج {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", es: "Extrayendo {}", de: "{} wird entpackt", fr: "Extraction de {}", tr: "{} çıkarılıyor", tw: "正在解壓縮 {}", uk: "Розпакування {}", pl: "Wyodrębnianie {}", archives.iter().map(|(a, _)| a.file_name().unwrap_or_default().to_string_lossy()).collect::<Vec<_>>().join(", "));
    spawn(h, what, move |p| {
        p.total_files.store(archives.len() as u64, Relaxed);
        let mut failed = Vec::new(); // one bad archive does not keep the others packed
        for (a, dir) in &archives {
            if !p.wait() { return Ok(JobProduct::None); }
            p.set_current(a);
            let stem = tar_rar::stem(a).unwrap_or_else(|| a.file_stem().unwrap_or_default().to_string_lossy().into_owned());
            let out = free_name(dir, &stem, true);
            let r = extract_with(a, &out, p);
            if r.is_err() && p.cancelled() {
                return Ok(JobProduct::None);
            }
            if let Err(e) = r { failed.push(format!("{}: {e}", a.display())); }
            p.files.fetch_add(1, Relaxed);
        }
        if failed.is_empty() { return Ok(JobProduct::Invalidate); }
        Err(JobError { message: failed.join("\n"), invalidate_undo: failed.len() < archives.len() })
    })
}

/// Takes the chosen things of a browsed archive out into `out`, a folder that does not exist yet.
pub fn extract_names(h: isize, archive: PathBuf, names: Vec<String>, out: PathBuf) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", ar: "جارٍ استخراج {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", es: "Extrayendo {}", de: "{} wird entpackt", fr: "Extraction de {}", tr: "{} çıkarılıyor", tw: "正在解壓縮 {}", uk: "Розпакування {}", pl: "Wyodrębnianie {}", archive.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, what, move |p| {
        p.set_current(&archive);
        let r = crate::zipx::extract_some_with(&archive, &names, &out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); p.wait() });
        if r.is_err() && p.cancelled() { return Ok(JobProduct::None); }
        r.map_err(|e| format!("{}: {e}", archive.display()))?;
        Ok(JobProduct::Invalidate)
    })
}

/// Takes `names` out of a .zip into the new temp folder `out`, to open the file or for the clipboard.
pub fn take_out(h: isize, archive: PathBuf, names: Vec<String>, out: PathBuf, open: bool) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", ar: "جارٍ استخراج {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", es: "Extrayendo {}", de: "{} wird entpackt", fr: "Extraction de {}", tr: "{} çıkarılıyor", tw: "正在解壓縮 {}", uk: "Розпакування {}", pl: "Wyodrębnianie {}", archive.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, what, move |p| {
        p.set_current(&archive);
        let r = crate::zipx::extract_some_with(&archive, &names, &out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); p.wait() });
        if r.is_err() { let _ = fs::remove_dir_all(&out); } // made just now, for this
        if p.cancelled() { return Ok(JobProduct::None); }
        r.map_err(|e| format!("{}: {e}", archive.display()))?;
        Ok(JobProduct::Taken(crate::taken_out(&out, &names), open))
    })
}

/// A 7z entry's data that stops when the job is cancelled (and waits while it is paused).
struct Stoppable<'a>(&'a mut dyn std::io::Read, &'a Progress);

impl std::io::Read for Stoppable<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // not `Interrupted`: io::copy would just try again
        if !self.1.wait() { return Err(std::io::Error::other("cancelled")); }
        self.0.read(buf)
    }
}

/// Entry names that would land outside `out` are refused (zip-slip).
#[cfg(test)]
pub(super) fn extract_one(archive: &Path, out: &Path) -> Result<(), String> {
    extract_with(archive, out, &Progress::new(String::new()))
}

fn extract_with(archive: &Path, out: &Path, p: &Progress) -> Result<(), String> {
    if !p.wait() { return Err(t!("Отменено", "Cancelled", ar: "أُلغي", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消", uk: "Скасовано", pl: "Anulowano").to_string()); }
    if tar_rar::stem(archive).is_some() { return tar_rar::extract(archive, out, p); }
    let is7z = archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("7z"));
    if is7z {
        // the library's own path lets a drive letter inside a name ("a/D:/x") leave the folder: take ours, as for ZIP
        let mut made = crate::zipx::Made::default();
        made.add(out);
        let zone = crate::zipx::mark::of(archive);
        let r = sevenz_rust2::decompress_file_with_extract_fn(archive, out, |entry, data, _| {
            if !p.wait() { return Ok(false); }
            let Some(path) = crate::zipx::safe_path(out, entry.name()).map_err(|e| sevenz_rust2::Error::Other(e.into()))? else { return Ok(true) };
            let path = if entry.is_directory() { path } else { crate::zipx::unused(path) };
            made.add(&path);
            let r = sevenz_rust2::default_entry_extract_fn(entry, &mut Stoppable(data, p), &path);
            // after an error too: what was written stays. Marking changes the time, so it is put back.
            if let (Some(m), false) = (&zone, entry.is_directory()) && let Ok(time) = fs::metadata(&path).and_then(|f| f.modified()) {
                crate::zipx::mark::put(&path, m);
                crate::zipx::set_mtime(&path, time);
            }
            r
        });
        if p.cancelled() { made.remove(); return Err("cancelled".into()); }
        return r.map_err(|e| e.to_string());
    }
    crate::zipx::extract(archive, out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); p.wait() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::walk::job_done;

    #[test]
    fn packing_streams_large_and_outgrown_entries_without_truncation() {
        use std::io::Read;
        let d = std::env::temp_dir().join(format!("rx-pack-stream-{}", std::process::id()));
        fs::create_dir(&d).unwrap();
        let (src, dest) = (d.join("source"), d.join("packed.zip"));
        let mut bytes = vec![42; (8 << 20) + 1];
        *bytes.last_mut().unwrap() = 17;
        std::fs::write(&src, &bytes).unwrap();
        assert!(prepare_bounded("large".into(), &src).unwrap().is_none());
        let entries = [
            (src.clone(), "large".into(), Some(bytes.len() as u64)),
            (src.clone(), "grew".into(), Some(1)), // the walk saw just one byte
        ];
        let p = Progress::new(String::new());
        write_zip(fs::File::create_new(&dest).unwrap(), &[src], &dest, &entries, &p).unwrap();
        assert_eq!(p.files.load(Relaxed), 2);
        assert_eq!(p.bytes.load(Relaxed), 2 * bytes.len() as u64);
        let mut archive = zip::ZipArchive::new(fs::File::open(&dest).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        for name in ["large", "grew"] {
            let mut actual = Vec::new();
            archive.by_name(name).unwrap().read_to_end(&mut actual).unwrap();
            assert!(actual == bytes, "{name} lost data");
        }
        drop(archive);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn files_from_a_downloaded_7z_are_marked_and_keep_their_time() {
        let d = std::env::temp_dir().join(format!("rx-7z-mark-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/setup.exe"), "data").unwrap();
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        crate::zipx::set_mtime(&d.join("src/setup.exe"), time);
        let a = d.join("a.7z");
        sevenz_rust2::compress_to_path(d.join("src"), &a).unwrap();
        extract_one(&a, &d.join("local")).unwrap();
        assert!(std::fs::read_to_string(d.join("local/setup.exe:Zone.Identifier")).is_err());
        std::fs::write(d.join("a.7z:Zone.Identifier"), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        extract_one(&a, &d.join("web")).unwrap();
        let file = d.join("web/setup.exe");
        assert!(std::fs::read_to_string(d.join("web/setup.exe:Zone.Identifier")).unwrap().contains("ZoneId=3"));
        assert_eq!((std::fs::read_to_string(&file).unwrap(), fs::metadata(&file).unwrap().modified().unwrap()), ("data".into(), time));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn packing_can_be_undone_while_the_archive_is_untouched() {
        let d = std::env::temp_dir().join(format!("rx-pack-undo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let (src, zip) = (d.join("notes.txt"), d.join("notes.zip"));
        std::fs::write(&src, "text").unwrap();
        let from = std::slice::from_ref(&src);

        let done = job_done(zip_job(from, &zip, &Progress::new(String::new())));
        assert!(done.err.is_none() && !done.invalidate_undo, "older steps can still be undone");
        let Some(UndoAction::Packed(archive)) = done.undo else { panic!("no undo record") };
        assert!(archive.dst == zip && archive.unchanged(|| true));
        std::fs::remove_file(&src).unwrap();
        assert!(archive.unchanged(|| true), "only the archive counts");
        let packed = std::fs::read(&zip).unwrap();
        std::fs::remove_file(&zip).unwrap();
        std::fs::write(&zip, &packed).unwrap();
        assert!(!archive.unchanged(|| true), "another file of this name is not ours");

        // nothing made: nothing to undo, and nothing older is lost
        std::fs::write(&src, "text").unwrap();
        let failed = job_done(zip_job(from, &zip, &Progress::new(String::new())));
        assert!(failed.err.is_some() && failed.undo.is_none() && !failed.invalidate_undo);
        assert_eq!(std::fs::read(&zip).unwrap(), packed);
        let p = Progress::new(String::new());
        p.cancel.store(true, Relaxed);
        let stopped = job_done(zip_job(from, &d.join("other.zip"), &p));
        assert!(stopped.err.is_none() && stopped.undo.is_none() && !stopped.invalidate_undo && !d.join("other.zip").exists());
        fs::remove_dir_all(&d).unwrap();
    }
}
