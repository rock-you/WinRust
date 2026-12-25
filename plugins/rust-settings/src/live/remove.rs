//! Removing user-owned live wallpaper videos strictly inside `own_dir()`.

use super::{RUN, RUN_NAME, Video, engine, engine::engine_stop_if, is_video, own_dir};
use crate::{Cmd, Row, sys};
use std::path::{Path, PathBuf};
use winrust_common::live_wallpaper::Live;

const SHARING_VIOLATION: i32 = 32;
const REMOVE_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(200);
const REMOVE_RETRY_COUNT: usize = 10;

pub(super) fn norm_video_path(p: &str) -> String {
    if p.is_empty() { return String::new(); }
    let resolved = std::fs::canonicalize(p);
    let s = resolved.as_ref().map(|path| path.to_string_lossy());
    let p = s.as_deref().unwrap_or(p).replace('/', r"\");
    let stripped = p.strip_prefix(r"\\?\UNC\").map(|rest| format!(r"\\{rest}")).or_else(|| p.strip_prefix(r"\\?\").map(str::to_string));
    stripped.unwrap_or(p).trim_end_matches('\\').to_lowercase()
}

fn same_video_path(a: &str, b: &str) -> bool {
    !a.is_empty() && norm_video_path(a) == norm_video_path(b)
}

fn checked_own_video(path: &Path, dir: &Path) -> Result<PathBuf, String> {
    let base = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    let target = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    if !target.starts_with(&base) || target == base || target.parent() != Some(base.as_path()) || !target.is_file() || !is_video(&target) {
        return Err(t!("Можно удалять только свои видео из папки WinRust Wallpapers", "Only your own videos in WinRust Wallpapers can be removed", ja: "WinRust Wallpapers フォルダー内の自分の動画のみ削除できます", pt: "Apenas seus próprios vídeos em WinRust Wallpapers podem ser removidos", zh: "只能删除 WinRust Wallpapers 文件夹中的自有视频", es: "Solo se pueden quitar tus propios vídeos de WinRust Wallpapers", de: "Es können nur eigene Videos aus WinRust Wallpapers entfernt werden", fr: "Seules vos propres vidéos dans WinRust Wallpapers peuvent être supprimées", tr: "Yalnızca WinRust Wallpapers klasöründeki kendi videolarınız kaldırılabilir", tw: "只能移除 WinRust Wallpapers 資料夾中的自有影片", ko: "WinRust Wallpapers 폴더의 내 동영상만 제거할 수 있습니다", uk: "Можна видаляти лише власні відео з теки WinRust Wallpapers").into());
    }
    Ok(target)
}

fn clear_video(live: &mut Live, target: &Path) -> bool {
    let t = target.to_string_lossy();
    let mut changed = false;
    if same_video_path(&live.video, &t) {
        live.video.clear();
        changed = true;
    }
    for (_, v) in &mut live.per {
        if same_video_path(v, &t) {
            v.clear();
            changed = true;
        }
    }
    if changed && !live.active() {
        live.per.clear();
    }
    changed
}

fn remove_with_retry(
    retries: usize,
    mut remove_file: impl FnMut() -> std::io::Result<()>,
    mut wait: impl FnMut(),
) -> Result<(), String> {
    let mut left = retries;
    loop {
        match remove_file() {
            Ok(()) => return Ok(()),
            Err(e) if left > 0 && e.raw_os_error() == Some(SHARING_VIOLATION) => {
                left -= 1;
                wait();
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
pub(super) fn remove_in(
    path: &Path,
    dir: &Path,
    live: &mut Live,
    save: impl FnOnce(&Live) -> Result<(), String>,
) -> Result<bool, String> {
    remove_in_with(path, dir, live, save, |_| false)
}

fn remove_in_with(
    path: &Path,
    dir: &Path,
    live: &mut Live,
    save: impl FnOnce(&Live) -> Result<(), String>,
    stop_engine: impl FnOnce(&Path) -> bool,
) -> Result<bool, String> {
    let target = checked_own_video(path, dir)?;
    let mut stopped = clear_video(live, &target);
    if stopped { save(live)?; }
    stopped |= stop_engine(&target);
    // rs-wallpaper.exe polls wallpaper.txt every 500 ms and Wallpaper Engine may close its handle asynchronously.
    remove_with_retry(
        if stopped { REMOVE_RETRY_COUNT } else { 0 },
        || std::fs::remove_file(&target),
        || std::thread::sleep(REMOVE_RETRY_DELAY),
    )?;
    Ok(stopped)
}

/// Removes one of the user's own videos inside `own_dir()`, stopping it first if it is active.
pub fn remove(path: &Path) -> Result<(), String> {
    let dir = own_dir().ok_or_else(|| "Videos?".to_string())?;
    let mut live = Live::load();
    remove_in_with(
        path,
        &dir,
        &mut live,
        |l| {
            l.save().map_err(|e| e.to_string())?;
            if !l.active() { sys::set_hkcu_string(RUN, RUN_NAME, ""); }
            Ok(())
        },
        |target| engine().is_some_and(|exe| engine_stop_if(&exe, target)),
    ).map(|_| ())
}

pub(crate) fn remove_rows(videos: &[Video]) -> Vec<Row> {
    if videos.is_empty() { return vec![]; }
    let mut rows = vec![Row::Header(t!("Удалить видео", "Remove video", ja: "動画を削除", pt: "Remover vídeo", zh: "删除视频", es: "Quitar vídeo", de: "Video entfernen", fr: "Supprimer une vidéo", tr: "Videoyu kaldır", tw: "移除影片", ko: "동영상 제거", uk: "Видалити відео").into())];
    let action = t!("Удалить", "Remove", ja: "削除", pt: "Remover", zh: "移除", es: "Quitar", de: "Entfernen", fr: "Supprimer", tr: "Kaldır", tw: "移除", ko: "제거", uk: "Видалити");
    for v in videos {
        let name = Path::new(&v.path).file_name().unwrap_or_default().to_string_lossy();
        let label = tf!("Удалить «{}»", "Remove \"{}\"", ja: "「{}」を削除", pt: "Remover \"{}\"", zh: "删除“{}”", es: "Quitar «{}»", de: "„{}“ entfernen", fr: "Supprimer « {} »", tr: "\"{}\" kaldır", tw: "移除「{}」", ko: "\"{}\" 제거", uk: "Видалити «{}»", name);
        rows.push(Row::Item(label, action.into(), Cmd::RemoveVideo(v.path.clone())));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_retries_only_sharing_violations() {
        let mut calls = 0;
        let mut waits = 0;
        remove_with_retry(
            3,
            || {
                calls += 1;
                if calls < 3 { Err(std::io::Error::from_raw_os_error(SHARING_VIOLATION)) } else { Ok(()) }
            },
            || waits += 1,
        ).unwrap();
        assert_eq!((calls, waits), (3, 2));

        let mut other_waits = 0;
        let err = remove_with_retry(
            3,
            || Err(std::io::Error::from_raw_os_error(5)),
            || other_waits += 1,
        );
        assert!(err.is_err() && other_waits == 0);
        assert!(remove_rows(&[]).is_empty());
    }
}
