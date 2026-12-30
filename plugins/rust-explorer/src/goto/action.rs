//! Goto action execution: opening folders/files/apps and copying/moving to favorite folders.
use std::{
    env,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::HWND,
    Storage::FileSystem::GetFullPathNameW,
    UI::{
        Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL},
        Shell::{SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};
use winrust_common::tf;
use crate::{AfterTransfer, ST, desk, jobs, load, pins, start_fileop, tab_open, tab_select, w, warn};
use super::{GotoAction, GotoEntry, config::{GotoItem, ItemKind, append_bookmark, open_config_file}};

/// Resolves forward slashes, `.`, and `..` segments via Win32 `GetFullPathNameW` (works on non-existent paths too).
pub(super) fn normalize_path(path: &Path) -> PathBuf {
    let wide = w(&path.to_string_lossy());
    let len = unsafe { GetFullPathNameW(wide.as_ptr(), 0, ptr::null_mut(), ptr::null_mut()) };
    if len == 0 { return path.to_path_buf(); }
    let mut buf = vec![0u16; len as usize + 1];
    let n = unsafe { GetFullPathNameW(wide.as_ptr(), buf.len() as u32, buf.as_mut_ptr(), ptr::null_mut()) };
    if n == 0 || n as usize >= buf.len() { return path.to_path_buf(); }
    PathBuf::from(String::from_utf16_lossy(&buf[..n as usize]))
}

pub(super) fn can_transfer_to(selection: &[PathBuf], dest: &Path, is_move: bool) -> bool {
    let dest_norm = normalize_path(dest);
    let sel_norm: Vec<PathBuf> = selection.iter().map(|p| normalize_path(p)).collect();
    if sel_norm.iter().any(|p| dest_norm.ancestors().any(|a| pins::same_path(a, p))) { return false; }
    if is_move && sel_norm.iter().all(|p| p.parent().is_some_and(|par| pins::same_path(par, &dest_norm))) { return false; }
    true
}

pub fn execute(h: HWND, id: u32, entries: &[GotoEntry], selection: &[PathBuf]) -> bool {
    let Some(entry) = entries.iter().find(|e| e.id == id) else { return false };
    match &entry.action {
        GotoAction::Open(item) => open_item(h, item),
        GotoAction::CopyTo(dest) => transfer_to(h, selection, dest, false),
        GotoAction::MoveTo(dest) => transfer_to(h, selection, dest, true),
        GotoAction::AddPath { path, group } => { let _ = append_bookmark(path, group); }
        GotoAction::OpenConfig => open_config_file(h),
    }
    true
}

fn open_item(h: HWND, item: &GotoItem) {
    let path = PathBuf::from(&item.target);
    if item.kind == ItemKind::Folder {
        if !path.is_dir() {
            let msg = tf!("Папка не найдена: {}", "Folder not found: {}", ar: "المجلد غير موجود: {}", ja: "フォルダーが見つかりません: {}", pt: "Pasta não encontrada: {}", zh: "找不到文件夹：{}", cs: "Složka nebyla nalezena: {}", es: "Carpeta no encontrada: {}", de: "Ordner nicht gefunden: {}", fr: "Dossier introuvable : {}", tr: "Klasör bulunamadı: {}", tw: "找不到資料夾：{}", ko: "폴더를 찾을 수 없습니다: {}", uk: "Теку не знайдено: {}", pl: "Nie znaleziono folderu: {}", &item.target);
            warn(h, &msg);
            return;
        }
        if desk() {
            if let Ok(exe) = env::current_exe() { let _ = std::process::Command::new(exe).arg(&path).spawn(); }
        } else if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 {
            tab_open(path);
            let idx = ST.with_borrow(|st| st.tabs.len().saturating_sub(1));
            tab_select(h, idx);
        } else {
            load(h, path);
        }
        return;
    }
    let verb = if item.admin { "runas" } else { "open" };
    let cwd = path.parent().filter(|p| p.is_dir()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let (v, f, a, d) = (w(verb), w(&item.target), w(&item.args), w(&cwd));
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.hwnd = h;
        sei.lpVerb = v.as_ptr();
        sei.lpFile = f.as_ptr();
        sei.lpParameters = if item.args.is_empty() { ptr::null() } else { a.as_ptr() };
        sei.lpDirectory = if cwd.is_empty() { ptr::null() } else { d.as_ptr() };
        sei.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&mut sei);
    }
}

fn transfer_to(h: HWND, selection: &[PathBuf], dest: &Path, is_move: bool) {
    if selection.is_empty() || !dest.is_dir() || !can_transfer_to(selection, dest, is_move) { return; }
    let dest_buf = dest.to_path_buf();
    let fast = jobs::can_fast_copy(selection, dest)
        && !(is_move && selection.iter().all(|p| jobs::same_volume(p, dest)))
        && !jobs::clashes(selection, dest)
        && jobs::writable(dest);
    if fast && !jobs::busy() {
        jobs::copy(h as isize, selection.to_vec(), dest_buf, if is_move { Some(0) } else { None });
    } else {
        start_fileop(h, is_move, selection.to_vec(), dest_buf, 0, AfterTransfer::Refresh, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_copy_or_move_into_self_or_same_parent_including_unnormalized_paths() {
        let dir = PathBuf::from(r"C:\Work");
        let child = PathBuf::from(r"C:\Work\a.txt");
        assert!(!can_transfer_to(std::slice::from_ref(&dir), &dir, false));
        assert!(!can_transfer_to(std::slice::from_ref(&dir), Path::new(r"c:\work\sub"), false));
        assert!(!can_transfer_to(std::slice::from_ref(&dir), Path::new("C:/Work/Sub"), false));
        assert!(!can_transfer_to(std::slice::from_ref(&dir), Path::new(r"C:\Other\..\Work\Sub"), false));
        assert!(can_transfer_to(std::slice::from_ref(&child), &dir, false));
        assert!(!can_transfer_to(std::slice::from_ref(&child), Path::new(r"C:\Other\..\Work"), true));
        assert!(!can_transfer_to(std::slice::from_ref(&child), Path::new("c:/work"), true));
    }
}
