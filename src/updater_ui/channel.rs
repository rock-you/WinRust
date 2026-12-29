//! Developer update channel row, confirmation dialogs, and anonymous checks in standalone WinRust Updater.
use super::layout::*;
use crate::*;
use i18n::dev_updates::{enable_dev_spec, is_valid_commit_sha, stable_restore_spec};
use i18n::dialog::{BTN_PRIMARY, BTN_SECONDARY, ask};
use i18n::install::{UpdateChannel, installed_dev_build, update_channel};
use std::sync::{Arc, Mutex};

pub(super) fn row_dev() -> Box4 { [24.0, 232.0, UW_W - 24.0, 276.0] }
#[path = "channel_header.rs"]
mod header;
pub(super) use header::{header_ver_box, set_header_ver_box};

pub(super) fn is_allowed_url(url: &str) -> bool {
    url == "https://git-scm.com/download/win"
        || url.strip_prefix("https://github.com/HuhDept/WinRust/commit/").is_some_and(is_valid_commit_sha)
        || url.strip_prefix("https://github.com/HuhDept/WinRust/actions/runs/").is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn open_allowed_url(url: &str) {
    if is_allowed_url(url) {
        let _ = winrust_common::launch::url(url);
    }
}

pub(super) fn installed_label() -> String {
    match installed_dev_build() {
        Some(dev) => dev.display_label(),
        None => update::tracked_version(),
    }
}

pub(super) fn open_installed_commit() {
    if let Some(dev) = installed_dev_build() {
        open_allowed_url(&dev.commit_url());
    }
}

pub(super) fn retry_label() -> &'static str {
    t!("Повторить", "Retry refresh", ar: "إعادة التحديث", ja: "再試行", pt: "Tentar novamente", zh: "重试刷新", cs: "Opakovat obnovení", es: "Reintentar", de: "Wiederholen", fr: "Réessayer", tr: "Tekrar dene", tw: "重試重新整理", ko: "다시 시도", uk: "Повторити", pl: "Ponów")
}

pub(super) fn pending_status(dev: Option<&i18n::install::DevBuildIdentity>) -> String {
    match dev {
        Some(id) => {
            let short = id.short_sha();
            tf!("Обновление плагинов для Commit {short} не завершено. Нажмите «Повторить», чтобы завершить без загрузки.", "Plugin refresh incomplete for Commit {short}. Click Retry refresh to finish from the installed build.", ar: "تحديث الإضافات غير مكتمل للإيداع Commit {short}. انقر على إعادة التحديث للإكمال دون تنزيل.", ja: "Commit {short} のプラグイン更新が未完了です。「再試行」を押すとダウンロードなしで完了できます。", pt: "Atualização de plugins incompleta para Commit {short}. Clique em Tentar novamente para concluir sem baixar.", zh: "Commit {short} 的插件刷新未完成。点击“重试刷新”即可直接完成（无需重新下载）。", cs: "Obnovení zásuvných modulů pro Commit {short} je neúplné. Kliknutím na Opakovat jej dokončíte bez stahování.", es: "Actualización de complementos incompleta para Commit {short}. Haz clic en Reintentar para terminar sin descargar.", de: "Plugin-Aktualisierung für Commit {short} unvollständig. Klicken Sie auf Wiederholen, um ohne Download abzuschließen.", fr: "Actualisation des plugins incomplète pour Commit {short}. Cliquez sur Réessayer pour terminer sans télécharger.", tr: "Commit {short} için eklenti yenileme eksik. İndirmeden bitirmek için Tekrar dene’ye tıklayın.", tw: "Commit {short} 的外掛程式重新整理尚未完成。請按一下「重試重新整理」以直接完成（無需重新下載）。", ko: "Commit {short}의 플러그인 새로 고침이 완료되지 않았습니다. 다운로드 없이 마치려면 다시 시도를 클릭하세요.", uk: "Оновлення плагінів для Commit {short} не завершено. Натисніть «Повторити», щоб завершити без завантаження.", pl: "Odświeżanie wtyczek dla Commit {short} niekompletne. Kliknij Ponów, aby dokończyć bez pobierania.")
        }
        None => t!("Обновление плагинов не завершено. Нажмите «Повторить», чтобы завершить без загрузки.", "Plugin refresh incomplete. Click Retry refresh to finish from the installed build.", ar: "تحديث الإضافات غير مكتمل. انقر على إعادة التحديث للإكمال دون تنزيل.", ja: "プラグイン更新が未完了です。「再試行」を押すとダウンロードなしで完了できます。", pt: "Atualização de plugins incompleta. Clique em Tentar novamente para concluir sem baixar.", zh: "插件刷新未完成。点击“重试刷新”即可直接完成（无需重新下载）。", cs: "Obnovení zásuvných modulů je neúplné. Kliknutím na Opakovat jej dokončíte bez stahování.", es: "Actualización de complementos incompleta. Haz clic en Reintentar para terminar sin descargar.", de: "Plugin-Aktualisierung unvollständig. Klicken Sie auf Wiederholen, um ohne Download abzuschließen.", fr: "Actualisation des plugins incomplète. Cliquez sur Réessayer pour terminer sans télécharger.", tr: "Eklenti yenileme eksik. İndirmeden bitirmek için Tekrar dene’ye tıklayın.", tw: "外掛程式重新整理尚未完成。請按一下「重試重新整理」以直接完成（無需重新下載）。", ko: "플러그인 새로 고침이 완료되지 않았습니다. 다운로드 없이 마치려면 다시 시도를 클릭하세요.", uk: "Оновлення плагінів не завершено. Натисніть «Повторити», щоб завершити без завантаження.", pl: "Odświeżanie wtyczek niekompletne. Kliknij Ponów, aby dokończyć bez pobierania.").into(),
    }
}

pub(super) fn spawn_dev_check(hwnd: HWND, st: Arc<Mutex<State>>) {
    let ep = {
        let mut s = st.lock().unwrap();
        if s.busy { return; }
        s.busy = true;
        s.has_error = false;
        s.prog_active = false;
        s.epoch = s.epoch.wrapping_add(1);
        s.status = t!("Поиск сборок разработчика…", "Checking for developer builds…", ar: "جارٍ البحث عن إصدارات المطورين…", ja: "開発者ビルドを確認中…", pt: "Verificando builds de desenvolvedor…", zh: "正在检查开发者构建…", cs: "Kontrola vývojářských sestavení…", es: "Buscando compilaciones de desarrollador…", de: "Suche nach Entwickler-Builds…", fr: "Recherche de versions de développement…", tr: "Geliştirici derlemeleri denetleniyor…", tw: "正在檢查開發者建置…", ko: "개발자 빌드 확인 중…", uk: "Пошук збірок розробника…", pl: "Sprawdzanie kompilacji deweloperskich…").into();
        s.epoch
    };
    let h = hwnd as isize;
    unsafe { InvalidateRect(hwnd, null(), 0) };
    thread::spawn(move || {
        let res = update::probe_dev_outcome();
        let saved = i18n::install::read_dev_update_state();
        let mut s = st.lock().unwrap();
        if s.epoch != ep { return; }
        s.busy = false;
        s.checked = saved.checked;
        match res {
            Ok(update::DevProbeOutcome::SignedAvailable(m)) => {
                let short = m.short_sha().to_string();
                s.dev_manifest = Some(m);
                s.dev_build = None;
                s.dev_zip = None;
                s.retry_refresh = false;
                s.latest = Some(format!("Commit {short}"));
                s.has_error = false;
                s.status = tf!("Доступна подписанная сборка Commit {short} (Ed25519). Нажмите «Установить».", "Signed build available: Commit {short} (Ed25519). Click Install now.", ar: "يتوفر إصدار موقّع Commit {short} (Ed25519). انقر للتثبيت الآن.", ja: "署名済みビルド Commit {short} (Ed25519) が利用可能です。「今すぐインストール」を押してください。", pt: "Build assinada disponível: Commit {short} (Ed25519). Clique em Instalar agora.", zh: "有可用的已签名构建：Commit {short} (Ed25519)。点击“立即安装”。", cs: "K dispozici podepsané sestavení: Commit {short} (Ed25519). Klikněte na Nainstalovat.", es: "Compilación firmada disponible: Commit {short} (Ed25519). Pulsa Instalar ahora.", de: "Signierter Build verfügbar: Commit {short} (Ed25519). Klicken Sie auf „Jetzt installieren“.", fr: "Version signée disponible : Commit {short} (Ed25519). Cliquez sur Installer.", tr: "İmzalı derleme mevcut: Commit {short} (Ed25519). Şimdi yükle’ye tıklayın.", tw: "有可用的已簽章建置：Commit {short} (Ed25519)。請按一下「立即安裝」。", ko: "서명된 빌드 사용 가능: Commit {short} (Ed25519). 지금 설치를 클릭하세요.", uk: "Доступна підписана збірка Commit {short} (Ed25519). Натисніть «Встановити».", pl: "Dostępna podpisana kompilacja: Commit {short} (Ed25519). Kliknij Zainstaluj teraz.");
            }
            Ok(update::DevProbeOutcome::UpdateAvailable(b)) => {
                let short = b.short_sha().to_string();
                let zip = super::dev_panel::find_existing_zip(&b);
                s.dev_manifest = None;
                s.dev_build = Some(b);
                s.dev_zip = zip;
                s.retry_refresh = false;
                s.latest = Some(format!("Commit {short}"));
                s.has_error = false;
                s.status = tf!("Доступна сборка Commit {short} (без подписи). Нажмите «Скачать».", "Available: Commit {short} (unsigned). Click Download to continue.", ar: "متوفر: Commit {short} (غير موقّع). انقر على تنزيل للمتابعة.", ja: "利用可能: Commit {short} (未署名)。「ダウンロード」を押してください。", pt: "Disponível: Commit {short} (não assinada). Clique em Baixar.", zh: "可用：Commit {short}（未签名）。点击“下载”继续。", cs: "K dispozici: Commit {short} (nepodepsané). Klikněte na Stáhnout.", es: "Disponible: Commit {short} (sin firmar). Pulsa Descargar.", de: "Verfügbar: Commit {short} (unsigniert). Auf „Herunterladen“ klicken.", fr: "Disponible : Commit {short} (non signé). Cliquez sur Télécharger.", tr: "Mevcut: Commit {short} (imzasız). İndir’e tıklayın.", tw: "可用建置：Commit {short}（未簽章）。請按一下「下載」。", ko: "사용 가능: Commit {short}(미서명). 다운로드를 클릭하세요.", uk: "Доступно: Commit {short} (без підпису). Натисніть «Завантажити».", pl: "Dostępna: Commit {short} (niepodpisana). Kliknij Pobierz.");
            }
            Ok(update::DevProbeOutcome::RefreshPending(id)) => {
                s.dev_manifest = None;
                s.dev_build = None;
                s.dev_zip = None;
                s.retry_refresh = true;
                s.latest = Some(retry_label().into());
                s.has_error = true;
                s.status = pending_status(id.as_ref());
            }
            Ok(update::DevProbeOutcome::UpToDate) => {
                s.dev_manifest = None;
                s.dev_build = None;
                s.dev_zip = None;
                s.retry_refresh = false;
                s.latest = None;
                s.has_error = false;
                s.status = t!("Установлена последняя сборка разработчика", "Already on the latest developer build", ar: "لديك بالفعل أحدث إصدار للمطورين", ja: "すでに最新の開発者ビルドです", pt: "Já está na build de desenvolvedor mais recente", zh: "已是最新开发者构建", cs: "Již máte nejnovější vývojářské sestavení", es: "Ya tienes la última compilación de desarrollador", de: "Bereits auf dem neuesten Entwickler-Build", fr: "Vous utilisez déjà la dernière version de développement", tr: "Zaten en son geliştirici derlemesindesiniz", tw: "已是最新開發者建置", ko: "이미 최신 개발자 빌드입니다", uk: "Установлено останню збірку розробника", pl: "Masz już najnowszą kompilację deweloperską").into();
            }
            Err(e) => {
                let pending = i18n::install::plugins_refresh_pending();
                s.retry_refresh = pending;
                s.latest = pending.then(|| retry_label().into());
                s.has_error = true;
                s.status = if pending {
                    format!("{} ({})", pending_status(installed_dev_build().as_ref()), e.message())
                } else {
                    e.message()
                };
            }
        }
        drop(s);
        super::workers::post(h);
    });
}

pub(super) fn spawn_retry_refresh(hwnd: HWND, st: Arc<Mutex<State>>) {
    let ep = {
        let mut s = st.lock().unwrap();
        if s.busy { return; }
        s.busy = true;
        s.mutating = true;
        s.has_error = false;
        s.epoch = s.epoch.wrapping_add(1);
        s.status = t!("Повторное обновление плагинов…", "Retrying plugin refresh…", ar: "إعادة محاولة تحديث الإضافات…", ja: "プラグイン更新を再試行中…", pt: "Tentando atualizar plugins novamente…", zh: "正在重试刷新插件…", cs: "Opakování obnovení zásuvných modulů…", es: "Reintentando actualizar complementos…", de: "Plugin-Aktualisierung wird wiederholt…", fr: "Nouvelle tentative d’actualisation des plugins…", tr: "Eklenti yenileme yeniden deneniyor…", tw: "正在重試重新整理外掛程式…", ko: "플러그인 새로 고침 재시도 중…", uk: "Повторне оновлення плагінів…", pl: "Ponawianie odświeżania wtyczek…").into();
        s.epoch
    };
    let h = hwnd as isize;
    unsafe { InvalidateRect(hwnd, null(), 0) };
    thread::spawn(move || {
        let res = update::retry_plugin_refresh();
        let pending = i18n::install::plugins_refresh_pending();
        let mut s = st.lock().unwrap();
        if s.epoch != ep { s.mutating = false; return; }
        s.busy = false;
        s.mutating = false;
        if res.is_ok() && !pending {
            s.retry_refresh = false;
            s.latest = None;
            s.has_error = false;
            s.status = t!("Плагины обновлены.", "Plugins refreshed.", ar: "تم تحديث الإضافات.", ja: "プラグインを更新しました。", pt: "Plugins atualizados.", zh: "插件已刷新。", cs: "Zásuvné moduly obnoveny.", es: "Complementos actualizados.", de: "Plugins aktualisiert.", fr: "Plugins actualisés.", tr: "Eklentiler yenilendi.", tw: "外掛程式已重新整理。", ko: "플러그인이 새로 고쳐졌습니다.", uk: "Плагіни оновлено.", pl: "Wtyczki odświeżone.").into();
        } else {
            s.retry_refresh = true;
            s.latest = Some(retry_label().into());
            s.has_error = true;
            s.status = res.err().map(|e| i18n::install::friendly_update_error(&e)).unwrap_or_else(|| t!("Обновление плагинов не завершено.", "Plugin refresh is still incomplete.", ar: "لا يزال تحديث الإضافات غير مكتمل.", ja: "プラグインの更新はまだ完了していません。", pt: "A atualização dos plugins ainda está incompleta.", zh: "插件刷新仍未完成。", cs: "Obnovení zásuvných modulů je stále neúplné.", es: "La actualización de complementos sigue incompleta.", de: "Plugin-Aktualisierung weiterhin unvollständig.", fr: "L’actualisation des plugins est toujours incomplète.", tr: "Eklenti yenileme hâlâ eksik.", tw: "外掛程式重新整理仍未完成。", ko: "플러그인 새로 고침이 아직 완료되지 않았습니다.", uk: "Оновлення плагінів не завершено.", pl: "Odświeżanie wtyczek jest nadal niekompletne.").into());
        }
        drop(s);
        super::workers::post(h);
    });
}

fn reset_channel_state(s: &mut State, r: Result<String, String>) -> bool {
    s.epoch = s.epoch.wrapping_add(1);
    s.dev_on = update_channel() == UpdateChannel::Developer;
    s.dev_auto_on = i18n::install::dev_autoupdate_enabled();
    s.dev_notify_on = !i18n::dev_updates::dev_signing_configured() || i18n::install::dev_notify_only_enabled();
    s.dev_build = None;
    s.dev_manifest = None;
    s.dev_zip = None;
    let pending = i18n::install::plugins_refresh_pending();
    s.retry_refresh = pending;
    if pending {
        s.latest = Some(retry_label().into());
        s.has_error = true;
        s.status = match r {
            Ok(_) => pending_status(installed_dev_build().as_ref()),
            Err(e) => format!("{} ({})", pending_status(installed_dev_build().as_ref()), i18n::install::friendly_update_error(&e)),
        };
    } else {
        s.latest = None;
        s.has_error = r.is_err();
        s.status = match r { Ok(m) => m, Err(e) => i18n::install::friendly_update_error(&e) };
    }
    pending
}

fn try_begin_channel_op(busy: &mut bool, epoch: &mut u64) -> Option<u64> {
    if *busy { return None; }
    *busy = true;
    *epoch = epoch.wrapping_add(1);
    Some(*epoch)
}

pub(super) fn handle_dev_toggle(hwnd: HWND, st: Arc<Mutex<State>>) {
    if st.lock().unwrap().busy { return; }
    let currently_dev = update_channel() == UpdateChannel::Developer;
    if !currently_dev {
        if ask(hwnd, &enable_dev_spec()) != BTN_PRIMARY { return; }
        let r = update::set_channel(UpdateChannel::Developer);
        let mut s = st.lock().unwrap();
        let pending = reset_channel_state(&mut s, r);
        let ok = s.dev_on;
        drop(s);
        unsafe { InvalidateRect(hwnd, null(), 0) };
        if ok && !pending { spawn_dev_check(hwnd, st); }
        return;
    }
    if installed_dev_build().is_none() {
        let r = update::set_channel(UpdateChannel::Stable);
        let mut s = st.lock().unwrap();
        reset_channel_state(&mut s, r);
        drop(s);
        unsafe { InvalidateRect(hwnd, null(), 0) };
        return;
    }
    let (ep, prev_status, prev_err) = {
        let mut guard = st.lock().unwrap();
        let s = &mut *guard;
        let Some(ep) = try_begin_channel_op(&mut s.busy, &mut s.epoch) else { return };
        let prev = (s.status.clone(), s.has_error);
        s.has_error = false;
        s.prog_active = false;
        s.status = t!("Получение последней версии Stable…", "Resolving latest Stable release…", ar: "جارٍ تحديد أحدث إصدار مستقر…", ja: "最新の安定版を取得中…", pt: "Obtendo a versão Estável mais recente…", zh: "正在获取最新稳定版版本…", cs: "Zjišťování nejnovější verze Stable…", es: "Obteniendo la última versión Estable…", de: "Neueste Stable-Version wird ermittelt…", fr: "Recherche de la dernière version Stable…", tr: "En son Kararlı sürüm alınıyor…", tw: "正在取得最新穩定版版本…", ko: "최신 안정판 버전 확인 중…", uk: "Отримання останньої версії Stable…", pl: "Pobieranie informacji o najnowszym wydaniu Stable…").into();
        (ep, prev.0, prev.1)
    };
    let h = hwnd as isize;
    unsafe { InvalidateRect(hwnd, null(), 0) };
    thread::spawn(move || {
        let stable_ver = match update::probe_stable_version_readonly() {
            Ok(v) => v,
            Err(e) => {
                let mut s = st.lock().unwrap();
                if s.epoch == ep {
                    s.busy = false;
                    s.has_error = true;
                    s.status = e;
                }
                drop(s);
                super::workers::post(h);
                return;
            }
        };
        let res = match ask_on_ui(h as HWND, stable_restore_spec(&stable_ver)) {
            BTN_PRIMARY => {
                {
                    let mut s = st.lock().unwrap();
                    if s.epoch == ep {
                        s.mutating = true;
                        s.prog_active = true;
                        s.prog_pct = 15;
                        s.prog_label = tf!("Восстановление Stable {stable_ver}…", "Restoring Stable {stable_ver}…", ar: "جارٍ استعادة الإصدار المستقر {stable_ver}…", ja: "安定版 {stable_ver} を復元中…", pt: "Restaurando Estável {stable_ver}…", zh: "正在恢复稳定版 {stable_ver}…", cs: "Obnovování Stable {stable_ver}…", es: "Restaurando Estable {stable_ver}…", de: "Stable {stable_ver} wird wiederhergestellt…", fr: "Restauration de Stable {stable_ver}…", tr: "Kararlı {stable_ver} geri yükleniyor…", tw: "正在還原穩定版 {stable_ver}…", ko: "안정판 {stable_ver} 복원 중…", uk: "Відновлення Stable {stable_ver}…", pl: "Przywracanie Stable {stable_ver}…");
                        s.status = s.prog_label.clone();
                    }
                }
                super::workers::post(h);
                update::return_to_stable(&stable_ver)
            }
            BTN_SECONDARY => {
                { let mut s = st.lock().unwrap(); if s.epoch == ep { s.mutating = true; } }
                update::wait_for_next_stable(&stable_ver)
            }
            _ => {
                let mut s = st.lock().unwrap();
                if s.epoch == ep {
                    s.busy = false;
                    s.mutating = false;
                    s.prog_active = false;
                    s.has_error = prev_err;
                    s.status = prev_status;
                }
                drop(s);
                super::workers::post(h);
                return;
            }
        };
        let mut s = st.lock().unwrap();
        if s.epoch == ep {
            s.busy = false;
            s.mutating = false;
            s.prog_active = false;
            reset_channel_state(&mut s, res);
        } else {
            s.mutating = false;
        }
        drop(s);
        super::workers::post(h);
    });
}
