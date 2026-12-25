use super::{HEADS, Volume, current, list_h, load};
use crate::gui::*;
use std::ptr::null;
use windows_sys::Win32::{
    Storage::FileSystem::{
        DeleteVolumeMountPointW, GetLogicalDrives, GetVolumeNameForVolumeMountPointW,
        SetVolumeLabelW, SetVolumeMountPointW,
    },
    UI::Shell::{SHFMT_ERROR, SHFMT_ID_DEFAULT, SHFMT_NOFORMAT, SHFormatDrive, ShellExecuteW},
};
use winrust_common::{t, tf};

pub(super) fn denied(h: HWND) {
    let e = std::io::Error::last_os_error();
    info(h, &format!("{e}\n\n{}", t!("Нужны права администратора: меню «Действие».", "Administrator rights are needed: see the Action menu.", tw: "需要系統管理員權限：請見「動作」選單。", uk: "Потрібні права адміністратора: меню «Дія».", es: "Se necesitan derechos de administrador: consulte el menú Acción.")));
}

pub(super) fn rename(h: HWND) {
    let Some(v) = current(h) else { return };
    let Some(label) = prompt(h, t!("Новая метка тома", "New volume label", tw: "新磁碟區標籤", uk: "Нова мітка тома", es: "Etiqueta del nuevo volumen"), &v.label) else { return };
    if unsafe { SetVolumeLabelW(w(&v.guid).as_ptr(), w(&label).as_ptr()) } == 0 {
        denied(h);
    }
    load();
}

/// "d", "D:" -> "D:\". A and B are left alone.
pub fn mount_point(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches(['\\', ':']);
    let c = s.chars().next()?.to_ascii_uppercase();
    (s.len() == 1 && ('C'..='Z').contains(&c)).then(|| format!("{c}:\\"))
}

pub(super) fn letter(h: HWND) {
    let Some(v) = current(h) else { return };
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + "\\";
    if v.mount.eq_ignore_ascii_case(&system) {
        return info(h, t!("Букву системного диска менять нельзя", "The system drive keeps its letter", tw: "無法變更系統磁碟機的代號", uk: "Літеру системного диска змінювати не можна", es: "La unidad del sistema conserva su letra"));
    }
    if !v.mount.is_empty() && v.mount.len() != 3 {
        return info(h, t!("Том подключён в папку, здесь его не переназначить", "The volume is mounted in a folder; it cannot be changed here", tw: "此磁碟區已掛接至資料夾，無法在此變更", uk: "Том підключено до теки, тут його не перепризначити", es: "El volumen está montado en una carpeta; no se puede cambiar aquí"));
    }
    let Some(s) = prompt(h, t!("Новая буква (пусто — убрать)", "New letter (empty removes it)", tw: "新磁碟機代號 (留空以移除)", uk: "Нова літера (порожньо — прибрати)", es: "Nueva letra (vacío la quita)"), v.mount.get(..1).unwrap_or("")) else { return };
    let new = if s.trim().is_empty() {
        None
    } else {
        match mount_point(&s) {
            Some(m) if unsafe { GetLogicalDrives() } & (1 << (m.as_bytes()[0] - b'A')) == 0 => Some(m),
            _ => return info(h, t!("Эта буква занята или не подходит", "That letter is taken or not valid", tw: "此磁碟機代號已被使用或無效", uk: "Ця літера зайнята або не підходить", es: "Esa letra está ocupada o no es válida")),
        }
    };
    if !v.mount.is_empty() && !confirm(h, &tf!("Программы, которые обращаются к {}, перестанут находить файлы. Продолжить?", "Programs that use {} will no longer find their files. Continue?", tw: "使用 {} 的程式將無法再找到檔案。確定要繼續嗎？", uk: "Програми, які звертаються до {}, перестануть знаходити файли. Продовжити?", es: "Los programas que usan {} dejarán de encontrar sus archivos. ¿Continuar?", v.mount)) {
        return;
    }
    if !v.mount.is_empty() && !still_there(h, &v) {
        return;
    }
    // a volume holds one letter here: free the old one first and give it back if the new one fails
    if !v.mount.is_empty() && unsafe { DeleteVolumeMountPointW(w(&v.mount).as_ptr()) } == 0 {
        return denied(h);
    }
    if let Some(m) = new {
        if unsafe { SetVolumeMountPointW(w(&m).as_ptr(), w(&v.guid).as_ptr()) } == 0 {
            denied(h);
            if !v.mount.is_empty() {
                unsafe { SetVolumeMountPointW(w(&v.mount).as_ptr(), w(&v.guid).as_ptr()) };
            }
        }
    }
    load();
}

pub(super) fn open(h: HWND) {
    let Some(v) = current(h) else { return };
    if !v.mount.is_empty() {
        unsafe { ShellExecuteW(h, w("open").as_ptr(), w(&v.mount).as_ptr(), null(), null(), SW_SHOW) };
    }
}

/// The letter of a volume that may be formatted, deleted or resized: "D:\\" that is neither the system drive
/// nor the one holding `exe`.
pub fn destructible(mount: &str, system: &str, exe: &str) -> Option<char> {
    let m = mount_point(mount).filter(|m| mount.len() == 3 && m.eq_ignore_ascii_case(mount))?;
    let on = |path: &str| path.get(..2).is_some_and(|p| p.eq_ignore_ascii_case(&m[..2]));
    (!on(system) && !on(exe)).then(|| m.as_bytes()[0] as char)
}

pub(super) fn target(h: HWND) -> Option<(Volume, char)> {
    let v = current(h)?;
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    match destructible(&v.mount, &system, &exe) {
        Some(c) => Some((v, c)),
        None => {
            info(h, t!("Здесь можно менять только тома с буквой, кроме системного", "Only lettered volumes other than the system one can be changed here", tw: "此處僅能變更系統磁碟區以外、具有磁碟機代號的磁碟區", uk: "Тут можна змінювати лише томи з літерою, окрім системного", es: "Solo se pueden cambiar aquí volúmenes con letra distintos del del sistema"));
            None
        }
    }
}

/// The letter still leads to the volume that was picked: after a stick is swapped, the list still shows the old one.
pub(super) fn still_there(h: HWND, v: &Volume) -> bool {
    let mut guid = [0u16; 64];
    let same = unsafe { GetVolumeNameForVolumeMountPointW(w(&v.mount).as_ptr(), guid.as_mut_ptr(), 64) } != 0 && from_w(&guid).eq_ignore_ascii_case(&v.guid);
    if !same {
        info(h, &tf!("Диск {} сменился, список обновлён. Ничего не изменено.", "Drive {} has changed, the list was refreshed. Nothing was done.", tw: "磁碟機 {} 已變更，清單已重新整理。未進行任何修改。", uk: "Диск {} змінився, список оновлено. Нічого не змінено.", es: "La unidad {} ha cambiado, se actualizó la lista. No se hizo nada.", v.mount));
        load();
    }
    same
}

pub(super) fn typed_letter(h: HWND, what: &str, letter: char) -> bool {
    let ask = tf!("{what} Введите {letter}, чтобы подтвердить", "{what} Type {letter} to confirm", tw: "{what} 請輸入 {letter} 以確認", uk: "{what} Введіть {letter}, щоб підтвердити", es: "{what} Escriba {letter} para confirmar");
    prompt(h, &ask, "").is_some_and(|s| s.trim().eq_ignore_ascii_case(&letter.to_string()))
}

/// One Storage command; only numbers and a checked letter ever go into it.
pub(super) fn storage(h: HWND, command: String) {
    use std::os::windows::process::CommandExt;
    let script = format!("$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; try {{ {command} | Out-Null }} catch {{ [Console]::Out.Write($_.Exception.Message); exit 1 }}");
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    // shortcut: the window waits for the command; move to a thread if a resize takes too long to sit through
    let out = std::process::Command::new(format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x0800_0000)
        .output();
    match out {
        Ok(o) if o.status.success() => {}
        Ok(o) => info(h, &format!("{}\n\n{}", String::from_utf8_lossy(&o.stdout).trim(), t!("Возможно, нужны права администратора: меню «Действие».", "Administrator rights may be needed: see the Action menu.", tw: "可能需要系統管理員權限：請見「動作」選單。", uk: "Можливо, потрібні права адміністратора: див. меню «Дія».", es: "Pueden necesitarse derechos de administrador: consulte el menú Acción."))),
        Err(e) => info(h, &e.to_string()),
    }
    load();
}

pub(super) fn format_volume(h: HWND) {
    let Some((v, c)) = target(h) else { return };
    if !still_there(h, &v) {
        return;
    }
    // Windows' own dialog: it shows what will be lost and asks again
    let code = unsafe { SHFormatDrive(h, (c as u8 - b'A') as u32, SHFMT_ID_DEFAULT, 0) };
    if code == SHFMT_ERROR || code == SHFMT_NOFORMAT {
        info(h, t!("Форматирование не выполнено (нужны права администратора?)", "Not formatted (administrator rights needed?)", tw: "未完成格式化 (是否需要系統管理員權限？)", uk: "Форматування не виконано (потрібні права адміністратора?)", es: "Sin formatear (¿se necesitan derechos de administrador?)"));
    }
    load();
}

pub(super) fn delete(h: HWND) {
    let Some((v, c)) = target(h) else { return };
    let what = tf!("Удалить раздел {c}: «{}» и все файлы на нём? Это не отменить.", "Delete partition {c}: '{}' and every file on it? This cannot be undone.", tw: "要刪除磁碟分割 {c}:「{}」及其上的所有檔案嗎？此操作無法復原。", uk: "Видалити розділ {c}: «{}» і всі файли на ньому? Цю дію не можна скасувати.", es: "¿Eliminar la partición {c}: «{}» y todos sus archivos? Esto no se puede deshacer.", v.label);
    if confirm(h, &what) && typed_letter(h, &what, c) && still_there(h, &v) {
        storage(h, format!("Remove-Partition -DriveLetter {c} -Confirm:$false"));
    }
}

/// "12,5" GB -> bytes.
pub fn gigabytes(s: &str) -> Option<u64> {
    let v: f64 = s.trim().replace(',', ".").parse().ok()?;
    (0.01..1e7).contains(&v).then_some((v * (1u64 << 30) as f64) as u64)
}

pub(super) fn resize(h: HWND) {
    let Some((v, c)) = target(h) else { return };
    let Some(s) = prompt(h, &tf!("Новый размер {c}: в гигабайтах", "New size of {c}: in gigabytes", tw: "{c}: 的新大小 (GB)", uk: "Новий розмір {c}: у гігабайтах", es: "Nuevo tamaño de {c}: en gigabytes"), "") else { return };
    let Some(bytes) = gigabytes(&s) else { return info(h, t!("Это не размер", "That is not a size", tw: "這不是有效的大小", uk: "Це не розмір", es: "Ese no es un tamaño")) };
    let what = tf!("Изменить размер {c}: на {s} ГБ?", "Resize {c}: to {s} GB?", tw: "要將 {c}: 調整大小為 {s} GB 嗎？", uk: "Змінити розмір {c}: на {s} ГБ?", es: "¿Cambiar {c}: a {s} GB?");
    if confirm(h, &what) && typed_letter(h, &what, c) && still_there(h, &v) {
        storage(h, format!("Resize-Partition -DriveLetter {c} -Size {bytes}"));
    }
}

/// A new NTFS volume in the free space of the selected disk; nothing existing is touched.
pub(super) fn create(h: HWND) {
    let row = selected(list_h());
    let Some(n) = HEADS.with_borrow(|v| v.iter().find(|d| Some(d.0) == row).map(|d| d.1)) else {
        return info(h, t!("Выберите строку диска", "Select a disk line", tw: "請選擇磁碟列", uk: "Виберіть рядок диска", es: "Seleccione una línea de disco"));
    };
    let Some(s) = prompt(h, t!("Размер в гигабайтах (пусто — всё свободное)", "Size in gigabytes (empty = all free space)", tw: "大小 (GB，留空代表使用全部可用空間)", uk: "Розмір у гігабайтах (порожньо — усе вільне)", es: "Tamaño en gigabytes (vacío = todo el espacio libre)"), "") else { return };
    let size = if s.trim().is_empty() {
        "-UseMaximumSize".to_string()
    } else {
        match gigabytes(&s) {
            Some(b) => format!("-Size {b}"),
            None => return info(h, t!("Это не размер", "That is not a size", tw: "這不是有效的大小", uk: "Це не розмір", es: "Ese no es un tamaño")),
        }
    };
    if confirm(h, &tf!("Создать новый том NTFS на диске {n}?", "Create a new NTFS volume on disk {n}?", tw: "要在磁碟 {n} 上建立新的 NTFS 磁碟區嗎？", uk: "Створити новий том NTFS на диску {n}?", es: "¿Crear un nuevo volumen NTFS en el disco {n}?")) {
        // only the partition made here is formatted
        storage(h, format!("New-Partition -DiskNumber {n} {size} -AssignDriveLetter | Format-Volume -FileSystem NTFS -Confirm:$false"));
    }
}

