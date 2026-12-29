use super::*;

/// Queues the menu header's back button (and Esc) action for the next `menu(...)` so it renders on the first frame.
pub(in crate::fly) fn menu_back(act: impl FnOnce() + 'static) { MBACK_NEXT.set(Some(Box::new(act))); }

pub(in crate::fly) fn run_menu_back() {
    let back = MBACK.take();
    MPICK.take(); MCLOSE.take(); MHEAD_ACT.take();
    close();
    if let Some(back) = back { back(); }
}

pub(in crate::fly) fn menu_back_rect(w: i32) -> RECT {
    if crate::mac() { r(w - 42, 10, w - 12, 40) } else { r(w - 46, 13, w - 14, 45) }
}

pub(in crate::fly) unsafe fn app_menu(hw: HWND, i: usize, x: i32, y: i32) {
    if let Some(&ai) = filtered().get(i) {
        app_menu_of(hw, ai, x, y);
    }
}

/// Validates a path before allowing elevated `runas` from topbar: only paths that topbar itself discovered in the
/// Start menu catalog are eligible. A user-writable pin list (`topbar-start.txt`) is never trusted for elevation,
/// so a tampered pin cannot launch an arbitrary planted executable with the bar's high token.
pub(in crate::fly) fn safe_admin_target(path: &str) -> Option<(Vec<u16>, String)> {
    admin_target_in(&lock_apps(), path)
}

/// The menu's existing exact path whitelist, excluding entries added only by pinned search.
fn admin_target_in(apps: &[AppEntry], path: &str) -> Option<(Vec<u16>, String)> {
    if apps.iter().any(|a| a.admin_eligible() && a.path_str.eq_ignore_ascii_case(path)) {
        return Some((wide(path), path.to_string()));
    }
    None
}

#[test]
fn search_only_pins_do_not_expand_administrator_eligibility() {
    let catalog = AppEntry::new("Ordinary App".into(), wide("ordinary.lnk"), false);
    let mut pin = AppEntry::new("Pinned App".into(), wide("pinned.lnk"), true);
    pin.pin_search = true;
    assert!(catalog.admin_eligible());
    assert!(!pin.admin_eligible());
    let apps = [catalog, pin];
    assert!(admin_target_in(&apps, "ORDINARY.LNK").is_some());
    assert!(admin_target_in(&apps, "pinned.lnk").is_none());
    assert!(admin_target_in(&apps, "unknown.lnk").is_none());
}

/// The same menu for the app `ai` of APPS: a row of the list, or a tile of the favourites over it (macOS style).
pub(in crate::fly) unsafe fn app_menu_of(hw: HWND, ai: usize, x: i32, y: i32) {
    let Some(lnk) = lock_apps().get(ai).map(|a| a.path.clone()) else { return };
    let path = wstr(&lnk);
    if path.starts_with(GROUP) {
        return;
    }
    app_menu_path_inner(hw, &path, Some(ai), x, y);
}

/// Right-click menu for any Start app path (Pinned Start Apps or Pinned Group members).
pub(in crate::fly) unsafe fn app_menu_path(hw: HWND, path: &str, x: i32, y: i32) {
    if path.starts_with(GROUP) {
        return;
    }
    app_menu_path_inner(hw, path, None, x, y);
}

unsafe fn app_menu_path_inner(hw: HWND, path: &str, app_idx: Option<usize>, x: i32, y: i32) {
    let m = CreatePopupMenu();
    if m.is_null() {
        return;
    }
    let file = !path.starts_with("shell:");
    let admin = safe_admin_target(path).and_then(|(w, s)| admin::Launcher::for_app(w, &s));
    let pin_label = if start_pinned(path) { t!("Убрать из Пуска", "Remove from Start", ar: "الإزالة من ابدأ", ja: "スタートから削除", pt: "Remover do Iniciar", zh: "从开始菜单移除", es: "Quitar de Inicio", de: "Aus Start entfernen", fr: "Retirer de Démarrer", tr: "Başlat'tan kaldır", tw: "從開始功能表移除", uk: "Прибрати з «Пуску»", pl: "Usuń z menu Start") } else { t!("Добавить в Пуск", "Add to Start", ar: "الإضافة إلى ابدأ", ja: "スタートに追加", pt: "Adicionar ao Iniciar", zh: "添加到开始菜单", es: "Agregar a Inicio", de: "Zum Startmenü hinzufügen", fr: "Ajouter à Démarrer", tr: "Başlat'a ekle", tw: "新增至開始功能表", ko: "시작 메뉴에 추가", uk: "Додати до Пуску", pl: "Dodaj do menu Start") };
    let menu = [
        (1, t!("Открыть", "Open", ar: "فتح", ja: "開く", pt: "Abrir", zh: "打开", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기", uk: "Відкрити", pl: "Otwórz")),
        (2, admin_label()),
        (3, t!("Расположение файла", "Open file location", ar: "فتح موقع الملف", ja: "ファイルの場所を開く", pt: "Abrir local do arquivo", zh: "打开文件所在位置", es: "Abrir ubicación del archivo", de: "Dateispeicherort öffnen", fr: "Ouvrir l’emplacement du fichier", tr: "Dosya konumunu aç", tw: "開啟檔案位置", uk: "Розташування файлу", pl: "Otwórz lokalizację pliku")),
        (4, pin_label),
        (5, uninstall::label()),
    ];
    let removable = uninstall::removable(path);
    for (id, label) in menu {
        if (file || id != 3) && (removable || id != 5) {
            let flags = if id == 2 && admin.is_none() { MF_GRAYED } else { MF_STRING };
            AppendMenuW(m, flags, id, wide(label).as_ptr());
        }
    }
    let mut pt = POINT { x, y };
    ClientToScreen(hw, &mut pt);
    i18n::style::menus();
    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hw, null());
    DestroyMenu(m);
    match cmd {
        1 => {
            // by path: the app list may have been reloaded while the menu was open, so the old index can be another app
            let at = app_idx.and_then(|_| lock_apps().iter().position(|a| a.path_str.eq_ignore_ascii_case(path)));
            if let Some(ai) = at {
                run_act(Act::Fav(ai), zeroed(), 0); // opens it and closes Start
            } else {
                launch_path(path);
            }
            return;
        }
        2 => {
            if let Some(admin) = admin { admin.launch(); }
            return;
        }
        3 => {
            winrust_common::reveal(path);
        }
        4 => {
            start_toggle(path);
            return; // stay open, the list just changed
        }
        5 => {
            close();
            uninstall::ask(path);
            return;
        }
        _ => return,
    }
    close();
}

pub(in crate::fly) fn output_title() -> &'static str {
    t!("Вывод звука", "Audio output", ar: "إخراج الصوت", ja: "音声出力", pt: "Saída de áudio", zh: "音频输出", es: "Salida de audio", tw: "音訊輸出", uk: "Вивід звуку", fr: "Sortie audio", de: "Audioausgabe", tr: "Ses çıkışı", pl: "Wyjście dźwięku")
}

pub(in crate::fly) fn output_items(devices: &[winrust_common::audio::Dev]) -> Vec<MItem> {
    devices.iter().enumerate().map(|(i, dev)| {
        // Prefix duplicates so the number survives truncation on a narrow menu.
        let same = |d: &&winrust_common::audio::Dev| d.name == dev.name;
        let label = if devices.iter().filter(same).nth(1).is_some() {
            format!("{}. {}", devices[..i].iter().filter(same).count() + 1, dev.name)
        } else {
            dev.name.clone()
        };
        MItem::new(label).on(dev.default)
    }).collect()
}

/// The sound outputs to pick from. `back`: opened from Quick Settings or Volume, which returns once a device is picked.
pub(crate) unsafe fn output_menu(back: bool) {
    let back_kind = back.then(|| FLY.get().filter(|k| matches!(k, Kind::Quick | Kind::Volume)).unwrap_or(Kind::Quick));
    output_menu_returning(back_kind);
}

/// The sound outputs to pick from, optionally returning to `back` (`Kind::Quick`, `Kind::Volume`, or `Kind::Mixer`) once chosen.
pub(in crate::fly) unsafe fn output_menu_returning(back: Option<Kind>) {
    use winrust_common::audio;
    let devices = audio::devices(false);
    if devices.is_empty() {
        let msg = t!("Нет доступных устройств вывода", "No audio outputs available", ar: "لا توجد مخارج صوت متاحة", ja: "使用可能な出力デバイスがありません", pt: "Nenhuma saída disponível", zh: "没有可用的音频输出设备", es: "No hay salidas de audio disponibles", tw: "沒有可用的音訊輸出裝置", uk: "Немає доступних пристроїв виведення", fr: "Aucune sortie audio disponible", de: "Keine Audioausgabe verfügbar", tr: "Kullanılabilir ses çıkışı yok", pl: "Brak dostępnych wyjść dźwięku");
        MessageBoxW(FH.get(), wide(msg).as_ptr(), wide(output_title()).as_ptr(), MB_OK | MB_ICONINFORMATION);
        return;
    }
    let bar = if back.is_some() { second_bar() } else { None };
    let mixer_had_back = crate::fly::mixer::MIXER_BACK.get();
    MENU_ADD.set((if devices.iter().any(|d| d.name.chars().count() > 26) { 80 } else { 0 }, 0));
    let head = (null_mut(), "\u{E767}", output_title().into(), String::new());
    let rows = output_items(&devices);
    // Keep the original IDs even if a headset disconnects while the menu is open.
    let pick = move |i: usize| {
        let Some(dev) = devices.get(i) else { return };
        let current = audio::default_device(false).and_then(|d| audio::dev_id(&d));
        if current.as_ref() != Some(&dev.id) && !audio::set_default(&dev.id) {
            let msg = t!("Не удалось сменить устройство вывода", "Could not switch audio output", ar: "تعذّر تبديل إخراج الصوت", ja: "音声出力を切り替えられませんでした", pt: "Não foi possível trocar a saída de áudio", zh: "切换音频输出失败，请检查设备连接", es: "No se pudo cambiar la salida de audio", tw: "無法切換音訊輸出裝置", uk: "Не вдалося змінити пристрій виведення", fr: "Impossible de changer la sortie audio", de: "Audioausgabe konnte nicht gewechselt werden", tr: "Ses çıkışı değiştirilemedi", pl: "Nie udało się przełączyć wyjścia dźwięku");
            MessageBoxW(null_mut(), wide(msg).as_ptr(), wide(output_title()).as_ptr(), MB_OK | MB_ICONWARNING);
        }
        match back {
            Some(Kind::Quick) => toggle_on(Kind::Quick, bar),
            Some(Kind::Volume) => toggle_on(Kind::Volume, bar),
            Some(Kind::Mixer) => crate::fly::mixer::open(mixer_had_back, bar),
            _ => {}
        }
    };
    if back.is_some() {
        menu_back(move || unsafe {
            match back {
                Some(Kind::Quick) => toggle_on(Kind::Quick, bar),
                Some(Kind::Volume) => toggle_on(Kind::Volume, bar),
                Some(Kind::Mixer) => crate::fly::mixer::open(mixer_had_back, bar),
                _ => {}
            }
        });
        tile_menu(Some(head), rows, pick);
        return;
    }
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    menu(if vert() { pt.y } else { pt.x }, Some(head), rows, pick);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpeakerAction { Mixer, Output, Settings, MoreSettings }

fn more_sound_settings_label() -> &'static str {
    t!("Дополнительные параметры звука", "More sound settings", ar: "المزيد من إعدادات الصوت", ja: "サウンドの詳細設定", pt: "Mais configurações de som", zh: "更多声音设置", cs: "Další nastavení zvuku", es: "Más opciones de configuración de sonido", de: "Weitere Soundeinstellungen", fr: "Autres paramètres audio", tr: "Diğer ses ayarları", tw: "更多音效設定", ko: "기타 소리 설정", uk: "Додаткові параметри звуку", pl: "Więcej ustawień dźwięku")
}

fn speaker_items() -> [(SpeakerAction, &'static str); 4] {
    [
        (SpeakerAction::Mixer, crate::fly::mixer::title()),
        (SpeakerAction::Output, output_title()),
        (SpeakerAction::Settings, crate::fly::mixer::sound_settings_label()),
        (SpeakerAction::MoreSettings, more_sound_settings_label()),
    ]
}

pub(crate) unsafe fn speaker_menu(cx: i32) {
    let entries = speaker_items();
    let rows = entries.iter().map(|&(_, label)| MItem::new(label)).collect();
    menu(cx, None, rows, move |i| match entries[i].0 {
        SpeakerAction::Mixer => crate::fly::mixer::open(false, PICK_BAR.take()),
        SpeakerAction::Output => output_menu(false),
        SpeakerAction::Settings => open(&wide("ms-settings:sound")),
        SpeakerAction::MoreSettings => open(&wide("mmsys.cpl")),
    });
}

#[test]
fn speaker_menu_keeps_mixer_first_and_links_the_output_picker() {
    let rows = speaker_items();
    assert_eq!(rows.map(|(action, _)| action), [SpeakerAction::Mixer, SpeakerAction::Output, SpeakerAction::Settings, SpeakerAction::MoreSettings]);
    assert_eq!(rows[1].1, output_title());
    assert_eq!(rows[3].1, more_sound_settings_label());
    assert!(rows.iter().all(|(_, label)| !label.is_empty()));
}
