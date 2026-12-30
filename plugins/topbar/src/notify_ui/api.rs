//! Public thread-safe API for pushing, updating, flushing, and tearing down notification cards.

use super::*;
use super::model::{DEFAULT_TIMEOUT_MS, SHOT_TIMEOUT_MS, ToastCard, ToastSource};
use super::wnd::{COUNT_TIMER, FRAME_TIMER, HOST, free_card, present_card, tick_and_render};

static INBOX: Mutex<Vec<ToastCard>> = Mutex::new(Vec::new());
static TOAST_META: std::sync::LazyLock<Mutex<HashMap<u32, (String, String, String)>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn record_toast_meta(id: u32, title: String, body: String, time: String) {
    let mut m = TOAST_META.lock().unwrap_or_else(|e| e.into_inner());
    m.insert(id, (title, body, time));
}

pub(crate) fn prune_toast_meta(live_ids: &std::collections::HashSet<u32>) {
    let mut m = TOAST_META.lock().unwrap_or_else(|e| e.into_inner());
    m.retain(|id, _| live_ids.contains(id));
    if m.len() > 256 {
        let keep: Vec<u32> = m.keys().copied().take(128).collect();
        m.retain(|id, _| keep.contains(id));
    }
}

pub(crate) fn err_edit_shot() -> String {
    t!("Не удалось открыть редактор", "Couldn't open editor", ar: "تعذر فتح المحرر", ja: "エディターを開けません", pt: "Não foi possível abrir o editor", zh: "无法打开编辑器", cs: "Editor nelze otevřít", es: "No se pudo abrir el editor", de: "Editor konnte nicht geöffnet werden", fr: "Impossible d’ouvrir l’éditeur", tr: "Düzenleyici açılamadı", tw: "無法開啟編輯器", ko: "편집기를 열 수 없음", uk: "Не вдалося відкрити редактор", pl: "Nie udało się otworzyć edytora").to_string()
}

pub(crate) fn err_copy_shot() -> String {
    t!("Не удалось скопировать", "Couldn't copy screenshot", ar: "تعذر نسخ لقطة الشاشة", ja: "コピーできませんでした", pt: "Não foi possível copiar", zh: "无法复制截图", cs: "Nelze zkopírovat snímek", es: "No se pudo copiar", de: "Kopieren fehlgeschlagen", fr: "Copie impossible", tr: "Kopyalanamadı", tw: "無法複製截圖", ko: "복사할 수 없음", uk: "Не вдалося скопіювати", pl: "Nie udało się skopiować").to_string()
}

pub(crate) fn err_missing_file() -> String {
    t!("Файл не найден", "File not found", ar: "الملف غير موجود", ja: "ファイルが見つかりません", pt: "Arquivo não encontrado", zh: "找不到文件", cs: "Soubor nenalezen", es: "Archivo no encontrado", de: "Datei nicht gefunden", fr: "Fichier introuvable", tr: "Dosya bulunamadı", tw: "找不到檔案", ko: "파일을 찾을 수 없음", uk: "Файл не знайдено", pl: "Nie znaleziono pliku").to_string()
}

pub(crate) fn err_open_folder() -> String {
    t!("Не удалось открыть папку", "Couldn't open folder", ar: "تعذر فتح المجلد", ja: "フォルダーを開けません", pt: "Não foi possível abrir a pasta", zh: "无法打开文件夹", cs: "Složku nelze otevřít", es: "No se pudo abrir la carpeta", de: "Ordner konnte nicht geöffnet werden", fr: "Impossible d’ouvrir le dossier", tr: "Klasör açılamadı", tw: "無法開啟資料夾", ko: "폴더를 열 수 없음", uk: "Не вдалося відкрити теку", pl: "Nie udało się otworzyć folderu").to_string()
}

fn activation_err_text(code: isize) -> String {
    match code {
        crate::notif_activate::ACT_BLOCKED => t!("Окно не вышло на передний план", "App stayed in background", ar: "بقي التطبيق في الخلفية", ja: "アプリが背面のままです", pt: "App permaneceu em segundo plano", zh: "应用未能切到前台", cs: "Aplikace zůstala na pozadí", es: "La app quedó en segundo plano", de: "App blieb im Hintergrund", fr: "L’app est restée en arrière-plan", tr: "Uygulama arka planda kaldı", tw: "應用程式未能切至前景", ko: "앱이 백그라운드에 남음", uk: "Програма залишилася у фоні", pl: "Aplikacja została w tle").to_string(),
        crate::notif_activate::ACT_LAUNCH_FAILED => t!("Не удалось запустить приложение", "Couldn't open app", ar: "تعذر فتح التطبيق", ja: "アプリを開けません", pt: "Não foi possível abrir o app", zh: "无法打开应用", cs: "Aplikaci nelze otevřít", es: "No se pudo abrir la app", de: "App konnte nicht geöffnet werden", fr: "Impossible d’ouvrir l’app", tr: "Uygulama açılamadı", tw: "無法開啟應用程式", ko: "앱을 열 수 없음", uk: "Не вдалося відкрити програму", pl: "Nie udało się otworzyć aplikacji").to_string(),
        _ => t!("Окно приложения не найдено", "App window not found", ar: "لم يتم العثور على نافذة التطبيق", ja: "アプリのウィンドウが見つかりません", pt: "Janela do app não encontrada", zh: "找不到应用窗口", cs: "Okno aplikace nenalezeno", es: "Ventana de la app no encontrada", de: "App-Fenster nicht gefunden", fr: "Fenêtre de l’app introuvable", tr: "Uygulama penceresi bulunamadı", tw: "找不到應用程式視窗", ko: "앱 창을 찾을 수 없음", uk: "Вікно програми не знайдено", pl: "Nie znaleziono okna aplikacji").to_string(),
    }
}

pub(super) unsafe fn set_card_feedback(hwnd: HWND, uid: u64, msg: String) {
    HOST.with_borrow_mut(|h| {
        if let Some(c) = h.queue.visible.iter_mut().find(|c| c.uid == uid) {
            c.feedback = Some(msg);
            c.leaving = false;
            if c.remaining_ms < 4000.0 { c.remaining_ms = 4000.0; }
            h.dirty = true;
        }
    });
    if !hwnd.is_null() { tick_and_render(hwnd); }
}

pub(crate) unsafe fn apply_activate_result(uid: u64, code: isize) {
    let ok = code == crate::notif_activate::ACT_OK;
    let hwnd = HOST.with_borrow_mut(|h| {
        let Some(c) = h.queue.visible.iter_mut().find(|c| c.uid == uid && !c.leaving) else { return null_mut() };
        match super::input::app_activation_outcome(ok, c.can_expand(), c.expanded) {
            super::input::AppOutcome::Dismiss => { c.leaving = true; c.hovered = false; }
            super::input::AppOutcome::Expand => {
                c.expanded = true;
                c.feedback = Some(activation_err_text(code));
                if c.remaining_ms < 4000.0 { c.remaining_ms = 4000.0; }
            }
            super::input::AppOutcome::Retain => {
                c.feedback = Some(activation_err_text(code));
                if c.remaining_ms < 4000.0 { c.remaining_ms = 4000.0; }
            }
        }
        h.dirty = true;
        h.hwnd
    });
    if !hwnd.is_null() { tick_and_render(hwnd); }
}

/// Thread-safe enqueue for worker threads (`lowbat`, `rem`, `tray::msg`); post `TOAST` to `BAR` right after.
pub(crate) fn enqueue(card: ToastCard) {
    INBOX.lock().unwrap_or_else(|e| e.into_inner()).push(card);
}

pub(crate) fn split_toast_parts(parts: &[String]) -> (String, String) {
    let clean = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut it = parts.iter().map(|p| clean(p)).filter(|s| !s.is_empty());
    let title = it.next().unwrap_or_default();
    let body = it.collect::<Vec<_>>().join("\n");
    (title, body)
}

pub(crate) fn filetime_hms(ft_100ns: i64) -> String {
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    if ft_100ns <= 0 { return String::new(); }
    let u = ft_100ns as u64;
    let ft = FILETIME { dwLowDateTime: u as u32, dwHighDateTime: (u >> 32) as u32 };
    let (mut utc, mut loc): (SYSTEMTIME, SYSTEMTIME) = unsafe { (zeroed(), zeroed()) };
    if unsafe { FileTimeToSystemTime(&ft, &mut utc) != 0 && SystemTimeToTzSpecificLocalTime(null(), &utc, &mut loc) != 0 } {
        clock::short_time(&loc)
    } else { String::new() }
}

pub(crate) unsafe fn drain_and_show() {
    let items: Vec<ToastCard> = INBOX.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
    for card in items {
        present_card(card);
    }
    let fresh: Vec<notif::Note> = notif::FRESH.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
    let batch: Vec<_> = {
        let meta = TOAST_META.lock().unwrap_or_else(|e| e.into_inner());
        fresh.into_iter().map(|n| {
            let (title, body, time) = meta.get(&n.id).cloned().unwrap_or_else(|| (n.app.clone(), n.text.clone(), String::new()));
            let title = if title.is_empty() { n.app.clone() } else { title };
            (n.id, n.aumid, n.app, title, body, time)
        }).collect()
    };
    for (id, aumid, app, title, body, time) in batch {
        push_app(id, aumid, app, title, body, time);
    }
}

pub(crate) unsafe fn flush_pending() {
    if fly::any_open() {
        return;
    }
    let (pending, dropped) = HOST.with_borrow_mut(|h| {
        let (items, d) = h.deferred.drain();
        h.queue.dropped_overflow = h.queue.dropped_overflow.saturating_add(d);
        (items, d)
    });
    let _ = dropped;
    for card in pending {
        present_card(card);
    }
}

pub(crate) unsafe fn push_app(id: u32, aumid: String, app: String, title: String, body: String, time: String) {
    present_card(ToastCard::new(ToastSource::App { notif_id: id, aumid }, app, title, body, time, DEFAULT_TIMEOUT_MS));
    let visible = HOST.with_borrow(|h| h.shown && h.queue.visible.iter().any(|c| {
        !c.leaving && matches!(c.source, ToastSource::App { notif_id, .. } if notif_id == id)
    }));
    if visible { super::native::presented(); }
}

pub(crate) unsafe fn push_shot_auto(capture_id: u64, copied: bool, w: i32, h: i32, has_bmp: bool, title: String, body: String, time: String) {
    let app = t!("Снимок экрана", "Screenshot", ar: "لقطة الشاشة", ja: "スクリーンショット", pt: "Captura de tela", zh: "截图", es: "Captura de pantalla", de: "Bildschirmfoto", fr: "Capture d’écran", tr: "Ekran görüntüsü", tw: "截圖", uk: "Знімок екрана", pl: "Zrzut ekranu").to_string();
    present_card(ToastCard::new(ToastSource::ScreenshotAuto { capture_id, copied, w, h, has_bmp }, app, title, body, time, SHOT_TIMEOUT_MS));
}

pub(crate) unsafe fn push_shot_saved(path: PathBuf, size: String, video: bool, title: String, body: String, time: String) {
    let app = t!("Снимок экрана", "Screenshot", ar: "لقطة الشاشة", ja: "スクリーンショット", pt: "Captura de tela", zh: "截图", es: "Captura de pantalla", de: "Bildschirmfoto", fr: "Capture d’écran", tr: "Ekran görüntüsü", tw: "截圖", uk: "Знімок екрана", pl: "Zrzut ekranu").to_string();
    present_card(ToastCard::new(ToastSource::ScreenshotSaved { path, size, video }, app, title, body, time, SHOT_TIMEOUT_MS));
}

pub(crate) unsafe fn update_shot_auto_copied(capture_id: u64, title: String) {
    let hwnd = HOST.with_borrow_mut(|h| {
        h.queue.mark_shot_copied(capture_id);
        for c in h.queue.visible.iter_mut().chain(h.queue.pending.iter_mut()) {
            if c.source.capture_id() == Some(capture_id) {
                c.title = title.clone();
            }
        }
        h.hwnd
    });
    if !hwnd.is_null() { tick_and_render(hwnd); }
}

pub(crate) unsafe fn remove_shot_auto(capture_id: u64) {
    let hwnd = HOST.with_borrow_mut(|h| {
        if let Some(c) = h.queue.take_by_capture_id(capture_id) {
            h.anims.remove(&c.uid);
        }
        h.hwnd
    });
    shot::auto_copy::forget_id(capture_id);
    if !hwnd.is_null() { tick_and_render(hwnd); }
}

pub(crate) unsafe fn clear_all() {
    let (hwnd, dropped) = HOST.with_borrow_mut(|h| { h.pressed = None; (h.hwnd, h.queue.dismiss_all()) });
    for c in dropped { free_card(c); }
    if !hwnd.is_null() { tick_and_render(hwnd); }
}

pub(crate) unsafe fn on_fullscreen(fs: bool) {
    if !fs { return; }
    let (hwnd, removed, deferred, changed) = HOST.with_borrow_mut(|h| {
        let cleared_press = h.pressed.take().is_some();
        let removed = h.queue.clear_non_screenshots();
        let deferred = h.deferred.clear();
        let changed = cleared_press || !removed.is_empty() || !deferred.is_empty();
        (h.hwnd, removed, deferred, changed)
    });
    for c in removed.into_iter().chain(deferred) { free_card(c); }
    // Safe to call for every fresh true observation, not just a rising edge: an exclusive transition during an
    // already-fullscreen state still removes visible app cards.
    if !hwnd.is_null() && changed { tick_and_render(hwnd); }
}

pub(crate) unsafe fn on_quiet_changed() {
    if quiet::on() { on_fullscreen(true); }
}

pub(crate) unsafe fn on_theme_changed() {
    if toast_mode_from_opt(opt(Opt::NoToasts)) != ToastMode::Always { super::native::restore(); }
    let hwnd = HOST.with_borrow_mut(|h| { h.dirty = true; h.hwnd });
    if !hwnd.is_null() && HOST.with_borrow(|h| h.shown) { tick_and_render(hwnd); }
}

pub(crate) unsafe fn on_destroy() {
    super::native::restore();
    crate::notif_watch::stop();
    let (hwnd, thumbs, deferred, vis, pend) = HOST.with_borrow_mut(|h| {
        let hwnd = std::mem::replace(&mut h.hwnd, null_mut());
        h.shown = false;
        h.present = None;
        let vis = std::mem::take(&mut h.queue.visible);
        let pend: Vec<_> = h.queue.pending.drain(..).collect();
        (hwnd, std::mem::take(&mut h.thumbs), h.deferred.clear(), vis, pend)
    });
    super::cache::clear_scratch();
    for (_, hb) in thumbs { DeleteObject(hb); }
    for c in vis.into_iter().chain(pend).chain(deferred) { free_card(c); }
    shot::auto_copy::forget_all();
    if !hwnd.is_null() {
        KillTimer(hwnd, FRAME_TIMER);
        KillTimer(hwnd, COUNT_TIMER);
        DestroyWindow(hwnd);
    }
}
