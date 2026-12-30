use crate::*;
use crate::exact as fs;
use super::{OPERATING, STACK, UndoAction, Take, drain_pending, steps::{copy_forward, move_back, move_forward, rename_many, not_found_text, recreate_created, remove_created}};

pub(super) struct UndoOutcome {
    pub(super) remaining: Option<UndoAction>,
    pub(super) completed: Option<UndoAction>,
    pub(super) error: Option<String>,
}

pub(super) fn done(completed: UndoAction) -> UndoOutcome { UndoOutcome { remaining: None, completed: Some(completed), error: None } }
pub(super) fn noop() -> UndoOutcome { UndoOutcome { remaining: None, completed: None, error: None } }
pub(super) fn cancelled(remaining: UndoAction) -> UndoOutcome { UndoOutcome { remaining: Some(remaining), completed: None, error: None } }
pub(super) fn failed(remaining: UndoAction, error: String) -> UndoOutcome { UndoOutcome { remaining: Some(remaining), completed: None, error: Some(error) } }

/// The old name may be taken by now: the next step has to use the name the item really got.
fn rename_done(name: Option<String>, action: impl FnOnce(String) -> UndoAction) -> UndoOutcome {
    let Some(name) = name else { record_unsupported(); return noop() }; // merged into another folder
    done(action(name))
}

fn perform_undo(h: HWND, action: &UndoAction) -> UndoOutcome {
    match action {
        UndoAction::Rename { from, to } => {
            let name = match from.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => return failed(action.clone(), from.display().to_string()),
            };
            if fs::symlink_metadata(to).is_err() { return failed(action.clone(), not_found_text(to)); }
            match desk::rename_file(h, to, &name) {
                (sh::Outcome::Done, name) => rename_done(name, |n| UndoAction::Rename { from: from.with_file_name(n), to: to.clone() }),
                (sh::Outcome::Cancelled, _) => cancelled(action.clone()),
                (sh::Outcome::Failed(e), _) => failed(action.clone(), e),
            }
        }
        UndoAction::Recycle(items) => {
            let mut completed = Vec::new();
            let mut remaining = Vec::new();
            let mut failed_text = Vec::new();
            for it in items {
                match recycle::restore(it) {
                    Err(e) => {
                        failed_text.push(format!("{}: {e}", it.orig.display()));
                        if !recycle::gone(it) { remaining.push(it.clone()); } // else no later try can work: the menu row goes (#4469)
                    }
                    // the old name may be taken: redo must recycle what came back, not the newer file there
                    Ok(to) => {
                        let mut back = it.clone();
                        back.orig = to;
                        completed.push(back);
                    }
                }
            }
            UndoOutcome {
                remaining: (!remaining.is_empty()).then_some(UndoAction::Recycle(remaining)),
                completed: (!completed.is_empty()).then_some(UndoAction::Recycle(completed)),
                error: (!failed_text.is_empty()).then(|| tf!("Не удалось восстановить:\n{}", "Couldn't restore:\n{}", ar: "تعذرت الاستعادة:\n{}", ja: "元に戻せませんでした:\n{}", pt: "Não foi possível restaurar:\n{}", zh: "无法还原：\n{}", es: "No se pudo restaurar:\n{}", de: "Konnte nicht wiederhergestellt werden:\n{}", fr: "Impossible de restaurer :\n{}", tr: "Geri yüklenemedi:\n{}", tw: "無法還原：\n{}", ko: "복원할 수 없습니다:\n{}", uk: "Не вдалося відновити:\n{}", pl: "Nie udało się przywrócić:\n{}", failed_text.join("\n"))),
            }
        }
        UndoAction::Created { path, dir: _, made } => match remove_created(path, *made) {
            Ok(()) if made.0 != 0 => noop(), // redo could only bring back an empty file, not what the template held
            Ok(()) => done(action.clone()),
            Err(e) => failed(action.clone(), e),
        },
        UndoAction::Move(pairs) => move_back(h, pairs),
        UndoAction::Renames(pairs) => rename_many(h, pairs, true),
        UndoAction::Copy(items) => super::copies::undo(h, items),
        UndoAction::Packed(archive) => super::copies::undo_packed(h, archive),
        UndoAction::Layout { before, .. } => match layouts::apply_snapshot(before) {
            Ok(()) => done(action.clone()),
            Err(e) => failed(action.clone(), e),
        },
    }
}

fn perform_redo(h: HWND, action: &UndoAction) -> UndoOutcome {
    match action {
        UndoAction::Rename { from, to } => {
            let name = match to.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => return failed(action.clone(), to.display().to_string()),
            };
            if fs::symlink_metadata(from).is_err() { return failed(action.clone(), not_found_text(from)); }
            match desk::rename_file(h, from, &name) {
                (sh::Outcome::Done, name) => rename_done(name, |n| UndoAction::Rename { from: from.clone(), to: from.with_file_name(n) }),
                (sh::Outcome::Cancelled, _) => cancelled(action.clone()),
                (sh::Outcome::Failed(e), _) => failed(action.clone(), e),
            }
        }
        UndoAction::Recycle(items) => {
            let paths: Vec<PathBuf> = items.iter().map(|it| it.orig.clone()).collect();
            let r = jobs::recycle_modal(h as isize, &paths, false);
            let fresh = r.fresh;
            let remaining: Vec<recycle::Item> = items.iter().filter(|it| {
                !r.deleted.iter().any(|p| pins::same_path(p, &it.orig)) && !fresh.iter().any(|n| pins::same_path(&n.orig, &it.orig))
            }).cloned().collect();
            let error = match r.outcome { sh::Outcome::Failed(e) => Some(e), _ => None };
            UndoOutcome {
                remaining: (!remaining.is_empty()).then_some(UndoAction::Recycle(remaining)),
                completed: (!fresh.is_empty()).then_some(UndoAction::Recycle(fresh)),
                error,
            }
        }
        UndoAction::Created { path, dir, .. } => match recreate_created(path, *dir) {
            Ok(()) => done(action.clone()),
            Err(e) => failed(action.clone(), e),
        },
        UndoAction::Move(pairs) => move_forward(h, pairs),
        UndoAction::Renames(pairs) => rename_many(h, pairs, false),
        UndoAction::Copy(pairs) => copy_forward(h, pairs),
        UndoAction::Packed(_) => noop(),
        UndoAction::Layout { after, .. } => match layouts::apply_snapshot(after) {
            Ok(()) => done(action.clone()),
            Err(e) => failed(action.clone(), e),
        },
    }
}

fn unsupported_text() -> &'static str {
    t!("Это действие нельзя отменить", "This action can't be undone", ar: "لا يمكن التراجع عن هذا الإجراء", ja: "この操作は元に戻せません", pt: "Esta ação não pode ser desfeita", zh: "此操作无法撤销", es: "Esta acción no se puede deshacer", de: "Diese Aktion kann nicht rückgängig gemacht werden", fr: "Cette action ne peut pas être annulée", tr: "Bu işlem geri alınamaz", tw: "此操作無法復原", ko: "이 작업은 실행 취소할 수 없습니다", uk: "Цю дію не можна скасувати", pl: "Tej czynności nie można cofnąć")
}

fn wait_text() -> &'static str {
    t!("Дождитесь окончания текущей операции", "Wait for the current file operation to finish", ar: "انتظر انتهاء عملية الملف الحالية", ja: "現在のファイル操作が終わるまでお待ちください", pt: "Aguarde o término da operação de arquivo atual", zh: "请等待当前文件操作完成", es: "Espere a que termine la operación de archivo actual", de: "Warten Sie, bis der aktuelle Dateivorgang beendet ist", fr: "Attendez la fin de l’opération de fichier en cours", tr: "Mevcut dosya işleminin bitmesini bekleyin", tw: "請等待目前的檔案操作完成", ko: "현재 파일 작업이 끝날 때까지 기다리세요", uk: "Дочекайтеся завершення поточної операції", pl: "Poczekaj na zakończenie bieżącej operacji na plikach")
}

/// A delete cannot be queued behind the running job: say so instead of doing nothing.
pub(crate) fn warn_busy(h: HWND) { warn(h, wait_text()); }

/// Ctrl+Z: undo the last operation recorded by this window.
pub(crate) fn undo_last(h: HWND) {
    if jobs::busy() {
        warn(h, wait_text());
        return;
    }
    if OPERATING.replace(true) { return; }
    match STACK.with_borrow_mut(|s| s.take()) {
        Take::Empty => {}
        Take::Unsupported => {
            STACK.with_borrow_mut(|s| s.items.clear()); // an unsupported operation cleared the history already
            warn(h, unsupported_text());
        }
        Take::Action { index, generation, action } => {
            let outcome = perform_undo(h, &action);
            if let Some(remaining) = outcome.remaining {
                // Keep a failed/partial action at its old position rather than pushing it over newer history.
                STACK.with_borrow_mut(|s| s.restore(index, generation, remaining));
            }
            if let Some(completed) = outcome.completed {
                STACK.with_borrow_mut(|s| s.push_redo(completed));
            }
            if let Some(text) = outcome.error {
                warn(h, &text);
            }
            reload(h);
        }
    }
    OPERATING.set(false);
    drain_pending();
}

/// Ctrl+Y: redo the last undone operation, as long as no new operation has replaced the redo history.
pub(crate) fn redo_last(h: HWND) {
    if jobs::busy() {
        warn(h, wait_text());
        return;
    }
    if OPERATING.replace(true) { return; }
    match STACK.with_borrow_mut(|s| s.take_redo()) {
        Take::Empty | Take::Unsupported => {}
        Take::Action { index, generation, action } => {
            let outcome = perform_redo(h, &action);
            if let Some(remaining) = outcome.remaining {
                STACK.with_borrow_mut(|s| s.restore_redo(index, generation, remaining));
            }
            if let Some(completed) = outcome.completed {
                STACK.with_borrow_mut(|s| s.push_undo(completed));
            }
            if let Some(text) = outcome.error {
                warn(h, &text);
            }
            reload(h);
        }
    }
    OPERATING.set(false);
    drain_pending();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_forgets_what_the_bin_no_longer_holds() {
        let d = std::env::temp_dir().join(format!("rx-undo-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let bin = d.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let item = |bin: &Path, n: &str| recycle::Item { info: bin.join(format!("$I{n}")), data: bin.join(format!("$R{n}")), orig: d.join("old").join(n), size: 1, deleted: 0, dir: false, icon: 0 };
        let (kept, emptied, unplugged) = (item(&bin, "kept"), item(&bin, "emptied"), item(&d.join("no-drive"), "unplugged"));
        let undo = |items: &[&recycle::Item]| perform_undo(std::ptr::null_mut(), &UndoAction::Recycle(items.iter().map(|&i| i.clone()).collect()));

        let r = undo(&[&emptied]);
        assert!(r.error.is_some() && r.remaining.is_none() && r.completed.is_none());
        assert!(!d.join("old").exists(), "nothing came back, so its folder is not made");

        std::fs::write(&kept.data, "x").unwrap();
        let r = undo(&[&emptied, &kept, &unplugged]);
        assert!(matches!(r.completed, Some(UndoAction::Recycle(v)) if v.len() == 1 && v[0].orig == kept.orig));
        assert!(matches!(r.remaining, Some(UndoAction::Recycle(v)) if v.len() == 1 && v[0].orig == unplugged.orig), "an unplugged drive can come back");
        assert!(kept.orig.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
