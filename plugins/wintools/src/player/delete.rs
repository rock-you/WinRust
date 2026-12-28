use super::layout::layout;
use super::media::{open, open_row};
use super::playlist::is_video;
use super::state::*;
use crate::gui::*;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::{
    Graphics::Gdi::InvalidateRect,
    UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_NORECURSION, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW},
};

const DE_OPCANCELLED: i32 = 0x75;

enum DeleteOutcome {
    Deleted,
    Cancelled,
    Failed(i32),
}
use winrust_common::{t, tf};

pub(super) fn double_null(path: &Path) -> Option<Vec<u16>> {
    if !path.is_absolute() {
        return None;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16]) {
        return None;
    }
    if wide.iter().any(|&c| c == 0 || c == b'*' as u16 || c == b'?' as u16) {
        return None;
    }
    let mut out = wide;
    out.push(0);
    out.push(0);
    Some(out)
}

pub(super) fn confirm_text(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if is_video(path) {
        tf!(
            "Вы уверены, что хотите удалить это видео?\n\n{name}",
            "Are you sure you want to delete this video?\n\n{name}",
            ar: "هل أنت متأكد من أنك تريد حذف هذا الفيديو؟\n\n{name}",
            ja: "この動画を削除してもよろしいですか？\n\n{name}",
            pt: "Tem certeza de que deseja excluir este vídeo?\n\n{name}",
            zh: "确定要删除此视频吗？\n\n{name}",
            es: "¿Seguro que quieres eliminar este vídeo?\n\n{name}",
            de: "Möchten Sie dieses Video wirklich löschen?\n\n{name}",
            fr: "Voulez-vous vraiment supprimer cette vidéo ?\n\n{name}",
            tr: "Bu videoyu silmek istediğinizden emin misiniz?\n\n{name}",
            tw: "確定要刪除此影片嗎？\n\n{name}",
            uk: "Ви впевнені, що хочете видалити це відео?\n\n{name}",
            pl: "Czy na pewno chcesz usunąć ten film?\n\n{name}"
        )
    } else {
        tf!(
            "Вы уверены, что хотите удалить этот файл?\n\n{name}",
            "Are you sure you want to delete this file?\n\n{name}",
            ar: "هل أنت متأكد من أنك تريد حذف هذا الملف؟\n\n{name}",
            ja: "このファイルを削除してもよろしいですか？\n\n{name}",
            pt: "Tem certeza de que deseja excluir este arquivo?\n\n{name}",
            zh: "确定要删除此文件吗？\n\n{name}",
            es: "¿Seguro que quieres eliminar este archivo?\n\n{name}",
            de: "Möchten Sie diese Datei wirklich löschen?\n\n{name}",
            fr: "Voulez-vous vraiment supprimer ce fichier ?\n\n{name}",
            tr: "Bu dosyayı silmek istediğinizden emin misiniz?\n\n{name}",
            tw: "確定要刪除此檔案嗎？\n\n{name}",
            uk: "Ви впевнені, що хочете видалити цей файл?\n\n{name}",
            pl: "Czy na pewno chcesz usunąć ten plik?\n\n{name}"
        )
    }
}

pub(super) fn next_after_remove(files: &mut Vec<PathBuf>, idx: Option<usize>, path: &Path) -> Option<usize> {
    let at = idx.filter(|&i| files.get(i).is_some_and(|p| p == path))
        .or_else(|| files.iter().position(|p| p == path));
    let removed = if let Some(i) = at {
        files.remove(i);
        i
    } else {
        return idx.filter(|&i| i < files.len());
    };
    (!files.is_empty()).then(|| removed.min(files.len() - 1))
}

fn reset_empty(h: HWND) {
    clear_file();
    SUBS.set(vec![]);
    SUB_LINE.with_borrow_mut(String::clear);
    POS.set(0);
    DUR.set(0);
    PROG.set(0.0);
    SCREEN.with_borrow_mut(|s| *s = ScreenKind::Empty);
    if SCREEN_HWND.get() != 0 {
        unsafe { InvalidateRect(SCREEN_HWND.get() as HWND, std::ptr::null(), 0) };
    }
    set_text(h, t!("Плеер", "Player", ar: "المشغّل", ja: "プレーヤー", pt: "Reprodutor", zh: "播放器", es: "Reproductor", de: "Player", fr: "Lecteur", tr: "Oynatıcı", tw: "媒體播放器", uk: "Плеєр", pl: "Odtwarzacz"));
    layout(h);
}

fn move_to_recycle_bin(h: HWND, path: &Path) -> DeleteOutcome {
    let Some(from) = double_null(path) else {
        return DeleteOutcome::Failed(123); // ERROR_INVALID_NAME
    };
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.hwnd = h;
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    // FOF_WANTNUKEWARNING still prompts before a permanent delete when the Recycle Bin cannot hold the file.
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NORECURSION | FOF_WANTNUKEWARNING) as u16;
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc == 0 && op.fAnyOperationsAborted == 0 {
        DeleteOutcome::Deleted
    } else if op.fAnyOperationsAborted != 0 || rc == DE_OPCANCELLED {
        DeleteOutcome::Cancelled
    } else {
        DeleteOutcome::Failed(rc)
    }
}

fn remove_and_advance(h: HWND, cur: Option<usize>, path: &Path) {
    let next = LIST.with_borrow_mut(|files| next_after_remove(files, cur, path));
    if let Some(i) = next {
        open_row(h, i);
    } else {
        reset_empty(h);
    }
}

pub(super) fn delete_current(h: HWND) {
    let Some(path) = current_file() else { return };
    if !confirm(h, &confirm_text(&path)) {
        return;
    }
    if current_file().as_ref() != Some(&path) {
        return;
    }
    let cur = CURRENT.get();
    // Release MFPlay before moving the file so Windows does not reject the delete with a sharing violation.
    if let Some(old) = PLAYER.take() {
        let _ = unsafe { old.Shutdown() };
    }
    PLAYING.set(false);
    PLAYED.set(false);
    WAIT.set(0);
    match move_to_recycle_bin(h, &path) {
        DeleteOutcome::Deleted => remove_and_advance(h, cur, &path),
        outcome => {
            if let DeleteOutcome::Failed(rc) = outcome {
                let msg = tf!(
                    "Не удалось переместить файл в корзину (код {rc})",
                    "Could not move file to the Recycle Bin (code {rc})",
                    ar: "تعذّر نقل الملف إلى سلة المحذوفات (الرمز {rc})",
                    ja: "ファイルをごみ箱に移動できませんでした (コード {rc})",
                    pt: "Não foi possível mover o arquivo para a Lixeira (código {rc})",
                    zh: "无法将文件移至回收站（错误代码 {rc}）",
                    es: "No se pudo mover el archivo a la Papelera de reciclaje (código {rc})",
                    de: "Die Datei konnte nicht in den Papierkorb verschoben werden (Code {rc})",
                    fr: "Impossible de déplacer le fichier vers la Corbeille (code {rc})",
                    tr: "Dosya Geri Dönüşüm Kutusuna taşınamadı (kod {rc})",
                    tw: "無法將檔案移至資源回收筒（代碼 {rc}）",
                    uk: "Не вдалося перемістити файл до кошика (код {rc})",
                    pl: "Nie udało się przenieść pliku do Kosza (kod {rc})"
                );
                info(h, &msg);
            }
            if !path.exists() {
                remove_and_advance(h, cur, &path);
                return;
            }
            let track = cur.and_then(Track::row).filter(|t| t.path == path).or_else(|| Track::file(path));
            if let Some(t) = track {
                open(h, t);
            } else {
                reset_empty(h);
            }
        }
    }
}
