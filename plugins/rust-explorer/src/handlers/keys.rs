//! rust-explorer: keyboard shortcuts and list key handling.

use super::keyboard_menu;
#[cfg(test)]
use super::utf16_prefix_len;
use crate::*;

pub(crate) fn allow_close_tab_globally(on_list: bool, mods: u32) -> bool {
    on_list || mods & (winrust_common::shortcuts::MOD_CONTROL | winrust_common::shortcuts::MOD_ALT | winrust_common::shortcuts::MOD_WIN) != 0
}

pub(crate) fn allow_fullscreen_key(in_text_input: bool, mods: u32, vk: u32) -> bool {
    !in_text_input
        || mods & (winrust_common::shortcuts::MOD_CONTROL | winrust_common::shortcuts::MOD_ALT | winrust_common::shortcuts::MOD_WIN) != 0
        || matches!(vk, 0x70..=0x87)
}

/// Resolves a key press in the file list to a configurable Explorer action (or legacy Ctrl+N / F3 / F4 / Alt+D fallback).
fn resolve_explorer_shortcut(table: &winrust_common::shortcuts::Table, vk: u32, mods: u32, is_desk: bool, is_this_pc: bool) -> Option<winrust_common::shortcuts::Action> {
    use winrust_common::shortcuts::{ALL, Action, Tool, MOD_ALT, MOD_CONTROL};
    let is = |a: Action| table[a as usize].matches(mods, vk);
    if !is_desk {
        for a in [
            Action::ExplorerParent,
            Action::ExplorerQuickLook,
            Action::ExplorerSearch,
            Action::ExplorerAddress,
            Action::ExplorerToggleView,
            Action::ExplorerNewTab,
            Action::ExplorerCloseTab,
            Action::ExplorerNextTab,
            Action::ExplorerBack,
            Action::ExplorerForward,
        ] {
            if is(a) { return Some(a); }
        }
        let free = |m: u32, k: u32| !ALL.iter().any(|&a| a.tool() == Tool::Explorer && table[a as usize].matches(m, k));
        if vk == 0x72 && mods == 0 && free(0, 0x72) {
            return Some(Action::ExplorerSearch);
        }
        if (vk == 0x73 && mods == 0 && free(0, 0x73)) || (vk == 0x44 && mods == MOD_ALT && free(MOD_ALT, 0x44)) {
            return Some(Action::ExplorerAddress);
        }
    }
    for a in [
        Action::ExplorerProperties,
        Action::ExplorerRename,
        Action::ExplorerDelete,
        Action::ExplorerCopyPath,
        Action::ExplorerPasteShortcut,
        Action::ExplorerNewFolder,
        Action::ExplorerToggleHidden,
        Action::ExplorerRefresh,
    ] {
        if is(a) { return Some(a); }
    }
    // Ctrl+N: another tab in normal folders, or a new folder on the desktop (unless an Explorer shortcut overrides Ctrl+N).
    let free = |m: u32, k: u32| !ALL.iter().any(|&a| a.tool() == Tool::Explorer && table[a as usize].matches(m, k));
    if mods == MOD_CONTROL && vk == 0x44 && !table[Action::ExplorerDelete as usize].is_none() && free(MOD_CONTROL, 0x44) {
        return Some(Action::ExplorerDelete);
    }
    if mods == MOD_CONTROL && vk == 0x4E && free(MOD_CONTROL, 0x4E) && !is_this_pc {
        return Some(if is_desk { Action::ExplorerNewFolder } else { Action::ExplorerNewTab });
    }
    None
}

/// Handles configurable shortcuts and fixed list keys for the file list. Returns true when consumed.
pub(crate) unsafe fn handle_list_key(h: HWND, vk: u32, mods: u32) -> bool {
    use winrust_common::shortcuts::{self as sc, Action};
    if sc::is_modifier_vk(vk) {
        return false;
    }
    if vk == 0x1B && jobs::busy() {
        jobs::cancel();
        return true;
    }
    let (list, dir, paths) = selected();
    // Enter / Space / Left / Right on a date heading folds or unfolds its group
    let focus_hdr = ST.with_borrow(|st| {
        let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
        usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| r.hdr).map(|r| r.grp as usize)
    });
    if let Some(b) = focus_hdr {
        if mods == 0 && matches!(vk, 0x0D | 0x20 | 0x25 | 0x27) { toggle_collapse(h, b); return true; }
    }
    if let Some(act) = resolve_explorer_shortcut(&sc::snapshot(), vk, mods, desk(), this_pc(&dir)) {
        match act {
            Action::ExplorerParent => if let Some(p) = up_target(&dir) { go(h, p); }
            Action::ExplorerQuickLook => if let Some(p) = paths.first().filter(|p| p.is_file()) { unsafe { activate(h, p.clone(), false) }; }
            Action::ExplorerSearch => search_focus(),
            Action::ExplorerAddress => address_focus(),
            Action::ExplorerToggleView => toggle_view(h),
            Action::ExplorerNewTab => { tab_new(); reload(h); }
            Action::ExplorerCloseTab => tab_close(h),
            Action::ExplorerNextTab => {
                let next = ST.with_borrow(|st| (st.active + 1) % st.tabs.len());
                tab_select(h, next);
            }
            Action::ExplorerBack => unsafe { PostMessageW(h, WM_NAV, 1, 0); },
            Action::ExplorerForward => unsafe { PostMessageW(h, WM_NAV, 2, 0); },
            Action::ExplorerProperties => unsafe { PostMessageW(h, WM_NAV, 3, 0); },
            Action::ExplorerRename => if !this_pc(&dir) && !in_zip() {
                let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                if i >= 0 { put(list, LVM_EDITLABELW, i as usize, 0); }
            }
            Action::ExplorerDelete => if !paths.is_empty() && !in_zip() {
                delete_in_background(h, &paths);
            }
            Action::ExplorerCopyPath => if !paths.is_empty() {
                let _ = sh::clip_text(h, &path_text(&paths));
            }
            Action::ExplorerPasteShortcut => if !this_pc(&dir) && !in_zip() {
                let made = paste_shortcuts(h, &dir);
                reload(h);
                if !desk() && !made.is_empty() { select_paths(&made); }
            }
            Action::ExplorerNewFolder => if !this_pc(&dir) && !in_zip() {
                create_entry(h, &dir, true);
            }
            Action::ExplorerToggleHidden => if !desk() {
                toggle_show_hidden();
                reload(h);
            }
            Action::ExplorerRefresh if ui::recent() => show_recent(h),
            Action::ExplorerRefresh => { // reload, then keep the selected rows (the renamed file) selected and in view
                if showing_drives() { ui::nav_refresh(); }
                let keep = if desk() { Vec::new() } else { paths.clone() };
                reload(h);
                if !desk() && !keep.is_empty() { select_paths(&keep); }
            }
            _ => return false,
        }
        return true;
    }
    if mods == sc::MOD_SHIFT && vk == 0x2E && !paths.is_empty() && !in_zip() {
        // permanent delete: ask first (like Explorer), then background, multi-threaded, so a huge folder never freezes the UI
        let title = t!("Удаление файлов", "Delete File", ja: "ファイルの削除", pt: "Excluir arquivo", zh: "删除文件", es: "Eliminar archivo", de: "Datei löschen", fr: "Supprimer le fichier", tr: "Dosyayı sil", tw: "刪除檔案", ko: "파일 삭제", uk: "Видалення файлу");
        let prompt = if paths.len() == 1 {
            let name = paths[0].file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            tf!("Вы действительно хотите безвозвратно удалить «{}»?", "Are you sure you want to permanently delete \"{}\"?", ja: "「{}」を完全に削除してもよろしいですか?", pt: "Tem certeza de que deseja excluir \"{}\" permanentemente?", zh: "确实要永久删除“{}”吗？", es: "¿Seguro que quieres eliminar \"{}\" de forma permanente?", de: "Möchten Sie \"{}\" wirklich endgültig löschen?", fr: "Voulez-vous vraiment supprimer définitivement « {} » ?", tr: "\"{}\" öğesini kalıcı olarak silmek istediğinizden emin misiniz?", tw: "確定要永久刪除「{}」嗎？", ko: "\"{}\"을(를) 영구적으로 삭제하시겠습니까?", uk: "Ви дійсно хочете назавжди видалити «{}»?", name)
        } else {
            tf!("Вы действительно хотите безвозвратно удалить эти элементы ({})?", "Are you sure you want to permanently delete these {} items?", ja: "これらの {} 個の項目を完全に削除してもよろしいですか?", pt: "Tem certeza de que deseja excluir estes {} itens permanentemente?", zh: "确定要永久删除这 {} 个项目吗？", es: "¿Seguro que quieres eliminar estos {} elementos de forma permanente?", de: "Möchten Sie diese {} Elemente wirklich endgültig löschen?", fr: "Voulez-vous vraiment supprimer définitivement ces {} éléments ?", tr: "Bu {} öğeyi kalıcı olarak silmek istediğinizden emin misiniz?", tw: "確定要永久刪除這 {} 個項目嗎？", ko: "이 {}개 항목을 영구적으로 삭제하시겠습니까?", uk: "Ви дійсно хочете назавжди видалити ці елементи ({})?", paths.len())
        };
        if MessageBoxW(h, w(&prompt).as_ptr(), w(title).as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES {
            if paths.iter().all(|p| p.has_root() && exact::symlink_metadata(p).is_ok()) {
                if !jobs::delete(h as isize, paths.clone()) { crate::undo::warn_busy(h); }
            } else if matches!(sh::fileop(h, sh::Op::Erase, &paths, &dir), sh::Outcome::Done) {
                record_unsupported();
            }
            after_job(h);
        }
        return true;
    }
    if mods == 0 && vk == 0x5D && !desk() {
        unsafe { keyboard_menu(h, list) };
        return true;
    }
    if mods == (sc::MOD_CONTROL | sc::MOD_SHIFT) {
        if !desk() && matches!(vk, 0x31..=0x34 | 0x36) {
            if vk == 0x36 { set_thumbs(h, false); } else { set_thumb_size(h, [256, 96, 48, viewmode::SMALL][vk as usize - 0x31]); }
            return true;
        }
        if desk() && matches!(vk, 0x32..=0x34) {
            set_desktop_scale([125, 100, 75][vk as usize - 0x32]);
            reload(h);
            return true;
        }
    }
    if mods == sc::MOD_SHIFT && vk == 0x2D && !this_pc(&dir) {
        paste(h, &dir);
        reload(h);
        return true;
    }
    if mods == sc::MOD_CONTROL {
        match vk {
            0x2D if !paths.is_empty() => {
                match real_paths(&paths) { Ok(p) => { let _ = sh::clip_set(h, &p, false); } Err(e) => warn(h, &e) }
                return true;
            }
            0x43 | 0x58 if !paths.is_empty() => {
                match real_paths(&paths) { Ok(p) => { let _ = sh::clip_set(h, &p, vk == 0x58 && !in_zip()); } Err(e) => warn(h, &e) }
                return true;
            }
            0x41 => {
                let mut it: LVITEMW = unsafe { std::mem::zeroed() };
                it.stateMask = LVIS_SELECTED;
                it.state = LVIS_SELECTED;
                put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize);
                return true;
            }
            0x56 if !this_pc(&dir) => {
                paste(h, &dir);
                reload(h);
                return true;
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn ctrl_n_opens_tab_and_ctrl_shift_n_creates_folder_by_default() {
        use winrust_common::shortcuts::{defaults, Action, Shortcut, MOD_CONTROL, MOD_SHIFT};
        let t = defaults();
        assert_eq!(Action::ExplorerNewFolder.default(), Shortcut::new(MOD_CONTROL | MOD_SHIFT, 0x4E));
        assert_eq!(Action::ExplorerNewTab.default(), Shortcut::new(MOD_CONTROL, 0x54));

        // Normal folder: Ctrl+N and Ctrl+T open a tab, Ctrl+Shift+N creates a new folder
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x4E, MOD_CONTROL, false, false), Some(Action::ExplorerNewTab));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x54, MOD_CONTROL, false, false), Some(Action::ExplorerNewTab));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x4E, MOD_CONTROL | MOD_SHIFT, false, false), Some(Action::ExplorerNewFolder));

        // Desktop: both Ctrl+N and Ctrl+Shift+N create a new folder
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x4E, MOD_CONTROL, true, false), Some(Action::ExplorerNewFolder));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x4E, MOD_CONTROL | MOD_SHIFT, true, false), Some(Action::ExplorerNewFolder));

        // This PC: neither Ctrl+N tab fallback nor Ctrl+N folder applies
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x4E, MOD_CONTROL, false, true), None);

        // Remapping an Explorer action to Ctrl+N overrides the fallback
        let mut custom = t;
        custom[Action::ExplorerNewFolder as usize] = Shortcut::new(MOD_CONTROL, 0x4E);
        assert_eq!(super::resolve_explorer_shortcut(&custom, 0x4E, MOD_CONTROL, false, false), Some(Action::ExplorerNewFolder));

        // F3 -> Search, Alt+D -> Address bar
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x72, 0, false, false), Some(Action::ExplorerSearch));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x44, winrust_common::shortcuts::MOD_ALT, false, false), Some(Action::ExplorerAddress));
    }

    #[test]
    fn delete_and_copy_path_are_configurable() {
        use winrust_common::shortcuts::{defaults, Action, Shortcut, MOD_CONTROL, MOD_SHIFT};
        let t = defaults();
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x2E, 0, false, false), Some(Action::ExplorerDelete));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x43, MOD_CONTROL | MOD_SHIFT, false, false), Some(Action::ExplorerCopyPath));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x2E, 0, true, false), Some(Action::ExplorerDelete));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x43, MOD_CONTROL | MOD_SHIFT, true, false), Some(Action::ExplorerCopyPath));
        // Ctrl+Shift+V: Paste shortcut, in folders and on the desktop; plain Ctrl+V stays the fixed Paste key
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x56, MOD_CONTROL | MOD_SHIFT, false, false), Some(Action::ExplorerPasteShortcut));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x56, MOD_CONTROL | MOD_SHIFT, true, false), Some(Action::ExplorerPasteShortcut));
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x56, MOD_CONTROL, false, false), None);

        let mut custom = t;
        custom[Action::ExplorerCopyPath as usize] = Shortcut::new(MOD_CONTROL | MOD_SHIFT, 0x50);
        assert_eq!(super::resolve_explorer_shortcut(&custom, 0x50, MOD_CONTROL | MOD_SHIFT, false, false), Some(Action::ExplorerCopyPath));
        assert_eq!(super::resolve_explorer_shortcut(&custom, 0x43, MOD_CONTROL | MOD_SHIFT, false, false), None);
    }

    #[test]
    fn ctrl_d_delete_fallback_respects_disable_and_override() {
        use winrust_common::shortcuts::{defaults, Action, Shortcut, MOD_CONTROL, NONE};
        let t = defaults();
        assert_eq!(super::resolve_explorer_shortcut(&t, 0x44, MOD_CONTROL, false, false), Some(Action::ExplorerDelete));

        let mut off = t;
        off[Action::ExplorerDelete as usize] = NONE;
        assert_eq!(super::resolve_explorer_shortcut(&off, 0x44, MOD_CONTROL, false, false), None);

        let mut taken = t;
        taken[Action::ExplorerRefresh as usize] = Shortcut::new(MOD_CONTROL, 0x44);
        assert_eq!(super::resolve_explorer_shortcut(&taken, 0x44, MOD_CONTROL, false, false), Some(Action::ExplorerRefresh));
    }

    #[test]
    fn close_tab_requires_a_modifier_outside_the_file_list() {
        use winrust_common::shortcuts::{MOD_CONTROL, MOD_SHIFT};
        assert!(super::allow_close_tab_globally(true, 0));
        assert!(!super::allow_close_tab_globally(false, 0));
        assert!(!super::allow_close_tab_globally(false, MOD_SHIFT));
        assert!(super::allow_close_tab_globally(false, MOD_CONTROL));
    }

    #[test]
    fn fullscreen_key_allows_function_keys_and_modifiers_in_text_input() {
        use winrust_common::shortcuts::{MOD_ALT, MOD_CONTROL};
        assert!(super::allow_fullscreen_key(true, 0, 0x7A)); // F11 works in edit boxes
        assert!(super::allow_fullscreen_key(true, MOD_CONTROL, b'F' as u32));
        assert!(super::allow_fullscreen_key(true, MOD_ALT, b'F' as u32));
        assert!(!super::allow_fullscreen_key(true, 0, b'F' as u32)); // bare letter blocked while typing
        assert!(super::allow_fullscreen_key(false, 0, b'F' as u32));
    }

    #[test]
    fn utf16_prefix_len_never_splits_surrogate_pairs() {
        let s = "中𠀀"; // 1 BMP code unit + 2 supplementary Han code units = 3 total
        assert_eq!(super::utf16_prefix_len(s, 0), 0);
        assert_eq!(super::utf16_prefix_len(s, 1), 1);
        assert_eq!(super::utf16_prefix_len(s, 2), 1); // leave out the half surrogate
        assert_eq!(super::utf16_prefix_len(s, 3), 3);
        let decoded = String::from_utf16(&s.encode_utf16().take(super::utf16_prefix_len(s, 2)).collect::<Vec<_>>()).unwrap();
        assert_eq!(decoded, "中");
        let full = String::from_utf16(&s.encode_utf16().take(super::utf16_prefix_len(s, 3)).collect::<Vec<_>>()).unwrap();
        assert_eq!(full, s);
    }
}
