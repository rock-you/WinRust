//! Launcher right-click menu, rename, recycle, and purge actions (split out of rs-launcher.rs).
use super::*;

// ---------------------------------------------------------------- right-click actions

// item 4 is "Add to Start" / "Remove from Start", item 5 "Pin to top of search" / "Unpin from search" (labels picked when drawing)
pub(super) fn menu_labels() -> [&'static str; 9] {
    [
        winrust_common::t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기"),
        winrust_common::t!("Запуск от имени администратора", "Run as administrator", ja: "管理者として実行", pt: "Executar como administrador", zh: "以管理员身份运行", es: "Ejecutar como administrador", de: "Als Administrator ausführen", fr: "Exécuter en tant qu’administrateur", tr: "Yönetici olarak çalıştır", tw: "以系統管理員身分執行", ko: "관리자 권한으로 실행"),
        winrust_common::t!("Показать в папке", "Show in folder", ja: "フォルダーで表示", pt: "Mostrar na pasta", zh: "在文件夹中显示", es: "Mostrar en la carpeta", de: "Im Ordner anzeigen", fr: "Afficher dans le dossier", tr: "Klasörde göster", tw: "在資料夾中顯示", ko: "폴더에서 보기"),
        winrust_common::t!("Копировать как путь", "Copy as path", ja: "パスとしてコピー", pt: "Copiar como caminho", zh: "复制文件地址", es: "Copiar como ruta", de: "Als Pfad kopieren", fr: "Copier en tant que chemin d’accès", tr: "Yol olarak kopyala", tw: "複製為路徑", ko: "경로로 복사"),
        winrust_common::t!("Добавить в Пуск", "Add to Start", ja: "スタートに追加", pt: "Adicionar ao Iniciar", zh: "添加到开始菜单", es: "Agregar a Inicio", de: "Zu Start hinzufügen", fr: "Ajouter à Démarrer", tr: "Başlat'a ekle", tw: "新增至開始功能表", ko: "시작 메뉴에 추가"),
        winrust_common::t!("Закрепить вверху поиска", "Pin to top of search", ja: "検索の先頭にピン留め", pt: "Fixar no topo da busca", zh: "在搜索中置顶", es: "Fijar al principio de la búsqueda", de: "In der Suche oben anheften", fr: "Épingler en haut de la recherche", tr: "Aramada en üste sabitle", tw: "在搜尋中置頂", ko: "검색 결과 맨 위에 고정"),
        winrust_common::t!("Переименовать", "Rename", ja: "名前の変更", pt: "Renomear", zh: "重命名", es: "Cambiar nombre", de: "Umbenennen", fr: "Renommer", tr: "Yeniden adlandır", tw: "重新命名", ko: "이름 바꾸기"),
        winrust_common::t!("В корзину", "Move to Recycle Bin", ja: "ごみ箱に移動", pt: "Mover para a Lixeira", zh: "移动到回收站", es: "Mover a la Papelera de reciclaje", de: "In den Papierkorb verschieben", fr: "Déplacer vers la Corbeille", tr: "Geri Dönüşüm Kutusu'na taşı", tw: "移至資源回收筒", ko: "휴지통으로 이동"),
        winrust_common::t!("Удалить навсегда и очистить реестр", "Delete forever + clean registry", ja: "完全に削除してレジストリを整理", pt: "Excluir para sempre e limpar o registro", zh: "永久删除并清理注册表", es: "Eliminar para siempre + limpiar el registro", de: "Endgültig löschen + Registrierung bereinigen", fr: "Supprimer définitivement et nettoyer le registre", tr: "Kalıcı sil + kayıt defterini temizle", tw: "永久刪除並清理登錄檔", ko: "영구 삭제 및 레지스트리 정리"),
    ]
}

/// topbar's Start list: one path per line (the same file topbar reads when its Start panel opens).
pub(super) fn start_file() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("topbar-start.txt")
}

pub(super) fn start_pins() -> Vec<String> {
    fs::read_to_string(start_file()).map(|s| s.lines().filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default()
}

pub(super) fn start_pinned(p: &str) -> bool {
    start_pins().iter().any(|x| x.eq_ignore_ascii_case(p))
}

pub(super) fn start_toggle(p: &str) {
    let mut v = start_pins();
    match v.iter().position(|x| x.eq_ignore_ascii_case(p)) {
        Some(i) => drop(v.remove(i)),
        None => v.push(p.to_string()),
    }
    let _ = fs::write(start_file(), v.join("\n"));
}
pub(super) const MENU_W: i32 = 270;
pub(super) const MENU_ITEM_H: i32 = 32;
pub(super) const MENU_PAD: i32 = 6;
pub(super) const DANGER: Rgb = (248, 113, 113);

pub(super) struct MenuSt {
    pub(super) len: usize,
    pub(super) items: Vec<usize>, // which of menu_labels() it offers, in order (an app has no file to rename, delete or show)
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) hot: usize,
    pub(super) path: String,
}

/// Modal box over the card; `busy` keeps the card from closing when it loses focus to the box.
pub(super) unsafe fn ask_box(h: HWND, text: &str, flags: u32) -> i32 {
    st(|s| s.busy = true);
    let r = MessageBoxW(h, wide(text).as_ptr(), wide("rs launcher").as_ptr(), flags | MB_TOPMOST | MB_SETFOREGROUND);
    st(|s| s.busy = false);
    r
}

/// Drive roots, system and profile folders are never touched from here.
pub(super) fn protected(p: &str) -> bool {
    let l = p.trim_end_matches('\\').to_lowercase();
    if !l.contains('\\') {
        return true; // "c:"
    }
    let var = |k: &str| std::env::var(k).ok().map(|v| v.trim_end_matches('\\').to_lowercase());
    let win = var("SystemRoot");
    if win.as_ref().is_some_and(|w| l == *w || l.starts_with(&format!("{w}\\"))) {
        return true;
    }
    let profile = var("USERPROFILE");
    let users = profile.as_ref().and_then(|p| p.rsplit_once('\\').map(|(d, _)| d.to_string()));
    // any user's profile, Public and Default included
    if users.as_ref().is_some_and(|u| l.rsplit_once('\\').is_some_and(|(d, _)| d == u.as_str())) {
        return true;
    }
    // the folders themselves, not what is in them
    const OWN: [&str; 13] = ["appdata", r"appdata\local", r"appdata\local\programs", r"appdata\locallow", r"appdata\roaming", "desktop", "documents", "downloads", "pictures", "music", "videos", "favorites", "onedrive"];
    let homes = [profile.clone(), var("OneDrive"), var("PUBLIC")];
    if homes.iter().flatten().any(|h| l.strip_prefix(h.as_str()).and_then(|r| r.strip_prefix('\\')).is_some_and(|r| OWN.contains(&r))) {
        return true;
    }
    if var("ProgramFiles").is_some_and(|p| l == format!("{p}\\windowsapps")) {
        return true;
    }
    ["ProgramFiles", "ProgramFiles(x86)", "ProgramData", "CommonProgramFiles", "CommonProgramFiles(x86)", "CommonProgramW6432", "OneDrive", "PUBLIC"].iter().filter_map(|k| var(k)).chain(profile).chain(users).any(|x| l == x)
}

// The menu is drawn inside the card (no system popup: that one is light-themed and its modal loop
// stalls the animation timers). x/y are client pixels of the click.
pub(super) fn menu_rect(s: &St, m: &MenuSt) -> (i32, i32, i32, i32) {
    let p = |v: i32| (v as f32 * s.scale).round() as i32;
    let (w, h) = (p(MENU_W), p(MENU_PAD) * 2 + m.len as i32 * p(MENU_ITEM_H));
    let l = m.x.min(p(W) - w - p(6)).max(p(6));
    let t = m.y.min(s.height.round() as i32 - h - p(6)).max(0);
    (l, t, l + w, t + h)
}

/// None = no menu open; Some(None) = click outside it; Some(Some(i)) = on item i.
pub(super) fn menu_hit(x: i32, y: i32) -> Option<Option<usize>> {
    st(|s| {
        let m = s.menu.as_ref()?;
        let (l, t, r, b) = menu_rect(s, m);
        let p = |v: i32| (v as f32 * s.scale).round() as i32;
        Some((x >= l && x < r && y >= t && y < b).then(|| (((y - t - p(MENU_PAD)) / p(MENU_ITEM_H)).max(0) as usize).min(m.len - 1)))
    })
}

pub(super) unsafe fn open_menu(h: HWND, row: usize, x: i32, y: i32) {
    st(|s| {
        if let Some(path) = s.results.get(row).cloned() {
            s.sel = row;
            let items: Vec<usize> = if s.run {
                (0..run::menu_len(&path)).collect()
            } else if winrust_common::apps::id_of(&path).is_some() {
                vec![0, 4, 5] // open, add to Start, pin in search
            } else {
                (0..menu_labels().len()).collect()
            };
            s.menu = Some(MenuSt { x, y, hot: 0, path, len: items.len(), items });
            s.th = target_height(s); // room for the menu even under a single result
        }
    });
    start_anim(h);
}

pub(super) unsafe fn close_menu(h: HWND) {
    st(|s| {
        if s.menu.take().is_some() {
            s.th = target_height(s);
        }
    });
    start_anim(h);
    InvalidateRect(h, null(), 0);
}

pub(super) unsafe fn run_menu(h: HWND, i: usize) {
    let Some((p, item)) = st(|s| s.menu.as_ref().and_then(|m| Some((m.path.clone(), *m.items.get(i)?)))) else { return };
    close_menu(h);
    if st(|s| s.run) {
        return run_selected(h, &p, item == 1);
    }
    match item {
        0 => open(h, false),
        1 => {
            hide(h);
            if quick::split(&p).is_none() {
                recent::remember(&p);
            }
            ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide(&p).as_ptr(), null(), null(), SW_SHOWNORMAL);
        }
        2 => open(h, true),
        3 => set_clip(&format!("\"{p}\"")), // quoted, as Explorer writes it (#847)
        4 => start_toggle(&p),
        5 => match winrust_common::search::toggle_pin(&p) {
            Ok(_) => {
                let pins = winrust_common::search::pins();
                st(|s| s.pins = pins);
                refresh(h); // re-rank now: the pinned row moves to the top (an unpinned one back to its place)
            }
            Err(e) => {
                ask_box(h, &winrust_common::tf!("Не удалось сохранить закрепление:\n{}", "Cannot save the pin:\n{}", ja: "ピン留めを保存できません:\n{}", pt: "Não foi possível salvar o item fixado:\n{}", zh: "无法保存固定项：\n{}", es: "No se puede guardar el anclaje:\n{}", de: "Anheften kann nicht gespeichert werden:\n{}", fr: "Impossible d’enregistrer l’épingle :\n{}", tr: "Sabitleme kaydedilemedi:\n{}", tw: "無法儲存釘選項目：\n{}", e), MB_OK | MB_ICONERROR);
            }
        },
        6 => begin_rename(h, &p),
        _ => remove(h, &p, i == 8),
    }
}

/// Rename happens in the input box itself: it shows the current name, Enter applies, Esc cancels.
pub(super) unsafe fn begin_rename(h: HWND, p: &str) {
    if protected(p) {
        ask_box(h, winrust_common::t!("Это защищённое системное расположение.", "This is a protected system location.", ja: "これは保護されたシステムの場所です。", pt: "Este é um local protegido do sistema.", zh: "这是受保护的系统位置。", es: "Esta es una ubicación protegida del sistema.", de: "Dies ist ein geschützter Systemspeicherort.", fr: "Cet emplacement système est protégé.", tr: "Burası korumalı bir sistem konumu.", tw: "這是受保護的系統位置。"), MB_OK | MB_ICONWARNING);
        return;
    }
    KillTimer(h, T_DEBOUNCE);
    st(|s| {
        let name = p.rsplit('\\').next().unwrap_or(p);
        s.saved = std::mem::replace(&mut s.text, name.encode_utf16().collect());
        s.rename = Some(p.to_string());
        s.pending_input = None;
        s.all = false;
        s.caret = true;
    });
    InvalidateRect(h, null(), 0);
}

pub(super) unsafe fn end_rename(h: HWND, renamed_to: Option<String>) {
    st(|s| {
        if let (Some(old), Some(new)) = (s.rename.take(), renamed_to) {
            if let Some(r) = s.results.iter_mut().find(|r| **r == old) {
                *r = new;
            }
        }
        s.text = std::mem::take(&mut s.saved);
        s.pending_input = None;
        s.all = false;
    });
    InvalidateRect(h, null(), 0);
}

pub(super) unsafe fn finish_rename(h: HWND) {
    let Some(old) = st(|s| s.rename.clone()) else { return };
    let new = st(|s| String::from_utf16_lossy(&s.text)).trim().to_string();
    let (dir, cur) = old.rsplit_once('\\').unwrap_or(("", &old));
    if new.is_empty() || new.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        ask_box(h, "A name cannot be empty or contain \\ / : * ? \" < > |", MB_OK | MB_ICONWARNING);
        return; // stay in rename mode so it can be fixed
    }
    let dst = format!("{dir}\\{new}");
    if new != cur {
        // fs::rename replaces an existing file without a word; a change of letter case names the same one
        let taken = new.to_lowercase() != cur.to_lowercase() && fs::symlink_metadata(&dst).is_ok();
        let renamed = if taken { Err(std::io::ErrorKind::AlreadyExists.into()) } else { fs::rename(&old, &dst) };
        if let Err(e) = renamed {
            ask_box(h, &format!("Cannot rename:\n{e}"), MB_OK | MB_ICONERROR);
            return;
        }
        recent::rename(&old, &dst);
    }
    end_rename(h, Some(dst));
}

pub(super) fn recycle(p: &str) -> Result<(), String> {
    let from: Vec<u16> = p.encode_utf16().chain([0, 0]).collect(); // double-NUL list
    let mut op: SHFILEOPSTRUCTW = unsafe { zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    // no FOF_NOCONFIRMATION: when an item is too big for the bin Windows asks before deleting it for good
    op.fFlags = (FOF_ALLOWUNDO | FOF_SILENT | FOF_NOERRORUI) as u16;
    let rc = unsafe { SHFileOperationW(&mut op) };
    let aborted = op.fAnyOperationsAborted;
    if rc != 0 || aborted != 0 { Err(winrust_common::tf!("Корзина не приняла файл (код {})", "Recycle Bin refused it (code {})", ja: "ごみ箱が受け付けませんでした (コード {})", pt: "A Lixeira recusou (código {})", zh: "回收站拒绝了该项目（代码 {}）", es: "La Papelera lo rechazó (código {})", de: "Der Papierkorb hat es abgelehnt (Code {})", fr: "La Corbeille l’a refusé (code {})", tr: "Geri Dönüşüm Kutusu reddetti (kod {})", tw: "資源回收筒拒絕了（代碼 {}）", rc)) } else { Ok(()) }
}

pub(super) fn note(text: &str, flags: u32) {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide("rs launcher").as_ptr(), flags | MB_TOPMOST | MB_SETFOREGROUND) };
}

/// Recycle Bin: reversible, no question asked. "Delete forever" opens the purge panel instead.
pub(super) unsafe fn remove(h: HWND, p: &str, purge: bool) {
    if protected(p) {
        ask_box(h, winrust_common::t!("Это защищённое системное расположение.", "This is a protected system location.", ja: "これは保護されたシステムの場所です。", pt: "Este é um local protegido do sistema.", zh: "这是受保护的系统位置。", es: "Esta es una ubicación protegida del sistema.", de: "Dies ist ein geschützter Systemspeicherort.", fr: "Cet emplacement système est protégé.", tr: "Burası korumalı bir sistem konumu.", tw: "這是受保護的系統位置。"), MB_OK | MB_ICONWARNING);
        return;
    }
    if purge {
        return begin_purge(h, p);
    }
    hide(h);
    recent::forget(p);
    let p = p.to_string();
    std::thread::spawn(move || {
        if let Err(e) = recycle(&p) {
            note(&format!("Cannot delete:\n{e}"), MB_OK | MB_ICONERROR);
        }
    });
}

// ---------------------------------------------------------------- delete forever
//
// Drawn inside the card, in three stages, never touching anything before the user has seen the list:
//   Scanning  count the files, find the registry entries (read-only, on a thread)
//   Confirm   show all of it; Cancel is the default button
//   Working   delete the files; only if every one is gone: back up the registry entries to a .reg, then remove them
//   Done      what happened, with the backup file one click away

pub(super) const WM_PURGE: u32 = WM_APP + 7; // lParam = Box<Purge> from a worker thread
pub(super) const PANEL_H: i32 = 300;
pub(super) const LIST_MAX: usize = 4;

pub(super) enum Purge {
    Scanning(String),
    Confirm { path: String, files: u64, bytes: u64, hits: Vec<regsweep::Hit>, hot: usize }, // hot: 0 Cancel, 1 Delete
    Working(String),
    Done { path: String, title: String, lines: Vec<String>, ok: bool, backup: Option<String>, hot: usize }, // hot: 0 Close, 1 Show backup
}

pub(super) fn post(h: isize, p: Purge) {
    unsafe { PostMessageW(h as HWND, WM_PURGE, 0, Box::into_raw(Box::new(p)) as isize) };
}

/// (files, bytes) under `p`; links are counted, never followed. Iterative to avoid stack overflow on deep paths.
pub(super) fn measure(p: &std::path::Path) -> (u64, u64) {
    use std::os::windows::fs::MetadataExt;
    let mut stack = vec![p.to_path_buf()];
    let (mut files, mut bytes) = (0u64, 0u64);
    while let Some(cur) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&cur) else { continue };
        if m.file_attributes() & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != FILE_ATTRIBUTE_DIRECTORY {
            files = files.saturating_add(1);
            bytes = bytes.saturating_add(m.len());
            continue;
        }
        if let Ok(rd) = fs::read_dir(&cur) {
            for e in rd.flatten() {
                stack.push(e.path());
            }
        }
    }
    (files, bytes)
}

/// Deletes `p` bottom-up, carrying on past failures. Read-only files are unlocked first; junctions and
/// symlinks are removed as links (what they point to is never touched). Iterative to avoid stack overflow.
pub(super) fn wipe(p: &std::path::Path, failed: &mut Vec<String>) {
    use std::os::windows::fs::MetadataExt;
    let mut stack: Vec<(std::path::PathBuf, bool)> = vec![(p.to_path_buf(), false)];
    while let Some((cur, visited)) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&cur) else { continue }; // already gone
        let attrs = m.file_attributes();
        let (dir, link) = (attrs & FILE_ATTRIBUTE_DIRECTORY != 0, attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0);
        if dir && !link && !visited {
            stack.push((cur.clone(), true));
            if let Ok(rd) = fs::read_dir(&cur) {
                for e in rd.flatten() {
                    stack.push((e.path(), false));
                }
            }
            continue;
        }
        if !link && m.permissions().readonly() {
            let mut perm = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)] // Windows only: no Unix mode bits to widen
            perm.set_readonly(false);
            let _ = fs::set_permissions(&cur, perm);
        }
        let res = if dir && !link {
            fs::remove_dir(&cur)
        } else if dir {
            fs::remove_dir(&cur)
        } else {
            fs::remove_file(&cur)
        };
        if let Err(e) = res {
            // Only report leaves (or non-empty dirs if children were already gone) so errors are not duplicated.
            if !visited || failed.is_empty() {
                failed.push(format!("{}  ({})", cur.display(), e.kind()));
            }
        }
    }
}

pub(super) fn size_text(b: u64) -> String {
    #[allow(clippy::match_overlapping_arm)] // first match wins
    let (v, u) = match b {
        0..1024 => return format!("{b} B"),
        ..1_048_576 => (b as f64 / 1024.0, "KB"),
        ..1_073_741_824 => (b as f64 / 1_048_576.0, "MB"),
        _ => (b as f64 / 1_073_741_824.0, "GB"),
    };
    format!("{v:.1} {u}")
}

/// "3 файла", "3 files", "3 ファイル", "3 arquivos", "3 个文件": Russian needs three forms, the others one.
pub(super) fn count_text(n: usize, ru: (&str, &str, &str), en: &str, ja: &str, pt: &str, zh: &str) -> String {
    match winrust_common::lang!() {
        winrust_common::Lang::Ru => format!("{n} {}", match (n % 10, n % 100) {
            (1, x) if x != 11 => ru.0,
            (2..=4, x) if !(12..=14).contains(&x) => ru.1,
            _ => ru.2,
        }),
        winrust_common::Lang::Uk => {
            let forms = match en {
                "file" => ("файл", "файли", "файлів"),
                "item" => ("елемент", "елементи", "елементів"),
                "registry entry" => ("запис", "записи", "записів"),
                _ => ("результат", "результати", "результатів"),
            };
            format!("{n} {}", match (n % 10, n % 100) {
                (1, x) if x != 11 => forms.0,
                (2..=4, x) if !(12..=14).contains(&x) => forms.1,
                _ => forms.2,
            })
        }
        winrust_common::Lang::Es => format!("{n} {}", match (en, n == 1) {
            ("file", true) => "archivo",
            ("file", false) => "archivos",
            ("item", true) => "elemento",
            ("item", false) => "elementos",
            ("registry entry", true) => "entrada del registro",
            ("registry entry", false) => "entradas del registro",
            (_, true) => "resultado",
            _ => "resultados",
        }),
        winrust_common::Lang::De => format!("{n} {}", match (en, n == 1) {
            ("file", true) => "Datei",
            ("file", false) => "Dateien",
            ("item", true) => "Element",
            ("item", false) => "Elemente",
            ("registry entry", true) => "Registrierungseintrag",
            ("registry entry", false) => "Registrierungseinträge",
            (_, true) => "Ergebnis",
            _ => "Ergebnisse",
        }),
        winrust_common::Lang::Fr => format!("{n} {}", match (en, n == 1) {
            ("file", true) => "fichier",
            ("file", false) => "fichiers",
            ("item", true) => "élément",
            ("item", false) => "éléments",
            ("registry entry", true) => "entrée du registre",
            ("registry entry", false) => "entrées du registre",
            (_, true) => "résultat",
            _ => "résultats",
        }),
        winrust_common::Lang::Tr => format!("{n} {}", match (en, n == 1) {
            ("file", true) => "dosya",
            ("file", false) => "dosya",
            ("item", true) => "öğe",
            ("item", false) => "öğe",
            ("registry entry", true) => "kayıt defteri girdisi",
            ("registry entry", false) => "kayıt defteri girdisi",
            (_, true) => "sonuç",
            _ => "sonuç",
        }),
        winrust_common::Lang::ZhTw => format!("{n} {}", match (en, n == 1) {
            ("file", true) => "個檔案",
            ("file", false) => "個檔案",
            ("item", true) => "個項目",
            ("item", false) => "個項目",
            ("registry entry", true) => "個登錄檔項目",
            ("registry entry", false) => "個登錄檔項目",
            (_, true) => "筆結果",
            _ => "筆結果",
        }),
        winrust_common::Lang::Ko => format!("{n}{}", match en {
            "file" => "개 파일",
            "item" => "개 항목",
            "registry entry" => "개 레지스트리 항목",
            _ => "개 결과",
        }),
        winrust_common::Lang::Ja => format!("{n} {ja}"),
        winrust_common::Lang::Pt => format!("{n} {pt}"),
        winrust_common::Lang::Zh => format!("{n} {zh}"),
        winrust_common::Lang::Ar => format!("{n} {}", match (en, n == 1) {
            ("file", true) => "ملف",
            ("file", false) => "ملفات",
            ("item", true) => "عنصر",
            ("item", false) => "عناصر",
            ("registry entry", true) => "إدخال تسجيل",
            ("registry entry", false) => "إدخالات تسجيل",
            (_, true) => "نتيجة",
            _ => "نتائج",
        }),
        winrust_common::Lang::Pl => {
            let forms = match en {
                "file" => ("plik", "pliki", "plików"),
                "item" => ("element", "elementy", "elementów"),
                "registry entry" => ("wpis rejestru", "wpisy rejestru", "wpisów rejestru"),
                _ => ("wynik", "wyniki", "wyników"),
            };
            format!("{n} {}", match (n, n % 10, n % 100) {
                (1, _, _) => forms.0,
                (_, 2..=4, x) if !(12..=14).contains(&x) => forms.1,
                _ => forms.2,
            })
        }
        winrust_common::Lang::En | winrust_common::Lang::Cs => format!("{n} {en}{}", if n == 1 { "" } else { "s" }),
    }
}

pub(super) fn files_text(n: usize) -> String {
    count_text(n, ("файл", "файла", "файлов"), "file", "ファイル", "arquivo", "个文件")
}

pub(super) fn items_text(n: usize) -> String {
    count_text(n, ("элемент", "элемента", "элементов"), "item", "項目", "item", "个项目")
}

pub(super) fn entries_text(n: usize) -> String {
    count_text(n, ("запись", "записи", "записей"), "registry entry", "エントリ", "entrada", "个注册表项")
}

pub(super) fn results_text(n: usize) -> String {
    count_text(n, ("результат", "результата", "результатов"), "result", "件", "resultado", "个结果")
}

/// %LOCALAPPDATA%\rs-search\registry-backups\2026-11-15 10-42-07  name.reg
pub(super) fn backup_path(p: &str) -> std::path::PathBuf {
    let mut t = unsafe { zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    let t: windows_sys::Win32::Foundation::SYSTEMTIME = t;
    let name: String = p.rsplit('\\').next().unwrap_or("item").chars().map(|c| if c.is_alphanumeric() || " .-_".contains(c) { c } else { '_' }).take(60).collect();
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| std::env::temp_dir().display().to_string());
    std::path::Path::new(&base)
        .join(r"rs-search\registry-backups")
        .join(format!("{:04}-{:02}-{:02} {:02}-{:02}-{:02}  {name}.reg", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond))
}

pub(super) unsafe fn set_purge(h: HWND, p: Option<Purge>) {
    st(|s| {
        s.menu = None;
        s.purge = p;
        s.th = target_height(s);
    });
    start_anim(h);
    InvalidateRect(h, null(), 0);
}

pub(super) unsafe fn begin_purge(h: HWND, p: &str) {
    set_purge(h, Some(Purge::Scanning(p.into())));
    let (hw, path) = (h as isize, p.to_string());
    std::thread::spawn(move || {
        let (files, bytes) = measure(std::path::Path::new(&path));
        let hits = regsweep::scan(&path);
        post(hw, Purge::Confirm { path, files, bytes, hits, hot: 0 });
    });
}

pub(super) unsafe fn run_purge(h: HWND) {
    let Some((path, hits)) = st(|s| match s.purge.take() {
        Some(Purge::Confirm { path, hits, .. }) => Some((path, hits)),
        other => {
            s.purge = other;
            None
        }
    }) else {
        return;
    };
    set_purge(h, Some(Purge::Working(path.clone())));
    let hw = h as isize;
    std::thread::spawn(move || {
        let (files, bytes) = measure(std::path::Path::new(&path));
        let mut failed = Vec::new();
        wipe(std::path::Path::new(&path), &mut failed);
        let done = |title: &str, lines: Vec<String>, ok: bool, backup: Option<String>| Purge::Done { path: path.clone(), title: title.into(), lines, ok, backup, hot: 0 };
        if !failed.is_empty() {
            let mut lines = vec![winrust_common::tf!("{} не удалось удалить (используется или нет доступа):", "{} could not be removed (in use or access denied):", ja: "{} を削除できませんでした（使用中またはアクセス拒否）:", pt: "{} não puderam ser removidos (em uso ou acesso negado):", zh: "{} 无法删除（正在使用或拒绝访问）：", es: "No se pudieron quitar {} (en uso o acceso denegado):", de: "Nicht entfernbar: {} (in Verwendung oder Zugriff verweigert):", fr: "{} n’a pas pu être supprimé (utilisé ou accès refusé) :", tr: "{} kaldırılamadı (kullanımda veya erişim reddedildi):", tw: "無法移除 {}（使用中或存取被拒）：", items_text(failed.len()))];
            lines.extend(failed.iter().take(3).cloned());
            if failed.len() > 3 {
                lines.push(winrust_common::tf!("… и ещё {}", "... and {} more", ja: "…ほか {} 件", pt: "... e mais {}", zh: "……另有 {} 项", es: "... y {} más", de: "… und {} weitere", fr: "… et {} de plus", tr: "... ve {} tane daha", tw: "……另有 {} 項", failed.len() - 3));
            }
            lines.push(winrust_common::t!("Реестр не тронут. Закройте использующую их программу и попробуйте снова.", "The registry was not touched. Close the program using them and try again.", ja: "レジストリは変更していません。使用中のプログラムを閉じて、もう一度お試しください。", pt: "O registro não foi alterado. Feche o programa que os usa e tente de novo.", zh: "未改动注册表。请关闭正在使用它们的程序后重试。", es: "No se tocó el registro. Cierra el programa que los usa y vuelve a intentarlo.", de: "Die Registrierung wurde nicht angetastet. Schließen Sie das Programm, das sie verwendet, und versuchen Sie es erneut.", fr: "Le registre n’a pas été modifié. Fermez le programme qui les utilise, puis réessayez.", tr: "Kayıt defterine dokunulmadı. Bunları kullanan programı kapatıp tekrar dene.", tw: "登錄檔未被更動。請關閉正在使用它們的程式後再試一次。").into());
            return post(hw, done(winrust_common::t!("Часть файлов осталась", "Some files are still there", ja: "一部のファイルが残っています", pt: "Alguns arquivos ainda estão lá", zh: "仍有部分文件未删除", es: "Algunos archivos siguen ahí", de: "Einige Dateien sind noch vorhanden", fr: "Certains fichiers sont toujours présents", tr: "Bazı dosyalar hâlâ duruyor", tw: "仍有部分檔案存在"), lines, false, None));
        }
        let mut lines = vec![winrust_common::tf!("{} удалено ({})", "{} removed ({})", ja: "{} 削除しました ({})", pt: "{} removidos ({})", zh: "已删除 {}（{}）", es: "Eliminación completa: {} ({})", de: "{} entfernt ({})", fr: "{} supprimé ({})", tr: "{} kaldırıldı ({})", tw: "已移除 {}（{}）", files_text(files as usize), size_text(bytes))];
        if hits.is_empty() {
            lines.push(winrust_common::t!("В реестре нет записей, указывающих на него.", "No registry entries pointed to it.", ja: "これを指すレジストリ エントリはありません。", pt: "Nenhuma entrada do registro apontava para ele.", zh: "没有指向它的注册表项。", es: "Ninguna entrada del registro apuntaba a él.", de: "Keine Registrierungseinträge verwiesen darauf.", fr: "Aucune entrée du registre ne pointait vers cet élément.", tr: "Buna işaret eden kayıt defteri girdisi yok.", tw: "沒有指向它的登錄項目。").into());
            return post(hw, done(winrust_common::t!("Удалено", "Deleted", ja: "削除しました", pt: "Excluído", zh: "已删除", es: "Eliminado", de: "Gelöscht", fr: "Supprimé", tr: "Silinme tarihi", tw: "已刪除"), lines, true, None));
        }
        let bak = backup_path(&path);
        if let Err(e) = regsweep::backup(&hits, &bak) {
            lines.push(winrust_common::tf!("Реестр не тронут: не удалось записать копию ({}).", "Registry left as is: the backup could not be written ({}).", ja: "レジストリはそのままです: バックアップを書き込めませんでした ({}).", pt: "Registro mantido: não foi possível gravar o backup ({}).", zh: "注册表未改动：备份写入失败（{}）。", es: "El registro se dejó como estaba: no se pudo escribir la copia de seguridad ({}).", de: "Registrierung unverändert: Die Sicherung konnte nicht geschrieben werden ({}).", fr: "Registre inchangé : impossible d’écrire la sauvegarde ({}).", tr: "Kayıt defteri olduğu gibi bırakıldı: yedek yazılamadı ({}).", tw: "登錄檔未更動：無法寫入備份（{}）。", e));
            return post(hw, done(winrust_common::t!("Удалено, реестр сохранён", "Deleted, registry kept", ja: "削除しました（レジストリは保持）", pt: "Excluído, registro mantido", zh: "已删除，注册表保留", es: "Eliminado; registro conservado", de: "Gelöscht, Registrierung beibehalten", fr: "Supprimé, registre conservé", tr: "Silindi, kayıt defteri korundu", tw: "已刪除，保留登錄檔"), lines, false, None));
        }
        let r = regsweep::delete(&hits);
        lines.push(winrust_common::tf!("Удалено: {}", "{} removed", ja: "{} 削除", pt: "{} removidas", zh: "已删除 {}", es: "Eliminación completa: {}", de: "{} entfernt", fr: "{} supprimé", tr: "{} kaldırıldı", tw: "已移除 {}", entries_text(r.removed)));
        if r.denied > 0 {
            lines.push(winrust_common::tf!("{} требуют прав администратора и оставлены как есть", "{} need administrator rights and were left in place", ja: "{} は管理者権限が必要なため残しました", pt: "{} exigem direitos de administrador e foram mantidas", zh: "{} 需要管理员权限，已保留", es: "{} necesitan permisos de administrador y se dejaron en su lugar", de: "Für {} sind Administratorrechte erforderlich, sie blieben unverändert", fr: "{} nécessitent des droits administrateur et n’ont pas été supprimés", tr: "{} için yönetici izni gerekiyor; oldukları yerde bırakıldılar", tw: "{} 需要系統管理員權限，已保留於原處", entries_text(r.denied)));
        }
        post(hw, done(winrust_common::t!("Удалено", "Deleted", ja: "削除しました", pt: "Excluído", zh: "已删除", es: "Eliminado", de: "Gelöscht", fr: "Supprimé", tr: "Silinme tarihi", tw: "已刪除"), lines, r.denied == 0, Some(bak.display().to_string())));
    });
}

/// Enter / click on the panel's button `i`.
pub(super) unsafe fn purge_press(h: HWND, i: usize) {
    let action = st(|s| match &s.purge {
        Some(Purge::Confirm { .. }) => Some(if i == 1 { 1 } else { 0 }),
        Some(Purge::Done { backup, .. }) => Some(if i == 1 && backup.is_some() { 2 } else { 3 }),
        _ => None,
    });
    match action {
        Some(1) => run_purge(h),
        Some(2) => {
            let b = st(|s| match &s.purge {
                Some(Purge::Done { backup, .. }) => backup.clone(),
                _ => None,
            });
            if let Some(b) = b {
                hide(h);
                winrust_common::reveal(&b);
            }
        }
        Some(_) => close_purge(h),
        None => {}
    }
}

/// Closes the panel; a path that is gone also leaves the result list.
pub(super) unsafe fn close_purge(h: HWND) {
    st(|s| {
        if let Some(Purge::Done { path, .. }) = &s.purge {
            if fs::symlink_metadata(path).is_err() {
                let p = path.clone();
                s.results.retain(|r| *r != p);
                s.sel = s.sel.min(s.results.len().saturating_sub(1));
                s.top = s.top.min(s.sel);
            }
        }
    });
    set_purge(h, None);
}

/// Button rectangles of the panel (client px): [left one, right one]; the right one may be absent.
pub(super) fn purge_buttons(s: &St) -> Vec<(i32, i32, i32, i32)> {
    let p = |v: i32| (v as f32 * s.scale).round() as i32;
    let (w, bottom) = (p(W), p(INPUT_H + PAD + PANEL_H));
    let (bw, bh) = (p(150), p(36));
    let (t, b) = (bottom - p(20) - bh, bottom - p(20));
    let right = (w - p(22) - bw, t, w - p(22), b);
    let left = (right.0 - p(10) - p(110), t, right.0 - p(10), b);
    match &s.purge {
        Some(Purge::Confirm { .. }) => vec![left, right],
        Some(Purge::Done { backup: Some(_), .. }) => vec![left, right],
        Some(Purge::Done { .. }) => vec![(w - p(22) - p(110), t, w - p(22), b)],
        _ => vec![],
    }
}

pub(super) fn purge_hit(x: i32, y: i32) -> Option<usize> {
    st(|s| purge_buttons(s).iter().position(|&(l, t, r, b)| x >= l && x < r && y >= t && y < b))
}

// ---------------------------------------------------------------- drawing

pub(super) struct View {
    pub(super) scale: f32,
    pub(super) fonts: [isize; 5],
    pub(super) text: Vec<u16>,
    pub(super) rows: Vec<(String, String, isize, String)>, // title, subtitle, icon, glyph (instant rows)
    pub(super) total: usize,
    pub(super) sel_f: f32,
    pub(super) caret: bool,
    pub(super) all: bool,
    pub(super) renaming: bool,
    pub(super) menu: Option<(i32, i32, usize, usize)>, // left, top, hot item, number of actions
    pub(super) menu_items: Vec<usize>, // the actions, as indexes into menu_labels()
    pub(super) menu_pinned: bool, // the menu's file is already in Start: item 3 reads "Remove from Start"
    pub(super) menu_search_pinned: bool, // the menu's file is pinned in search: item 4 reads "Unpin from search"
    pub(super) purge: Option<PView>,
    pub(super) run: bool,
    pub(super) recent: bool, // rows are the search history (empty query)
}

/// What the purge panel shows, snapshotted for one paint.
pub(super) struct PView {
    pub(super) glyph: (&'static str, Rgb),
    pub(super) title: (String, Rgb),
    pub(super) path: String,
    pub(super) lines: Vec<(String, Rgb, bool)>, // text, colour, small
    pub(super) note: String,
    pub(super) buttons: Vec<((i32, i32, i32, i32), &'static str, bool, bool)>, // rect, label, danger, hot
}

pub(super) fn purge_view(s: &St) -> Option<PView> {
    let rects = purge_buttons(s);
    let btn = |labels: &[(&'static str, bool)], hot: usize| rects.iter().zip(labels).enumerate().map(|(i, (r, (l, d)))| (*r, *l, *d, i == hot)).collect::<Vec<_>>();
    Some(match s.purge.as_ref()? {
        Purge::Scanning(path) => PView {
            glyph: ("\u{E721}", c_dim()),
            title: (winrust_common::t!("Проверяю, что будет удалено…", "Checking what will be removed\u{2026}", ja: "削除される内容を確認しています…", pt: "Verificando o que será removido…", zh: "正在检查要删除的内容…", es: "Comprobando qué se eliminará\u{2026}", de: "Es wird geprüft, was entfernt wird …", fr: "Vérification des éléments à supprimer…", tr: "Nelerin kaldırılacağı kontrol ediliyor…", tw: "正在檢查將移除的項目…").into(), c_text()),
            path: path.clone(),
            lines: vec![(winrust_common::t!("Считаю файлы и ищу записи в реестре. Пока ничего не удалено.", "Counting files and searching the registry. Nothing is deleted yet.", ja: "ファイルを数え、レジストリを検索しています。まだ何も削除していません。", pt: "Contando arquivos e procurando no registro. Nada foi excluído ainda.", zh: "正在统计文件并搜索注册表，尚未删除任何内容。", es: "Contando archivos y buscando en el registro. Todavía no se elimina nada.", de: "Dateien werden gezählt und die Registrierung wird durchsucht. Noch wird nichts gelöscht.", fr: "Comptage des fichiers et recherche dans le registre. Rien n’a encore été supprimé.", tr: "Dosyalar sayılıyor, kayıt defteri aranıyor. Henüz hiçbir şey silinmedi.", tw: "正在統計檔案並搜尋登錄檔，尚未刪除任何項目。").into(), c_dim(), false)],
            note: String::new(),
            buttons: vec![],
        },
        Purge::Working(path) => PView {
            glyph: ("\u{E74D}", DANGER),
            title: (winrust_common::t!("Удаляю…", "Deleting\u{2026}", ja: "削除しています…", pt: "Excluindo…", zh: "正在删除…", es: "Eliminando\u{2026}", de: "Wird gelöscht …", fr: "Suppression…", tr: "Siliniyor…", tw: "正在刪除…").into(), c_text()),
            path: path.clone(),
            lines: vec![(purge_working_hint(winrust_common::shortcuts::get(winrust_common::shortcuts::Action::SearchOpen), winrust_common::shortcuts::get(winrust_common::shortcuts::Action::SearchWinS)), c_dim(), false)],
            note: String::new(),
            buttons: vec![],
        },
        Purge::Confirm { path, files, bytes, hits, hot } => {
            let mut lines = vec![(format!("{}  \u{00B7}  {}", files_text(*files as usize), size_text(*bytes)), c_text(), false)];
            if hits.is_empty() {
                lines.push((winrust_common::t!("В реестре нет записей, указывающих на него.", "No registry entries point to it.", ja: "これを指すレジストリ エントリはありません。", pt: "Nenhuma entrada do registro aponta para ele.", zh: "没有指向它的注册表项。", es: "Ninguna entrada del registro apunta a él.", de: "Keine Registrierungseinträge verweisen darauf.", fr: "Aucune entrée du registre ne pointe vers cet élément.", tr: "Buna işaret eden kayıt defteri girdisi yok.", tw: "沒有指向它的登錄項目。").into(), c_dim(), false));
            } else {
                lines.push((winrust_common::tf!("{} указывают на него и будут удалены:", "{} point to it and will be removed:", ja: "{} がこれを指しており、削除されます:", pt: "{} apontam para ele e serão removidas:", zh: "{} 指向它，将被删除：", es: "{} apuntan a él y se eliminarán:", de: "{} verweisen darauf und werden entfernt:", fr: "{} éléments du registre y font référence et seront supprimés :", tr: "{} girdi buna işaret ediyor ve kaldırılacak:", tw: "{} 個項目指向它，將會被移除：", entries_text(hits.len())), c_dim(), false));
                lines.extend(hits.iter().take(LIST_MAX).map(|h| (h.describe(), c_faint(), true)));
                if hits.len() > LIST_MAX {
                    lines.push((winrust_common::tf!("+ ещё {}", "+ {} more", ja: "ほか {} 件", pt: "+ {} mais", zh: "另有 {} 项", es: "+ {} más", de: "+ {} weitere", fr: "+ {} de plus", tr: "+ {} tane daha", tw: "另有 {} 項", hits.len() - LIST_MAX), c_faint(), true));
                }
            }
            PView {
                glyph: ("\u{E74D}", DANGER),
                title: (winrust_common::t!("Удалить навсегда?", "Delete forever?", ja: "完全に削除しますか?", pt: "Excluir para sempre?", zh: "永久删除？", es: "¿Eliminar para siempre?", de: "Endgültig löschen?", fr: "Supprimer définitivement ?", tr: "Kalıcı olarak silinsin mi?", tw: "永久刪除？").into(), DANGER),
                path: path.clone(),
                lines,
                note: if hits.is_empty() {
                    winrust_common::t!("Файлы минуют корзину, восстановить их будет нельзя.", "Files skip the Recycle Bin and cannot be restored.", ja: "ファイルはごみ箱を経由せず、復元できません。", pt: "Os arquivos não vão para a Lixeira e não podem ser restaurados.", zh: "文件不会进入回收站，且无法恢复。", es: "Los archivos no pasan por la Papelera y no se pueden restaurar.", de: "Dateien umgehen den Papierkorb und können nicht wiederhergestellt werden.", fr: "Les fichiers ne passent pas par la Corbeille et ne peuvent pas être restaurés.", tr: "Dosyalar Geri Dönüşüm Kutusu'na uğramaz; geri getirilemez.", tw: "檔案將略過資源回收筒且無法還原。").into()
                } else {
                    winrust_common::t!("Файлы минуют корзину. Записи реестра сначала сохраняются в резервную копию .reg.", "Files skip the Recycle Bin. Registry entries are saved to a .reg backup first.", ja: "ファイルはごみ箱を経由しません。レジストリ エントリは先に .reg バックアップへ保存されます。", pt: "Os arquivos não vão para a Lixeira. As entradas do registro são salvas antes em um backup .reg.", zh: "文件不会进入回收站。注册表项会先保存为 .reg 备份。", es: "Los archivos no pasan por la Papelera. Antes, las entradas del registro se guardan en una copia .reg.", de: "Dateien umgehen den Papierkorb. Registrierungseinträge werden zuvor in einer .reg-Sicherung gespeichert.", fr: "Les fichiers ne passent pas par la Corbeille. Les entrées du registre sont d’abord enregistrées dans une sauvegarde .reg.", tr: "Dosyalar Geri Dönüşüm Kutusu'na uğramaz. Önce kayıt defteri girdileri .reg dosyasına yedeklenir.", tw: "檔案將略過資源回收筒。登錄項目會先儲存為 .reg 備份。").into()
                },
                buttons: btn(&[
                    (winrust_common::t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消"), false),
                    (winrust_common::t!("Удалить навсегда", "Delete forever", ja: "完全に削除", pt: "Excluir para sempre", zh: "永久删除", es: "Eliminar para siempre", de: "Endgültig löschen", fr: "Supprimer définitivement", tr: "Kalıcı sil", tw: "永久刪除"), true),
                ], *hot),
            }
        }
        Purge::Done { path, title, lines, ok, backup, hot } => PView {
            glyph: if *ok { ("\u{E73E}", c_accent()) } else { ("\u{E7BA}", DANGER) },
            title: (title.clone(), if *ok { c_text() } else { DANGER }),
            path: path.clone(),
            lines: lines.iter().enumerate().map(|(i, l)| (l.clone(), if i == 0 { c_text() } else { c_dim() }, false)).collect(),
            note: backup.as_ref().map_or(String::new(), |b| winrust_common::tf!("Копия (двойной щелчок — восстановить): {}", "Backup (double-click to restore): {}", ja: "バックアップ（ダブルクリックで復元）: {}", pt: "Backup (clique duplo para restaurar): {}", zh: "备份（双击可还原）：{}", es: "Copia de seguridad (doble clic para restaurar): {}", de: "Sicherung (Doppelklick zum Wiederherstellen): {}", fr: "Sauvegarde (double-cliquez pour restaurer) : {}", tr: "Yedek (geri yüklemek için çift tıkla): {}", tw: "備份（按兩下即可還原）：{}", b)),
            buttons: if backup.is_some() {
                btn(&[
                    (winrust_common::t!("Закрыть", "Close", ja: "閉じる", pt: "Fechar", zh: "关闭", es: "Cerrar", de: "Schließen", fr: "Fermer", tr: "Kapat", tw: "關閉"), false),
                    (winrust_common::t!("Показать копию", "Show backup", ja: "バックアップを表示", pt: "Mostrar backup", zh: "显示备份", es: "Mostrar copia", de: "Sicherung anzeigen", fr: "Afficher la sauvegarde", tr: "Yedeği göster", tw: "顯示備份"), false),
                ], *hot)
            } else {
                btn(&[(winrust_common::t!("Закрыть", "Close", ja: "閉じる", pt: "Fechar", zh: "关闭", es: "Cerrar", de: "Schließen", fr: "Fermer", tr: "Kapat", tw: "關閉"), false)], 0)
            },
        },
    })
}

pub(super) unsafe fn draw_purge(dc: HDC, w: i32, v: &View, pv: &PView) {
    let s = v.scale;
    let p = |x: i32| (x as f32 * s).round() as i32;
    let top = p(INPUT_H + PAD);
    let mut g: *mut GpGraphics = null_mut();
    GdipCreateFromHDC(dc, &mut g);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    for ((l, t, r, b), _, danger, hot) in &pv.buttons {
        let (rad, l, t, bw, bh) = (8.0 * s, *l as f32, *t as f32, (*r - *l) as f32, (*b - *t) as f32);
        if *danger {
            // the destructive button stays an outline until it is the chosen one
            round_rect(g, l, t, bw, bh, rad, DANGER);
            if !*hot {
                round_rect(g, l + 1.5 * s, t + 1.5 * s, bw - 3.0 * s, bh - 3.0 * s, rad - 1.5 * s, c_bg());
            }
        } else {
            round_rect(g, l, t, bw, bh, rad, if *hot { c_menu_hot() } else { c_menu_bg() });
        }
    }
    GdipDeleteGraphics(g);
    let left = p(58);
    text(dc, v.fonts[F_ICON], pv.glyph.1, RECT { left: p(22), top: top + p(12), right: p(52), bottom: top + p(40) }, pv.glyph.0, DT_SINGLELINE | DT_VCENTER);
    text(dc, v.fonts[F_NAME], pv.title.1, RECT { left, top: top + p(12), right: w - p(22), bottom: top + p(40) }, &pv.title.0, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    text(dc, v.fonts[F_PATH], c_dim(), RECT { left, top: top + p(40), right: w - p(22), bottom: top + p(60) }, &pv.path, DT_SINGLELINE | DT_PATH_ELLIPSIS);
    let mut y = top + p(74);
    for (line, c, small) in &pv.lines {
        let hgt = p(if *small { 18 } else { 22 });
        let (font, indent) = if *small { (v.fonts[F_HINT], p(12)) } else { (v.fonts[F_PATH], 0) };
        text(dc, font, *c, RECT { left: left + indent, top: y, right: w - p(22), bottom: y + hgt }, line, DT_SINGLELINE | DT_VCENTER | DT_PATH_ELLIPSIS);
        y += hgt;
    }
    let bottom = top + p(PANEL_H);
    if !pv.note.is_empty() {
        text(dc, v.fonts[F_HINT], c_faint(), RECT { left: p(22), top: bottom - p(20 + 36 + 30), right: w - p(22), bottom: bottom - p(20 + 36 + 8) }, &pv.note, DT_SINGLELINE | DT_VCENTER | DT_PATH_ELLIPSIS);
    }
    for ((l, t, r, b), label, danger, hot) in &pv.buttons {
        let c = if *danger && *hot { (20, 20, 24) } else if *danger { DANGER } else { c_text() };
        text(dc, v.fonts[F_PATH], c, RECT { left: *l, top: *t, right: *r, bottom: *b }, label, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
}
