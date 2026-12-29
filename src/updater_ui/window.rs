use super::{layout::{*, ID_CHECK, ID_UPDATE}, paint::{paint, restart_banner}, restart::*, workers::*};
use crate::*;
use i18n::install::stale_components;
use std::collections::HashMap;
#[cfg(debug_assertions)]
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => { paint(hwnd); 0 }
        WM_UPD_DONE => { InvalidateRect(hwnd, null(), 0); 0 }
        WM_UPD_ASK => { handle_ask_dialog(hwnd); 0 }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let changed = ST.with_borrow(|c| c.as_ref().is_some_and(|st| {
                let mut s = st.lock().unwrap();
                let h = hit_at(x, y, !s.restart_needed.is_empty(), s.prog_active, s.components.len(), s.busy, s.dev_on);
                let ch = s.hover != h;
                s.hover = h;
                ch
            }));
            if changed { InvalidateRect(hwnd, null(), 0); }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            if let Some(st) = ST.with_borrow(|c| c.clone()) {
                let hit = {
                    let s = st.lock().unwrap();
                    hit_at(x, y, !s.restart_needed.is_empty(), s.prog_active, s.components.len(), s.busy, s.dev_on)
                };
                if let Some(id) = hit {
                    match id {
                        ID_CHECK => {
                            let is_dev = i18n::install::update_channel() == i18n::install::UpdateChannel::Developer;
                            if is_dev { super::channel::spawn_dev_check(hwnd, st); } else { spawn_check(hwnd, st); }
                        }
                        ID_UPDATE => {
                            let (ver, dev_on, retry) = { let s = st.lock().unwrap(); (s.latest.clone(), s.dev_on, s.retry_refresh) };
                            let live_ch = i18n::install::update_channel();
                            if retry {
                                super::channel::spawn_retry_refresh(hwnd, st);
                            } else if dev_on {
                                if live_ch == i18n::install::UpdateChannel::Developer {
                                    super::dev_panel::handle_dev_primary(hwnd, st);
                                } else {
                                    let mut s = st.lock().unwrap();
                                    s.dev_on = false; s.dev_build = None; s.dev_manifest = None; s.dev_zip = None; s.latest = None;
                                    drop(s);
                                    InvalidateRect(hwnd, null(), 0);
                                }
                            } else if let Some(v) = ver {
                                let allowed = i18n::install::filter_stable_release(Some(v.clone()), Some(&update::tracked_version()), i18n::install::dev_wait_baseline().as_deref(), live_ch).is_some();
                                if allowed {
                                    spawn_apply(hwnd, st, v);
                                } else {
                                    let mut s = st.lock().unwrap();
                                    s.dev_on = live_ch == i18n::install::UpdateChannel::Developer;
                                    s.latest = None;
                                    s.status = t!("Канал изменён — нажмите «Проверить».", "Update channel changed — click Check to refresh.", ar: "تغيّرت القناة — انقر على تحقق للتحديث.", ja: "チャンネルが変更されました。「確認」をクリックしてください。", pt: "Canal alterado — clique em Verificar para atualizar.", zh: "频道已更改，请点击“检查更新”。", cs: "Kanál byl změněn — klikněte na Zkontrolovat.", es: "Canal cambiado; pulsa Comprobar para actualizar.", de: "Kanal geändert — auf „Prüfen“ klicken.", fr: "Canal modifié — cliquez sur Vérifier.", tr: "Kanal değişti — yenilemek için Denetle’ye tıklayın.", tw: "更新頻道已變更，請按一下「檢查更新」。", ko: "채널이 변경되었습니다. 확인을 클릭하세요.", uk: "Канал змінено — натисніть «Перевірити».", pl: "Kanał został zmieniony — kliknij Sprawdź.").into();
                                    drop(s);
                                    InvalidateRect(hwnd, null(), 0);
                                }
                            }
                        }
                        ID_RESTART_SEL => spawn_restart(hwnd, st, false),
                        ID_RESTART_ALL => spawn_restart(hwnd, st, true),
                        ID_AUTO => {
                            let want = !st.lock().unwrap().auto_on;
                            let r = update::set_autoupdate(want);
                            let mut s = st.lock().unwrap();
                            s.auto_on = i18n::install::autoupdate_enabled();
                            s.has_error = r.is_err();
                            s.status = match r { Ok(m) => m, Err(e) => i18n::install::friendly_update_error(&e) };
                            drop(s);
                            InvalidateRect(hwnd, null(), 0);
                        }
                        ID_NOTIFY => {
                            let want = !st.lock().unwrap().notify_on;
                            let r = update::set_notify_only(want);
                            let mut s = st.lock().unwrap();
                            s.notify_on = i18n::install::notify_only_enabled();
                            s.has_error = r.is_err();
                            s.status = match r { Ok(m) => m, Err(e) => i18n::install::friendly_update_error(&e) };
                            drop(s);
                            InvalidateRect(hwnd, null(), 0);
                        }
                        ID_DEV => super::channel::handle_dev_toggle(hwnd, st),
                        ID_DEV_AUTO => super::dev_panel::handle_dev_pref(hwnd, st, true),
                        ID_DEV_NOTIFY => super::dev_panel::handle_dev_pref(hwnd, st, false),
                        ID_DEV_COMMIT => super::dev_panel::handle_dev_link(st, false),
                        ID_DEV_FOLDER => super::dev_panel::handle_dev_link(st, true),
                        ID_VER_LINK => super::channel::open_installed_commit(),
                        n if n >= ID_ROW_BASE => {
                            let idx = n - ID_ROW_BASE;
                            let mut s = st.lock().unwrap();
                            if let Some(&(cid, _)) = s.components.get(idx)
                                && s.restart_needed.contains(cid)
                            {
                                if !s.restart_checked.remove(cid) {
                                    s.restart_checked.insert(cid);
                                }
                                drop(s);
                                InvalidateRect(hwnd, null(), 0);
                            }
                        }
                        _ => {}
                    }
                }
            }
            0
        }
        WM_CLOSE if ST.with_borrow(|c| c.as_ref().is_some_and(|st| { let s = st.lock().unwrap(); !can_close(s.busy, s.prog_active, s.mutating) })) => 0, // closing mid-update or channel transition would stop it halfway
        WM_DESTROY => { cancel_pending_asks(); PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn localize_saved_note(note: &str) -> String {
    if note.is_empty() {
        String::new()
    } else if i18n::install::is_up_to_date(note) {
        t!("Установлена последняя версия", "Everything is up to date", ar: "كل شيء محدّث", ja: "最新バージョンです", pt: "Tudo atualizado", zh: "已是最新版本", es: "Todo está actualizado", de: "Alles auf dem neuesten Stand", fr: "Tout est à jour", tr: "Her şey güncel", tw: "已是最新版本", ko: "최신 버전입니다", uk: "Усе оновлено до останньої версії", pl: "Wszystko jest aktualne").into()
    } else if let Some(v) = note.strip_prefix("Update available: ") {
        tf!("Доступно обновление: {v}", "Update available: {v}", ar: "يتوفر تحديث: {v}", ja: "利用可能な更新: {v}", pt: "Atualização disponível: {v}", zh: "有可用更新：{v}", es: "Actualización disponible: {v}", de: "Update verfügbar: {v}", fr: "Mise à jour disponible : {v}", tr: "Güncelleme mevcut: {v}", tw: "有可用更新：{v}", ko: "업데이트 가능: {v}", uk: "Доступне оновлення: {v}", pl: "Dostępna aktualizacja: {v}")
    } else {
        note.to_string()
    }
}

pub(crate) fn run(#[cfg_attr(not(debug_assertions), allow(unused_variables))] demo: bool, apply_now: Option<String>, dev_intent: Option<i18n::install::DevNoticeAction>) {
    let live_channel = i18n::install::update_channel();
    let is_dev = live_channel == i18n::install::UpdateChannel::Developer;
    let (checked, raw_latest, raw_note) = if is_dev {
        let ds = i18n::install::read_dev_update_state();
        (ds.checked, None, ds.note)
    } else {
        i18n::install::read_update_state()
    };
    let cur_ver_str = update::tracked_version();
    let wait_base = i18n::install::dev_wait_baseline();
    let latest = i18n::install::filter_stable_release(raw_latest, Some(&cur_ver_str), wait_base.as_deref(), live_channel);
    let note = if !is_dev && latest.is_none() && raw_note.starts_with("Update available:") {
        localize_saved_note("Up to date")
    } else {
        localize_saved_note(&raw_note)
    };
    let components = i18n::install::installed_components();
    #[cfg(debug_assertions)]
    let stale = if demo { HashSet::new() } else { stale_components(&components) };
    #[cfg(not(debug_assertions))]
    let stale = stale_components(&components);
    let restart_checked = stale.clone();
    #[cfg(debug_assertions)]
    let demo_pair = demo.then(|| (Some("v0.8.8".into()), t!("Демо-режим — доступно обновление v0.8.8", "Demo mode — update available: v0.8.8 (click Update now to preview progress & restart)", ar: "الوضع التجريبي — يتوفر تحديث: v0.8.8 (انقر على التحديث الآن لمعاينة التقدم وإعادة التشغيل)", tw: "示範模式 — 有可用更新：v0.8.8", uk: "Деморежим — доступне оновлення v0.8.8 (натисніть «Оновити» для перегляду)", es: "Modo demostración - actualización disponible: v0.8.8 (haga clic en Actualizar ahora para previsualizar el progreso y reiniciar)", de: "Demo-Modus — Update verfügbar: v0.8.8 (klicken Sie auf Jetzt aktualisieren, um Fortschritt und Neustart als Vorschau zu sehen)", pl: "Tryb demo — dostępna aktualizacja: v0.8.8 (kliknij Zaktualizuj teraz, aby zobaczyć podgląd postępu i ponownego uruchamiania)").into()));
    #[cfg(not(debug_assertions))]
    let demo_pair: Option<(Option<String>, String)> = None;
    let live_channel = i18n::install::update_channel();
    let pending_refresh = demo_pair.is_none() && apply_now.is_none() && i18n::install::plugins_refresh_pending();
    let dev_plan = dev_intent.map(|_| i18n::install::resolve_dev_action(live_channel, pending_refresh));
    let stale_dev_notice = dev_plan == Some(i18n::install::DevLaunchPlan::OpenStableUpdates);
    let had_apply = apply_now.is_some();
    let allowed_apply = apply_now.filter(|v| {
        dev_intent.is_none()
            && i18n::install::filter_stable_release(Some(v.clone()), Some(&cur_ver_str), wait_base.as_deref(), live_channel).is_some()
    });
    let stale_stable_apply = had_apply && allowed_apply.is_none();
    let (init_latest, init_status) = if let Some(pair) = demo_pair {
        pair
    } else if pending_refresh {
        (Some(super::channel::retry_label().into()), super::channel::pending_status(i18n::install::installed_dev_build().as_ref()))
    } else if stale_dev_notice {
        (latest, t!("Канал обновлён до Stable — уведомление канала разработчика больше не активно.", "Update channel is now Stable — this developer notification is no longer active.", ar: "أصبحت القناة مستقرة الآن — إشعار المطورين هذا لم يعد نشطًا.", ja: "更新チャンネルは安定版です。この開発者通知はもう有効ではありません。", pt: "O canal agora é Estável — esta notificação de desenvolvedor não está mais ativa.", zh: "更新频道现为稳定版，此开发者通知已失效。", cs: "Kanál aktualizací je nyní Stable — toto vývojářské oznámení již není aktivní.", es: "El canal ahora es Estable; esta notificación de desarrollador ya no está activa.", de: "Der Update-Kanal ist jetzt Stable — diese Entwicklerbenachrichtigung ist nicht mehr aktiv.", fr: "Le canal est désormais Stable — cette notification développeur n’est plus active.", tr: "Güncelleme kanalı artık Kararlı — bu geliştirici bildirimi artık etkin değil.", tw: "更新頻道目前已設為穩定版，此開發者通知已不再生效。", ko: "업데이트 채널이 안정판으로 바뀌어 이 개발자 알림은 더 이상 유효하지 않습니다.", uk: "Канал оновлено до Stable — сповіщення каналу розробника більше не активне.", pl: "Kanał aktualizacji to teraz Stable — to powiadomienie deweloperskie nie jest już aktywne.").into())
    } else if stale_stable_apply {
        (latest, t!("Уведомление Stable пропущено согласно выбранному каналу обновлений.", "Stable update notification skipped for the selected update channel.", ar: "تم تخطي إشعار الإصدار المستقر وفقًا للقناة المحددة.", ja: "選択した更新チャンネルに基づき安定版通知をスキップしました。", pt: "Notificação Estável ignorada para o canal selecionado.", zh: "已根据所选更新频道跳过稳定版更新通知。", cs: "Oznámení Stable bylo podle vybraného kanálu přeskočeno.", es: "Notificación Estable omitida según el canal seleccionado.", de: "Stable-Benachrichtigung für den gewählten Kanal übersprungen.", fr: "Notification Stable ignorée pour le canal sélectionné.", tr: "Seçili güncelleme kanalı nedeniyle Kararlı bildirimi atlandı.", tw: "已依據目前的更新頻道略過此穩定版更新通知。", ko: "선택된 업데이트 채널에 따라 안정판 알림을 건너뛰었습니다.", uk: "Сповіщення Stable пропущено відповідно до вибраного каналу оновлень.", pl: "Powiadomienie Stable zostało pominięte dla wybranego kanału aktualizacji.").into())
    } else if !stale.is_empty() {
        (latest, restart_banner(stale.len()))
    } else if !note.is_empty() {
        (latest, note)
    } else if let Some(v) = &latest {
        (latest.clone(), tf!("Доступно обновление: {v}", "Update available: {v}", ar: "يتوفر تحديث: {v}", ja: "利用可能な更新: {v}", pt: "Atualização disponível: {v}", zh: "有可用更新：{v}", es: "Actualización disponible: {v}", de: "Update verfügbar: {v}", fr: "Mise à jour disponible : {v}", tr: "Güncelleme mevcut: {v}", tw: "有可用更新：{v}", ko: "업데이트 가능: {v}", uk: "Доступне оновлення: {v}", pl: "Dostępna aktualizacja: {v}"))
    } else {
        (latest, t!("Нажмите «Проверить», чтобы найти обновления", "Click Check to look for updates", ar: "انقر على تحقق للبحث عن التحديثات", ja: "「確認」をクリックして更新を探します", pt: "Clique em Verificar para buscar atualizações", zh: "点击「检查更新」查找更新", es: "Haz clic en Comprobar para buscar actualizaciones", de: "Auf „Prüfen“ klicken, um nach Updates zu suchen", fr: "Cliquez sur Vérifier pour rechercher des mises à jour", tr: "Güncellemeleri aramak için Denetle’ye tıklayın", tw: "按一下「檢查更新」以尋找更新", ko: "‘확인’을 클릭하여 업데이트 찾기", uk: "Натисніть «Перевірити», щоб знайти оновлення", pl: "Kliknij Sprawdź, aby wyszukać aktualizacje").into())
    };
    let st = Arc::new(Mutex::new(State {
        #[cfg(debug_assertions)]
        demo,
        busy: false,
        has_error: pending_refresh,
        status: init_status,
        latest: init_latest,
        checked,
        auto_on: i18n::install::autoupdate_enabled(),
        notify_on: i18n::install::notify_only_enabled(),
        dev_on: i18n::install::update_channel() == i18n::install::UpdateChannel::Developer,
        dev_auto_on: i18n::install::dev_autoupdate_enabled(),
        dev_notify_on: !i18n::dev_updates::dev_signing_configured() || i18n::install::dev_notify_only_enabled(),
        dev_build: None,
        dev_manifest: None,
        dev_zip: None,
        retry_refresh: pending_refresh,
        epoch: 1,
        prog_active: false,
        mutating: false,
        prog_label: String::new(),
        prog_pct: 0,
        components,
        row_state: HashMap::new(),
        restart_needed: stale,
        restart_checked,
        hover: None,
    }));
    ST.set(Some(st.clone()));

    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, zeroed());
        input.GdiplusVersion = 1;
        GdiplusStartup(&mut token, &input, null_mut());
        let hi = GetModuleHandleW(null());
        let cls = wide("WinRustUpdater");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: cls.as_ptr(), ..zeroed() });
        let s = ui::scale();
        SCALE.set(s);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT { left: 0, top: 0, right: (UW_W * s) as i32, bottom: (UW_H * s) as i32 };
        AdjustWindowRect(&mut r, style, 0);
        let hwnd = CreateWindowExW(0, cls.as_ptr(), wide("WinRust Updater").as_ptr(), style | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, r.right - r.left, r.bottom - r.top, null_mut(), null_mut(), hi, null());
        winrust_common::icons::apply(hwnd, 1);
        DwmSetWindowAttribute(hwnd, 20, &1i32 as *const i32 as *const _, 4);
        DwmSetWindowAttribute(hwnd, 35, &rgb(24, 24, 24) as *const u32 as *const _, 4);
        #[cfg(debug_assertions)]
        let skip_auto_check = demo;
        #[cfg(not(debug_assertions))]
        let skip_auto_check = false;
        if let Some(ver) = allowed_apply {
            spawn_apply(hwnd, st, ver);
        } else if !pending_refresh && !stale_dev_notice && !stale_stable_apply && !skip_auto_check && update::internet_online() {
            if dev_plan == Some(i18n::install::DevLaunchPlan::OpenDevCheck)
                || live_channel == i18n::install::UpdateChannel::Developer
            {
                super::channel::spawn_dev_check(hwnd, st);
            } else {
                spawn_check(hwnd, st);
            }
        }
        let mut m: MSG = zeroed();
        while winrust_common::msg::next(&mut m) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
