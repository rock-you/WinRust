use super::*;
use super::copy::{remove_entry};
use super::volume::{io_threads};
use super::walk::{JobError, JobProduct, begin, complete, outermost, spawn, walk_in};
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering::Relaxed}}};
use winrust_common::{t, tf};
use crate::undo::{UndoAction, copies::CopyRecord};

fn delete_title() -> String {
    t!("Удаление", "Deleting", ar: "جارٍ الحذف", ja: "削除中", pt: "Excluindo", zh: "正在删除", es: "Eliminando", de: "Löschen", fr: "Suppression", tr: "Siliniyor", tw: "正在刪除", ko: "삭제 중", uk: "Видалення", pl: "Usuwanie").to_string()
}

/// Deletes files and folders on the background thread instead of blocking the UI on a huge tree. Files are removed
/// on several threads, then the empty folders are removed deepest-first. Folder links are removed
/// as links, never followed. Used for permanent deletes of large trees.
pub fn delete(h: isize, from: Vec<PathBuf>) -> bool {
    spawn(h, delete_title(), move |p| {
        let from = outermost(&from); // else what is inside a chosen folder is listed twice and reported as not deleted
        let mut entries = vec![];
        for src in &from {
            if !p.wait() { return Ok(JobProduct::Invalidate); }
            walk_in(src, PathBuf::new(), &mut entries, Some(&p.cancel), true).map_err(|e| JobError { message: format!("{}: {e}", src.display()), invalidate_undo: false })?;
            if p.cancelled() { return Ok(JobProduct::Invalidate); } // nothing was removed yet
        }
        let files: Vec<(PathBuf, u64)> = entries.iter().filter_map(|e| e.2.map(|size| (e.0.clone(), size))).collect();
        let folders: Vec<PathBuf> = entries.iter().filter(|e| e.2.is_none()).map(|e| e.0.clone()).collect();
        p.total_files.store(files.len() as u64, Relaxed);
        p.total_bytes.store(files.iter().map(|f| f.1).fold(0u64, u64::saturating_add), Relaxed);
        let threads = io_threads(&from, None);
        let next = AtomicU64::new(0);
        let errors: Mutex<Vec<String>> = Mutex::new(vec![]);
        let keep = Mutex::new(std::collections::HashSet::<PathBuf>::new());
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    background_io();
                    while p.wait() {
                        let Some((path, len)) = files.get(next.fetch_add(1, Relaxed) as usize) else { break; };
                        if !p.wait() { break; }
                        p.set_current(path);
                        match p.run_item(path, || remove_entry(path, false)) {
                            Ok(true) => {
                                p.bytes.fetch_add(*len, Relaxed);
                                p.files.fetch_add(1, Relaxed);
                            }
                            Ok(false) => {
                                keep.lock().unwrap_or_else(|e| e.into_inner()).extend(path.ancestors().skip(1).map(Path::to_owned));
                                p.total_bytes.fetch_sub(*len, Relaxed);
                                p.total_files.fetch_sub(1, Relaxed);
                            }
                            Err(e) => errors.lock().unwrap_or_else(|e| e.into_inner()).push(format!("{}: {e}", path.display())),
                        }
                    }
                });
            }
        });
        if p.cancelled() {
            return Ok(JobProduct::Invalidate); // stop: the list refreshes to show what is already gone
        }
        // deepest first so children are gone before their parent
        let mut folders = folders;
        let mut keep = keep.into_inner().unwrap_or_else(|e| e.into_inner());
        folders.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        for dir in &folders {
            if !p.wait() { return Ok(JobProduct::Invalidate); }
            if keep.contains(dir) { continue; }
            p.set_current(dir);
            match p.run_item(dir, || remove_entry(dir, true)) {
                Ok(false) => keep.extend(dir.ancestors().skip(1).map(Path::to_owned)),
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    errors.lock().unwrap_or_else(|e| e.into_inner()).push(format!("{}: {e}", dir.display()));
                }
                _ => {}
            }
        }
        let errors = errors.into_inner().unwrap_or_else(|e| e.into_inner());
        if !errors.is_empty() {
            return Err(JobError { message: tf!("Не удалено: {}", "Could not delete: {}", ar: "تعذر الحذف: {}", ja: "削除できませんでした: {}", pt: "Não foi possível excluir: {}", zh: "无法删除：{}", es: "No se pudo eliminar: {}", de: "Konnte nicht gelöscht werden: {}", fr: "Impossible de supprimer : {}", tr: "Silinemedi: {}", tw: "無法刪除：{}", uk: "Не видалено: {}", pl: "Nie udało się usunąć: {}", errors[..errors.len().min(5)].join("\n")), invalidate_undo: true });
        }
        Ok(JobProduct::Invalidate)
    })
}

fn recycle_title() -> String {
    t!("Удаление в корзину", "Deleting to the Recycle Bin", ar: "جارٍ الحذف إلى سلة المحذوفات", ja: "ごみ箱へ削除中", pt: "Excluindo para a Lixeira", zh: "正在删除到回收站", cs: "Přesouvání do koše", es: "Eliminando a la Papelera de reciclaje", de: "In den Papierkorb löschen", fr: "Suppression vers la Corbeille", tr: "Geri Dönüşüm Kutusuna siliniyor", tw: "正在刪除至資源回收筒", ko: "휴지통으로 이동 중", uk: "Видалення до Кошика", pl: "Przenoszenie do Kosza").to_string()
}

pub(crate) struct Recycled {
    pub outcome: crate::sh::Outcome,
    pub fresh: Vec<crate::recycle::Item>,
    pub deleted: Vec<PathBuf>,
}

impl Recycled {
    fn empty(outcome: crate::sh::Outcome) -> Self {
        Self { outcome, fresh: Vec::new(), deleted: Vec::new() }
    }
}

struct OleGuard;
impl OleGuard {
    fn init() -> Result<Self, String> {
        unsafe { windows::Win32::System::Ole::OleInitialize(None) }
            .map(|()| Self)
            .map_err(|e| crate::sh::error_text(&e))
    }
}
impl Drop for OleGuard {
    fn drop(&mut self) { unsafe { windows::Win32::System::Ole::OleUninitialize() }; }
}

// Batch items into one IFileOperation so Windows shows one combined confirmation when items cannot be recycled.
// Retry only the remaining items after a lock error; a skipped item is not a successful MOVE for an OLE drag source.
fn recycle_queue(h: isize, from: &[PathBuf], asked: bool, p: &Arc<Progress>) -> Recycled {
    let _ole = match OleGuard::init() {
        Ok(g) => g,
        Err(e) => return Recycled::empty(crate::sh::Outcome::Failed(e)),
    };
    recycle_batch_with(from, p, |batch| crate::sh::delete_recycle(h as *mut _, batch, asked, p.clone()))
}

fn same_or_inside(path: &Path, root: &Path) -> bool { path.ancestors().any(|a| crate::pins::same_path(a, root)) }

fn recycle_batch_with(from: &[PathBuf], p: &Progress, mut delete: impl FnMut(&[PathBuf]) -> crate::sh::DeleteResult) -> Recycled {
    use crate::sh::Outcome;
    let mut remaining = outermost(from);
    let total = remaining.len();
    p.total_files.store(total as u64, Relaxed);
    let (mut result, mut missing, mut skipped) = (Recycled::empty(Outcome::Done), Vec::new(), false);
    while !remaining.is_empty() && p.wait() {
        p.set_current(&remaining[0]);
        let r = delete(&remaining);
        let fresh: Vec<_> = r.new_paths.iter().filter_map(|path| crate::recycle::item_for_data(path)).collect();
        missing.extend(r.deleted.iter().filter(|d| !fresh.iter().any(|item| crate::pins::same_path(&item.orig, d.as_path()))).cloned());
        result.fresh.extend(fresh);
        if !r.deleted.is_empty() {
            remaining.retain(|src| !r.deleted.iter().any(|d| crate::pins::same_path(d, src)));
            result.deleted.extend(r.deleted);
        }
        p.files.store((total - remaining.len()) as u64, Relaxed);
        if p.cancelled() { break; }
        if let Some(path) = r.locked {
            if p.conflicts.retry(&path, &p.cancel) { continue; }
            skipped = true;
            let n = remaining.len();
            remaining.retain(|src| !same_or_inside(&path, src));
            if remaining.len() == n { break; }
            p.files.store((total - remaining.len()) as u64, Relaxed);
            continue;
        }
        match r.outcome {
            Outcome::Done => break,
            Outcome::Cancelled => { p.cancel.store(true, Relaxed); break; }
            Outcome::Failed(e) => { result.outcome = Outcome::Failed(format!("{}: {e}", remaining.first().unwrap_or(&from[0]).display())); break; }
        }
    }
    if !missing.is_empty() { result.fresh.extend(crate::recycle::list_for(&missing)); }
    if p.cancelled() || (skipped && matches!(result.outcome, Outcome::Done)) { result.outcome = Outcome::Cancelled; }
    if matches!(result.outcome, Outcome::Done) { p.files.store(total as u64, Relaxed); }
    result
}

fn permanent_queue(h: isize, from: &[PathBuf], pidls: Vec<(PathBuf, crate::sh::PortablePidl)>, p: &Arc<Progress>) -> Recycled {
    let _ole = match OleGuard::init() {
        Ok(g) => g,
        Err(e) => return Recycled::empty(crate::sh::Outcome::Failed(e)),
    };
    let _portable = crate::sh::enter_portable(pidls);
    delete_queue_with(from, p, false, |src| crate::sh::delete_permanent(h as *mut _, src, p.clone()))
}

pub(super) fn recycle_with(from: &[PathBuf], p: &Progress, delete: impl FnMut(&PathBuf) -> crate::sh::DeleteResult) -> Recycled {
    delete_queue_with(from, p, true, delete)
}

fn delete_queue_with(from: &[PathBuf], p: &Progress, track_bin: bool, mut delete: impl FnMut(&PathBuf) -> crate::sh::DeleteResult) -> Recycled {
    use crate::sh::Outcome;
    let from = outermost(from); // the shell no longer finds an item that went with its folder, and that would end the queue
    p.total_files.store(from.len() as u64, Relaxed);
    let mut result = Recycled::empty(Outcome::Done);
    let mut missing = Vec::new();
    'queue: for src in &from {
        p.set_current(src);
        loop {
            if !p.wait() { break 'queue; }
            let r = delete(src);
            if track_bin {
                let before = result.fresh.len();
                result.fresh.extend(r.new_paths.iter().filter_map(|path| crate::recycle::item_for_data(path)));
                if result.fresh.len() == before { missing.extend(r.deleted.iter().cloned()); }
            }
            result.deleted.extend(r.deleted);
            if p.cancelled() { break 'queue; }
            if let Some(path) = r.locked {
                if p.conflicts.retry(&path, &p.cancel) { continue; }
                result.outcome = Outcome::Cancelled;
            } else {
                match r.outcome {
                    Outcome::Done => {}
                    Outcome::Cancelled => {
                        p.cancel.store(true, Relaxed);
                        break 'queue;
                    }
                    Outcome::Failed(e) => {
                        result.outcome = Outcome::Failed(format!("{}: {e}", src.display()));
                        break 'queue;
                    }
                }
            }
            p.files.fetch_add(1, Relaxed);
            break;
        }
    }
    if track_bin && !missing.is_empty() { result.fresh.extend(crate::recycle::list_for(&missing)); }
    if p.cancelled() { result.outcome = Outcome::Cancelled; }
    result
}

/// `asked`: the user has agreed to this in our own box (`ask_delete`).
pub fn recycle_delete(h: isize, from: Vec<PathBuf>, asked: bool) -> bool {
    spawn(h, recycle_title(), move |p| {
        foreground_io(); // the shell moves the files: nothing here to hold back, and the dialog must not wait for an idle CPU
        let r = recycle_queue(h, &from, asked, p);
        let changed = !r.deleted.is_empty() || matches!(r.outcome, crate::sh::Outcome::Done);
        match (r.fresh.is_empty(), r.outcome) {
            (false, crate::sh::Outcome::Failed(e)) => Ok(JobProduct::Partial(UndoAction::Recycle(r.fresh), e, false)),
            (false, _) => Ok(JobProduct::Undo(UndoAction::Recycle(r.fresh))),
            (true, crate::sh::Outcome::Failed(message)) => Err(JobError { message, invalidate_undo: changed }),
            (true, _) if changed => Ok(JobProduct::Invalidate),
            _ => Ok(JobProduct::None),
        }
    })
}

/// Permanently deletes shell items (such as portable/MTP files that have no Recycle Bin) on a background STA thread.
pub fn delete_permanent(h: isize, from: Vec<PathBuf>) -> bool {
    let pidls = crate::sh::marshal_portable(&from, &PathBuf::new());
    spawn(h, delete_title(), move |p| {
        foreground_io();
        let r = permanent_queue(h, &from, pidls, p);
        let changed = !r.deleted.is_empty() || matches!(r.outcome, crate::sh::Outcome::Done);
        match r.outcome {
            crate::sh::Outcome::Failed(message) => Err(JobError { message, invalidate_undo: changed }),
            _ if changed => Ok(JobProduct::Invalidate),
            _ => Ok(JobProduct::None),
        }
    })
}

pub(crate) fn recycle_modal(h: isize, from: &[PathBuf], asked: bool) -> Recycled {
    modal(h, recycle_title(), |p| recycle_queue(h, from, asked, p))
}

pub(crate) fn delete_permanent_modal(h: isize, from: &[PathBuf]) -> Recycled {
    let pidls = crate::sh::marshal_portable(from, &PathBuf::new());
    modal(h, delete_title(), |p| permanent_queue(h, from, pidls, p))
}

pub(crate) fn undo_copies(h: isize, items: &[CopyRecord]) -> (Recycled, std::collections::HashSet<PathBuf>) {
    let mut skipped = std::collections::HashSet::new();
    let result = modal(h, recycle_title(), |p| {
        let _ole = match OleGuard::init() {
            Ok(g) => g,
            Err(e) => return Recycled::empty(crate::sh::Outcome::Failed(e)),
        };
        recycle_copies(items, p, &mut skipped, |src| crate::sh::delete_recycle(h as _, std::slice::from_ref(src), false, p.clone()))
    });
    (result, skipped)
}

fn recycle_copies(items: &[CopyRecord], p: &Progress, retired: &mut std::collections::HashSet<PathBuf>, mut delete: impl FnMut(&PathBuf) -> crate::sh::DeleteResult) -> Recycled {
    use crate::sh::{DeleteResult, Outcome};
    let index: std::collections::HashMap<_, _> = items.iter().map(|item| (&item.dst, item)).collect();
    let paths: Vec<_> = items.iter().map(|item| item.dst.clone()).collect();
    let mut skipped = None;
    let mut completed = Vec::new();
    let mut result = recycle_with(&paths, p, |path| {
        // Also recheck after every retry of a locked file, not just at the start of the batch.
        if index.get(path).is_some_and(|item| item.unchanged(|| p.wait())) {
            let r = delete(path);
            // The shell may report a different spelling or omit the original path. Only a
            // verified attempt can become redoable, never an item already missing before Undo.
            if r.deleted.iter().any(|d| crate::pins::same_path(d, path)) || (matches!(r.outcome, Outcome::Done)
                && matches!(crate::exact::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)) {
                completed.push(path.clone());
            }
            return r;
        }
        if p.cancelled() { return DeleteResult { outcome: Outcome::Cancelled, new_paths: vec![], deleted: vec![], locked: None }; }
        // A stale record must not block every older Ctrl+Z. Shell failures and cancellation remain retryable.
        retired.insert(path.clone());
        if !matches!(crate::exact::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            skipped.get_or_insert_with(|| path.clone());
        }
        DeleteResult { outcome: Outcome::Done, new_paths: vec![], deleted: vec![], locked: None }
    });
    result.deleted = completed;
    if let Some(path) = skipped {
        let message = tf!("Копия изменилась или её не удалось проверить. Сохранено: {}", "Copy changed or could not be verified. Kept: {}", ja: "コピーが変更されたか確認できないため保持しました: {}", pt: "Cópia alterada ou não verificada. Mantida: {}", zh: "副本已更改或无法验证，已保留：{}", cs: "Kopie se změnila nebo ji nelze ověřit. Zachováno: {}", es: "La copia cambió o no se pudo verificar. Se conservó: {}", de: "Kopie geändert oder nicht überprüfbar. Beibehalten: {}", fr: "Copie modifiée ou invérifiable. Conservée : {}", tr: "Kopya değişti veya doğrulanamadı. Korundu: {}", tw: "副本已變更或無法驗證，已保留：{}", ko: "복사본이 변경되었거나 확인할 수 없어 유지했습니다: {}", uk: "Копію змінено або не вдалося перевірити. Збережено: {}", ar: "تغيّرت النسخة أو تعذّر التحقق منها. تم الاحتفاظ بها: {}", pl: "Kopia zmieniła się lub nie udało się jej sprawdzić. Zachowano: {}", path.display());
        result.outcome = Outcome::Failed(match result.outcome {
            Outcome::Failed(e) => format!("{message}\n{e}"),
            _ => message,
        });
    }
    result
}

fn modal(h: isize, title: String, work: impl FnOnce(&Arc<Progress>) -> Recycled + Send) -> Recycled {
    let Some(p) = begin(h, title) else { return Recycled::empty(crate::sh::Outcome::Cancelled) };
    let result = std::thread::scope(|s| {
        let worker = s.spawn(|| work(&p));
        crate::progress::wait_for_result(|| worker.is_finished());
        worker.join().unwrap()
    });
    complete(&p, matches!(result.outcome, crate::sh::Outcome::Failed(_)));
    result
}

#[cfg(test)]
mod copy_tests {
    use super::*;
    use crate::undo::copies;
    use crate::sh::{DeleteResult, Outcome};
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rx-undo-copy-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn undo_copy_keeps_changed_replaced_and_extended_items_in_a_mixed_batch() {
        let root = temp("mixed");
        let src = root.join("src");
        let dst = root.join("dst");
        let bin = root.join("bin");
        for dir in [&src, &dst, &bin] { fs::create_dir(dir).unwrap(); }
        let mut paths = Vec::new();
        for name in ["edited", "replaced", "folder", "untouched", "tree"] {
            let path = src.join(name);
            if matches!(name, "folder" | "tree") {
                fs::create_dir_all(path.join("nested")).unwrap();
                fs::write(path.join("nested/a"), "data").unwrap();
            } else {
                fs::write(&path, "original").unwrap();
            }
            paths.push(path);
        }
        let p = Progress::new(String::new());
        let copied = super::super::copy::copy_now(&paths, &dst, false, &p);
        let Ok(JobProduct::Undo(UndoAction::Copy(items))) = super::super::volume::copy_product(copied, None)
            else { panic!("no copy history") };
        fs::write(dst.join("edited"), "my changes").unwrap();
        fs::rename(dst.join("replaced"), root.join("old")).unwrap();
        fs::write(dst.join("replaced"), "original").unwrap();
        fs::write(dst.join("folder/nested/new.txt"), "only copy").unwrap();
        // No live Shell operations. Move what would be recycled to a private test directory.
        let mut retired = std::collections::HashSet::new();
        let result = recycle_copies(&items, &Progress::new(String::new()), &mut retired, |path| {
            fs::rename(path, bin.join(path.file_name().unwrap())).unwrap();
            DeleteResult { outcome: Outcome::Done, new_paths: vec![], deleted: vec![], locked: None }
        });
        assert!(matches!(result.outcome, Outcome::Failed(_)));
        assert_eq!(retired.len(), 3);
        assert_eq!(result.deleted, [dst.join("untouched"), dst.join("tree")]);
        assert_eq!(fs::read(dst.join("edited")).unwrap(), b"my changes");
        assert_eq!(fs::read(dst.join("replaced")).unwrap(), b"original");
        assert_eq!(fs::read(dst.join("folder/nested/new.txt")).unwrap(), b"only copy");
        assert_eq!(fs::read(bin.join("untouched")).unwrap(), b"original");
        assert_eq!(fs::read(bin.join("tree/nested/a")).unwrap(), b"data");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn undo_copy_does_not_claim_a_file_added_while_workers_were_copying() {
        let dir = temp("late");
        let dst = dir.join("folder");
        let tracker = copies::Tracker::default();
        fs::create_dir(&dst).unwrap();
        tracker.copied(Path::new("folder"), &dst);
        fs::write(dst.join("new.txt"), "not ours").unwrap();
        fs::write(dst.join("copied.txt"), "ours").unwrap();
        tracker.copied(Path::new("folder/copied.txt"), &dst.join("copied.txt"));
        let items = tracker.finish(vec![(PathBuf::new(), dst.clone())]);
        assert!(!items[0].unchanged(|| true));
        fs::remove_file(dst.join("new.txt")).unwrap();
        assert!(items[0].unchanged(|| true));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn undo_copy_rechecks_a_folder_when_a_new_file_arrives_during_verification() {
        let dir = temp("during-scan");
        fs::write(dir.join("first"), "original").unwrap();
        let items = copies::capture(vec![(PathBuf::new(), dir.clone())], || true);
        let calls = std::cell::Cell::new(0);
        assert!(!items[0].unchanged(|| {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                std::thread::sleep(std::time::Duration::from_millis(30));
                fs::write(dir.join("later"), "keep").unwrap();
            }
            true
        }));
        assert_eq!(fs::read(dir.join("later")).unwrap(), b"keep");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn undo_copy_checks_nested_edits_even_when_size_and_write_time_match() {
        let dir = temp("edited");
        let file = dir.join("file");
        fs::write(&file, "old").unwrap();
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        let items = copies::capture(vec![(PathBuf::new(), dir.clone())], || true);
        assert!(items[0].unchanged(|| true));
        std::thread::sleep(std::time::Duration::from_millis(30));
        fs::write(&file, "new").unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(modified).unwrap();
        assert!(!items[0].unchanged(|| true));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn undo_copy_requires_a_complete_record_and_refreshes_it_after_redo() {
        let dir = temp("redo");
        let file = dir.join("copy");
        fs::write(&file, "data").unwrap();
        let pair = (PathBuf::new(), file.clone());
        let old = copies::capture(vec![pair.clone()], || true);
        let cancelled = copies::capture(vec![pair.clone()], || false);
        assert!(!cancelled[0].unchanged(|| true));
        assert!(!old[0].unchanged(|| false));
        fs::rename(&file, dir.join("bin")).unwrap();
        fs::write(&file, "data").unwrap();
        assert!(!old[0].unchanged(|| true));
        let new = copies::capture(vec![pair], || true);
        assert!(new[0].unchanged(|| true));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recycle_failure_includes_hex_hresult_when_windows_message_is_empty() {
        let path = PathBuf::from(r"E:\Downloads\sample.mp4");
        let hr = windows::core::HRESULT(0x8027_0035u32 as i32);
        let err = crate::sh::error_text(&windows::core::Error::from_hresult(hr));
        let result = recycle_with(std::slice::from_ref(&path), &Progress::new(String::new()), |_| {
            DeleteResult { outcome: Outcome::Failed(err.clone()), new_paths: vec![], deleted: vec![], locked: None }
        });
        assert!(matches!(result.outcome, Outcome::Failed(ref s) if s.contains("sample.mp4") && s.contains("0x80270035")), "{:?}", result.outcome);
    }

    #[test]
    fn recycle_batch_sends_all_outermost_items_in_one_call() {
        let paths = [PathBuf::from(r"E:\a.txt"), PathBuf::from(r"E:\dir"), PathBuf::from(r"E:\dir\inside.txt"), PathBuf::from(r"E:\b.txt")];
        let p = Progress::new(String::new());
        let mut calls = Vec::new();
        let result = recycle_batch_with(&paths, &p, |batch| {
            calls.push(batch.to_vec());
            DeleteResult { outcome: Outcome::Done, new_paths: vec![], deleted: batch.to_vec(), locked: None }
        });
        assert_eq!(result.outcome, Outcome::Done);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0], [PathBuf::from(r"E:\a.txt"), PathBuf::from(r"E:\dir"), PathBuf::from(r"E:\b.txt")]);
        assert_eq!(p.files.load(Relaxed), 3);
    }

    #[test]
    fn recycle_batch_retries_and_skips_only_remaining_items() {
        let a = PathBuf::from(r"E:\a.txt");
        let dir = PathBuf::from(r"E:\dir");
        let nested = PathBuf::from(r"E:\DIR\locked.txt");
        let b = PathBuf::from(r"E:\b.txt");
        let p = Progress::new(String::new());
        p.conflicts.skip_all_for_test();
        let mut calls = Vec::new();
        let result = recycle_batch_with(&[a.clone(), dir.clone(), b.clone()], &p, |batch| {
            calls.push(batch.to_vec());
            match calls.len() {
                1 => DeleteResult { outcome: Outcome::Failed("locked".into()), new_paths: vec![], deleted: vec![a.clone()], locked: Some(nested.clone()) },
                _ => DeleteResult { outcome: Outcome::Done, new_paths: vec![], deleted: batch.to_vec(), locked: None },
            }
        });
        assert_eq!(calls, vec![vec![a.clone(), dir, b.clone()], vec![b.clone()]]);
        assert_eq!(result.deleted, vec![a, b]);
        assert_eq!(result.outcome, Outcome::Cancelled);
        assert_eq!(p.files.load(Relaxed), 3);
    }
}
