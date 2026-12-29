//! rust-explorer: the question before files go to the Recycle Bin (#1931). The switch is Windows' own "Display delete
//! confirmation dialog" (Properties of the Recycle Bin), so Explorer and this window always agree; Windows has it off.

use super::*;

const NO_CONFIRM: i32 = 0x4; // SHELLSTATE.fNoConfirmRecycle, the 3rd flag

fn explorer_policy(name: &str) -> bool {
    ["HKCU", "HKLM"].iter().any(|root| winrust_common::reg::get_dword(&format!(r"{root}\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer"), name) == Some(1))
}

/// The policy "Display confirmation dialog when deleting files" (user or machine) asks whatever the user picked.
fn forced() -> bool { explorer_policy("ConfirmFileDelete") }

pub(super) fn on() -> bool {
    let mut f: SHELLFLAGSTATE = unsafe { std::mem::zeroed() };
    unsafe { SHGetSettings(&mut f, SSF_NOCONFIRMRECYCLE) };
    f._bitfield & NO_CONFIRM == 0 || forced()
}

/// The menu switch: changes Windows' own setting, nothing else in it.
pub(super) fn flip() {
    let mut s: SHELLSTATEA = unsafe { std::mem::zeroed() };
    s._bitfield1 = if on() { NO_CONFIRM } else { 0 };
    unsafe { SHGetSetSettings(&mut s, SSF_NOCONFIRMRECYCLE, 1) };
}

pub(super) fn label() -> &'static str {
    t!("Спрашивать перед удалением в корзину", "Ask before moving to the Recycle Bin", ar: "السؤال قبل النقل إلى سلة المحذوفات", ja: "ごみ箱に移動する前に確認する", pt: "Perguntar antes de mover para a Lixeira", zh: "移到回收站前先询问", es: "Preguntar antes de mover a la Papelera de reciclaje", de: "Vor dem Verschieben in den Papierkorb nachfragen", fr: "Demander avant de placer dans la Corbeille", tr: "Geri Dönüşüm Kutusu'na taşımadan önce sor", tw: "移至資源回收筒前先詢問", ko: "휴지통으로 이동하기 전에 확인", uk: "Запитувати перед переміщенням до Кошика", pl: "Pytaj przed przeniesieniem do Kosza")
}

fn question(paths: &[PathBuf]) -> String {
    if let [p] = paths {
        let name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        return tf!("Переместить «{}» в корзину?", "Are you sure you want to move \"{}\" to the Recycle Bin?", ar: "هل أنت متأكد أنك تريد نقل \"{}\" إلى سلة المحذوفات؟", ja: "「{}」をごみ箱に移動しますか?", pt: "Tem certeza de que deseja mover \"{}\" para a Lixeira?", zh: "确实要把“{}”移到回收站吗？", es: "¿Seguro que quieres mover \"{}\" a la Papelera de reciclaje?", de: "Möchten Sie \"{}\" wirklich in den Papierkorb verschieben?", fr: "Voulez-vous vraiment placer « {} » dans la Corbeille ?", tr: "\"{}\" öğesini Geri Dönüşüm Kutusu'na taşımak istediğinizden emin misiniz?", tw: "確定要將「{}」移至資源回收筒嗎？", ko: "\"{}\"을(를) 휴지통으로 이동하시겠습니까?", uk: "Перемістити «{}» до Кошика?", pl: "Czy na pewno chcesz przenieść „{}” do Kosza?", name);
    }
    tf!("Переместить эти элементы ({}) в корзину?", "Are you sure you want to move these {} items to the Recycle Bin?", ar: "هل أنت متأكد أنك تريد نقل هذه العناصر الـ{} إلى سلة المحذوفات؟", ja: "これらの {} 個の項目をごみ箱に移動しますか?", pt: "Tem certeza de que deseja mover estes {} itens para a Lixeira?", zh: "确实要把这 {} 个项目移到回收站吗？", es: "¿Seguro que quieres mover estos {} elementos a la Papelera de reciclaje?", de: "Möchten Sie diese {} Elemente wirklich in den Papierkorb verschieben?", fr: "Voulez-vous vraiment placer ces {} éléments dans la Corbeille ?", tr: "Bu {} öğeyi Geri Dönüşüm Kutusu'na taşımak istediğinizden emin misiniz?", tw: "確定要將這 {} 個項目移至資源回收筒嗎？", ko: "이 {}개 항목을 휴지통으로 이동하시겠습니까?", uk: "Перемістити ці елементи ({}) до Кошика?", pl: "Czy na pewno chcesz przenieść te elementy ({}) do Kosza?", paths.len())
}

fn delete_title() -> &'static str {
    t!("Удаление файлов", "Delete File", ar: "حذف الملف", ja: "ファイルの削除", pt: "Excluir arquivo", zh: "删除文件", es: "Eliminar archivo", de: "Datei löschen", fr: "Supprimer le fichier", tr: "Dosyayı sil", tw: "刪除檔案", ko: "파일 삭제", uk: "Видалення файлу", pl: "Usuwanie pliku")
}

fn permanent_question(paths: &[PathBuf]) -> String {
    if let [p] = paths {
        let name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        return tf!("Вы действительно хотите безвозвратно удалить «{}»?", "Are you sure you want to permanently delete \"{}\"?", ar: "هل أنت متأكد أنك تريد حذف \"{}\" نهائيًا؟", ja: "「{}」を完全に削除してもよろしいですか?", pt: "Tem certeza de que deseja excluir \"{}\" permanentemente?", zh: "确实要永久删除“{}”吗？", es: "¿Seguro que quieres eliminar \"{}\" de forma permanente?", de: "Möchten Sie \"{}\" wirklich endgültig löschen?", fr: "Voulez-vous vraiment supprimer définitivement « {} » ?", tr: "\"{}\" öğesini kalıcı olarak silmek istediğinizden emin misiniz?", tw: "確定要永久刪除「{}」嗎？", ko: "\"{}\"을(를) 영구적으로 삭제하시겠습니까?", uk: "Ви дійсно хочете назавжди видалити «{}»?", pl: "Czy na pewno chcesz trwale usunąć „{}”?", name);
    }
    tf!("Вы действительно хотите безвозвратно удалить эти элементы ({})?", "Are you sure you want to permanently delete these {} items?", ar: "هل أنت متأكد أنك تريد حذف هذه العناصر الـ{} نهائيًا؟", ja: "これらの {} 個の項目を完全に削除してもよろしいですか?", pt: "Tem certeza de que deseja excluir estes {} itens permanentemente?", zh: "确实要永久删除这 {} 个项目吗？", es: "¿Seguro que quieres eliminar estos {} elementos de forma permanente?", de: "Möchten Sie diese {} Elemente wirklich endgültig löschen?", fr: "Voulez-vous vraiment supprimer définitivement ces {} éléments ?", tr: "Bu {} öğeyi kalıcı olarak silmek istediğinizden emin misiniz?", tw: "確定要永久刪除這 {} 個項目嗎？", ko: "이 {}개 항목을 영구적으로 삭제하시겠습니까?", uk: "Ви дійсно хочете назавжди видалити ці елементи ({})?", pl: "Czy na pewno chcesz trwale usunąć te elementy ({})?", paths.len())
}

/// Asks once for the whole selection when the switch is on. None = the user said no; Some(true) = asked and agreed, so
/// the shell need not ask again for each file; Some(false) = nothing was asked. Not while ST is borrowed.
pub(super) fn confirm(h: HWND, paths: &[PathBuf]) -> Option<bool> {
    if !on() { return Some(false); }
    let yes = unsafe { MessageBoxW(h, w(&question(paths)).as_ptr(), w(delete_title()).as_ptr(), MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND) } == IDYES;
    yes.then_some(true)
}

/// Marker file for opting out of Windows Explorer's default-Yes button on Shift+Delete (#4160).
fn permanent_default_no_marker() -> PathBuf {
    mixed_marker().with_file_name("permanent-delete-default-no")
}

fn permanent_default_yes_at(marker: &Path) -> bool {
    !marker.exists()
}

/// True when the Shift+Delete confirmation dialog defaults to Yes (matching Windows Explorer).
pub(super) fn permanent_default_yes() -> bool {
    permanent_default_yes_at(&permanent_default_no_marker())
}

/// Flips the default button of the Shift+Delete confirmation dialog between Yes and No (#4160).
pub(super) fn flip_permanent_default() {
    flip_marker(&permanent_default_no_marker());
}

pub(super) fn permanent_default_label() -> &'static str {
    t!("По умолчанию «Да» для Shift+Delete", "Default Shift+Delete to Yes", ar: "تعيين «نعم» كخيار افتراضي لـ Shift+Delete", ja: "Shift+Delete の既定を「はい」にする", pt: "Definir Sim como padrão para Shift+Delete", zh: "Shift+Delete 默认选中“是”", cs: "Výchozí volba Ano pro Shift+Delete", es: "Establecer Sí como predeterminado para Shift+Delete", de: "Shift+Entf standardmäßig auf Ja", fr: "Sélectionner Oui par défaut pour Maj+Suppr", tr: "Shift+Delete için varsayılanı Evet yap", tw: "Shift+Delete 預設選取「是」", ko: "Shift+Delete 기본값을 '예'로 설정", uk: "За замовчуванням «Так» для Shift+Delete", pl: "Domyślnie wybieraj Tak dla Shift+Delete")
}

fn permanent_flags(default_yes: bool) -> MESSAGEBOX_STYLE {
    let base = MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND;
    if default_yes { base } else { base | MB_DEFBUTTON2 }
}

fn is_unc_path(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let Some(rest) = s.strip_prefix(r"\\").or_else(|| s.strip_prefix("//")) else { return false; };
    if let Some(after) = rest.strip_prefix(r"?\").or_else(|| rest.strip_prefix("?/")) {
        let bytes = after.as_bytes();
        return bytes.len() >= 4 && bytes[..3].eq_ignore_ascii_case(b"UNC") && matches!(bytes[3], b'\\' | b'/');
    }
    !rest.is_empty() && !rest.starts_with(['.', '?', '\\', '/'])
}

fn drive_type_bypasses_bin(drive_type: u32) -> bool {
    matches!(drive_type, 2 | 4 | 5 | 6) // DRIVE_REMOVABLE, DRIVE_REMOTE, DRIVE_CDROM, DRIVE_RAMDISK
}

fn volume_guid(volume_name: &str) -> Option<&str> {
    let start = volume_name.find('{')?;
    let end = volume_name[start..].find('}')? + start;
    (end > start + 1).then_some(&volume_name[start..=end])
}

fn volume_bypasses_bin(dir: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    let dir_w = w(&dir.to_string_lossy());
    let mut vol = vec![0u16; dir_w.len().max(260) + 2];
    if unsafe { GetVolumePathNameW(dir_w.as_ptr(), vol.as_mut_ptr(), vol.len() as u32) } == 0 {
        return false;
    }
    let drive_type = unsafe { GetDriveTypeW(vol.as_ptr()) };
    if drive_type_bypasses_bin(drive_type) { return true; }
    if drive_type != 3 { return false; } // DRIVE_FIXED
    let mut name = [0u16; 64];
    if unsafe { GetVolumeNameForVolumeMountPointW(vol.as_ptr(), name.as_mut_ptr(), name.len() as u32) } == 0 {
        return false;
    }
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let text = String::from_utf16_lossy(&name[..len]);
    let Some(guid) = volume_guid(&text) else { return false; };
    winrust_common::reg::get_dword(&format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}"), "NukeOnDelete") == Some(1)
}

/// True when every path in `paths` will bypass the Recycle Bin (policy, portable/MTP, UNC/network, removable media,
/// or a fixed volume with NukeOnDelete), so callers can show one combined permanent-delete confirmation up front.
pub(super) fn permanently_deletes(paths: &[PathBuf]) -> bool {
    if paths.is_empty() { return false; }
    if explorer_policy("NoRecycleFiles") { return true; }
    let mut cache = std::collections::HashMap::<&Path, bool>::new();
    paths.iter().all(|p| {
        if sh::is_portable(p) || is_unc_path(p) { return true; }
        let dir = p.parent().unwrap_or(p.as_path());
        *cache.entry(dir).or_insert_with(|| volume_bypasses_bin(dir))
    })
}

/// Always asks before a permanent deletion (Shift+Delete, or items where the Recycle Bin is unavailable).
pub(super) fn confirm_permanent(h: HWND, paths: &[PathBuf]) -> bool {
    let flags = permanent_flags(permanent_default_yes());
    unsafe { MessageBoxW(h, w(&permanent_question(paths)).as_ptr(), w(delete_title()).as_ptr(), flags) == IDYES }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_one_file_and_counts_several() {
        let v = [PathBuf::from(r"C:\d\a.txt"), PathBuf::from(r"C:\d\b.txt")];
        assert_eq!(question(&v[..1]), "Переместить «a.txt» в корзину?");
        assert_eq!(question(&v), "Переместить эти элементы (2) в корзину?");
        assert_eq!(permanent_question(&v[..1]), "Вы действительно хотите безвозвратно удалить «a.txt»?");
        assert_eq!(permanent_question(&v), "Вы действительно хотите безвозвратно удалить эти элементы (2)?");
    }

    #[test]
    fn permanent_flags_match_default_button_choice() {
        let yes = permanent_flags(true);
        let no = permanent_flags(false);
        assert_eq!(yes & MB_DEFBUTTON2, 0, "default-Yes must not set MB_DEFBUTTON2");
        assert_eq!(no & MB_DEFBUTTON2, MB_DEFBUTTON2, "default-No must set MB_DEFBUTTON2");
        for flags in [yes, no] {
            assert_eq!(flags & MB_YESNO, MB_YESNO);
            assert_eq!(flags & MB_ICONWARNING, MB_ICONWARNING);
            assert_eq!(flags & MB_SETFOREGROUND, MB_SETFOREGROUND);
        }
    }

    #[test]
    fn permanent_default_marker_flips_between_yes_and_no() {
        let dir = env::temp_dir().join(format!("rx-shift-del-default-{}", std::process::id()));
        let marker = dir.join("permanent-delete-default-no");
        let _ = fs::remove_dir_all(&dir);
        assert!(permanent_default_yes_at(&marker), "absent marker defaults to Yes");
        flip_marker(&marker);
        assert!(!permanent_default_yes_at(&marker), "present marker switches default to No");
        flip_marker(&marker);
        assert!(permanent_default_yes_at(&marker), "second flip restores default Yes");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unc_drive_type_and_volume_guid_helpers_classify_recycle_bin_bypass() {
        assert!(is_unc_path(Path::new(r"\\server\share\file.txt")));
        assert!(is_unc_path(Path::new(r"//server/share/file.txt")));
        assert!(is_unc_path(Path::new(r"\\?\UNC\server\share\file.txt")));
        assert!(is_unc_path(Path::new(r"\\?\unc\server\share")));
        assert!(!is_unc_path(Path::new(r"C:\Users\file.txt")));
        assert!(!is_unc_path(Path::new(r"\\?\C:\Users\file.txt")));
        assert!(!is_unc_path(Path::new(r"\\.\C:\Users\file.txt")));
        assert!(!is_unc_path(Path::new(r"\\?\é")));

        assert!(drive_type_bypasses_bin(2)); // DRIVE_REMOVABLE
        assert!(!drive_type_bypasses_bin(3)); // DRIVE_FIXED
        assert!(drive_type_bypasses_bin(4)); // DRIVE_REMOTE
        assert!(drive_type_bypasses_bin(5)); // DRIVE_CDROM
        assert!(drive_type_bypasses_bin(6)); // DRIVE_RAMDISK
        assert!(!drive_type_bypasses_bin(0)); // DRIVE_UNKNOWN
        assert!(!drive_type_bypasses_bin(1)); // DRIVE_NO_ROOT_DIR

        assert_eq!(volume_guid(r"\\?\Volume{12345678-1234-1234-1234-1234567890ab}\"), Some("{12345678-1234-1234-1234-1234567890ab}"));
        assert_eq!(volume_guid(r"\\?\Volume{}\"), None);
        assert_eq!(volume_guid("no-guid"), None);
    }
}
