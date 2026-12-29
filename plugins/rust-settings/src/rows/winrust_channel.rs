//! Developer update channel UI state, dialogs, anonymous checks, and unelevated GCM downloads in WinRust Settings.
use super::*;
use super::winrust_apply::{ElevatedErr, run_elevated_hidden};
use super::winrust_channel_io::{GIT_DOWNLOAD_URL, ask_settings, ask_settings_from_worker, begin_channel_op, channel_op_busy, resolve_latest_stable_readonly};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use winrust_common::dev_updates::{Arch, AuthMode, DevBuild, DevError, SystemCmdRunner, WinHttpClient, discover_latest, download_and_verify, enable_dev_spec, gcm_missing_spec, gcm_signin_spec, request_token, stable_restore_spec};
use winrust_common::dialog::{BTN_PRIMARY, BTN_SECONDARY};
use winrust_common::install::{DevUpdateDecision, UpdateChannel, compare_dev_build, dev_downloads_dir, installed_dev_build, plugins_refresh_pending, read_dev_update_state, update_channel, write_dev_update_state};

#[derive(Clone, Default)]
pub(super) struct DevUiState {
    pub(super) busy: bool,
    pub(super) is_error: bool,
    pub(super) needs_git: bool,
    pub(super) signed_verified: bool,
    pub(super) available: Option<DevBuild>,
    pub(super) downloaded_zip: Option<PathBuf>,
    pub(super) prog_label: Option<String>,
    pub(super) prog_pct: u8,
    pub(super) note: String,
    pub(super) epoch: u64,
}

pub(super) static DEV_STATE: std::sync::Mutex<Option<DevUiState>> = std::sync::Mutex::new(None);
static DEV_EPOCH: AtomicU64 = AtomicU64::new(1);

pub(super) fn bump_epoch() -> u64 { DEV_EPOCH.fetch_add(1, Ordering::AcqRel) + 1 }
pub(super) fn current_epoch() -> u64 { DEV_EPOCH.load(Ordering::Acquire) }
fn now_secs() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

pub(super) fn current_dev_ui() -> DevUiState {
    if let Some(st) = DEV_STATE.lock().unwrap().clone() {
        return st;
    }
    let saved = read_dev_update_state();
    let note = if let Some(short) = saved.note.strip_prefix("Commit ").and_then(|s| s.strip_suffix(" available")) {
        tf!("Доступна сборка: Commit {short}", "Available: Commit {short}", ar: "متوفر: Commit {short}", ja: "利用可能: Commit {short}", pt: "Disponível: Commit {short}", zh: "可用：Commit {short}", cs: "K dispozici: Commit {short}", es: "Disponible: Commit {short}", de: "Verfügbar: Commit {short}", fr: "Disponible : Commit {short}", tr: "Mevcut: Commit {short}", tw: "可用建置：Commit {short}", ko: "사용 가능: Commit {short}", uk: "Доступно: Commit {short}", pl: "Dostępna: Commit {short}")
    } else {
        winrust_common::dev_updates::progress_label(&saved.note).to_owned()
    };
    DevUiState { note, ..Default::default() }
}

pub(super) fn invalidate_dev_state() {
    bump_epoch();
    *DEV_STATE.lock().unwrap() = None;
}

/// Checks `busy` BEFORE bumping `epoch` so rapid clicks never invalidate an active worker.
fn begin_dev_check(slot: &mut Option<DevUiState>, epoch: &AtomicU64) -> Option<u64> {
    if slot.as_ref().is_some_and(|s| s.busy) { return None; }
    let ep = epoch.fetch_add(1, Ordering::AcqRel) + 1;
    *slot = Some(DevUiState { busy: true, epoch: ep, note: t!("Поиск сборок разработчика…", "Checking for developer builds…", ar: "جارٍ البحث عن إصدارات المطورين…", ja: "開発者ビルドを確認中…", pt: "Verificando builds de desenvolvedor…", zh: "正在检查开发者构建…", cs: "Kontrola vývojářských sestavení…", es: "Buscando compilaciones de desarrollador…", de: "Suche nach Entwickler-Builds…", fr: "Recherche de versions de développement…", tr: "Geliştirici derlemeleri denetleniyor…", tw: "正在檢查開發者建置…", ko: "개발자 빌드 확인 중…", uk: "Пошук збірок розробника…", pl: "Sprawdzanie kompilacji deweloperskich…").into(), ..Default::default() });
    Some(ep)
}

pub(super) fn winrust_dev_channel_on() -> Option<bool> {
    winrust_common::install::self_exe().is_file().then(|| update_channel() == UpdateChannel::Developer)
}

pub(crate) fn handle_dev_notice() {
    use winrust_common::install::DevLaunchPlan;
    match winrust_common::install::resolve_dev_action(update_channel(), plugins_refresh_pending()) {
        DevLaunchPlan::OpenDevRecovery => {
            *DEV_STATE.lock().unwrap() = Some(DevUiState { is_error: true, epoch: bump_epoch(), note: super::winrust_channel_io::pending_note(), ..Default::default() });
            ping();
        }
        DevLaunchPlan::OpenDevCheck => check_dev_builds_anon(),
        DevLaunchPlan::OpenStableUpdates => note(super::winrust_channel_io::stale_notice_note()),
    }
}

pub(crate) fn check_dev_builds_anon() {
    if channel_op_busy() { return; }
    let ep = {
        let mut g = DEV_STATE.lock().unwrap();
        let Some(ep) = begin_dev_check(&mut g, &DEV_EPOCH) else { return };
        ep
    };
    ping();
    std::thread::spawn(move || {
        let Some(arch) = Arch::current() else {
            finish_dev_check(ep, Err(DevError::UnsupportedArch), None);
            return;
        };
        let res = match winrust_common::dev_updates::probe_signed_dev(arch) {
            Ok(Some(m)) => Ok((DevBuild {
                run_id: m.run_id, run_number: m.run_number, arch: m.arch, download_url: m.asset_url(),
                commit_sha: m.commit_sha, artifact_id: 0, artifact_name: m.asset_name,
                size_bytes: 0, sha256: m.sha256, expires_at: None,
            }, true)),
            Ok(None) => discover_latest(arch, &WinHttpClient).map(|b| (b, false)),
            Err(e) => Err(DevError::InvalidResponse(e)),
        };
        let installed = installed_dev_build();
        finish_dev_check(ep, res, installed);
    });
}

fn finish_dev_check(ep: u64, res: Result<(DevBuild, bool), DevError>, installed: Option<winrust_common::install::DevBuildIdentity>) {
    if ep != current_epoch() {
        return; // discard stale result from a previous channel
    }
    let next = match res {
        Ok((b, signed_verified)) => match compare_dev_build(installed.as_ref(), &b) {
            DevUpdateDecision::UpdateAvailable => {
                let short = b.short_sha().to_string();
                let _ = winrust_common::install::write_dev_update_state_signed(now_secs(), Some(&b), signed_verified, &format!("Commit {short} available"));
                DevUiState {
                    available: Some(b), signed_verified,
                    epoch: ep,
                    note: tf!("Доступна сборка: Commit {short}", "Available: Commit {short}", ar: "متوفر: Commit {short}", ja: "利用可能: Commit {short}", pt: "Disponível: Commit {short}", zh: "可用：Commit {short}", cs: "K dispozici: Commit {short}", es: "Disponible: Commit {short}", de: "Verfügbar: Commit {short}", fr: "Disponible : Commit {short}", tr: "Mevcut: Commit {short}", tw: "可用建置：Commit {short}", ko: "사용 가능: Commit {short}", uk: "Доступно: Commit {short}", pl: "Dostępna: Commit {short}"),
                    ..Default::default()
                }
            }
            DevUpdateDecision::UpToDate | DevUpdateDecision::DowngradeRefused => {
                if plugins_refresh_pending() {
                    let _ = write_dev_update_state(now_secs(), None, "Plugin refresh pending");
                    DevUiState { is_error: true, epoch: ep, note: super::winrust_channel_io::pending_note(), ..Default::default() }
                } else {
                    let _ = write_dev_update_state(now_secs(), None, "Up to date");
                    DevUiState { epoch: ep, note: t!("Установлена последняя сборка разработчика", "Already on the latest developer build", ar: "لديك بالفعل أحدث إصدار للمطورين", ja: "すでに最新の開発者ビルドです", pt: "Já está na build de desenvolvedor mais recente", zh: "已是最新开发者构建", cs: "Již máte nejnovější vývojářské sestavení", es: "Ya tienes la última compilación de desarrollador", de: "Bereits auf dem neuesten Entwickler-Build", fr: "Vous utilisez déjà la dernière version de développement", tr: "Zaten en son geliştirici derlemesindesiniz", tw: "已是最新開發者建置", ko: "이미 최신 개발자 빌드입니다", uk: "Установлено останню збірку розробника", pl: "Masz już najnowszą kompilację deweloperską").into(), ..Default::default() }
                }
            }
        },
        Err(e) => {
            let msg = e.message();
            let _ = write_dev_update_state(now_secs(), None, &msg);
            DevUiState { is_error: true, needs_git: matches!(e, DevError::GitMissing | DevError::GcmMissing), epoch: ep, note: msg, ..Default::default() }
        }
    };
    *DEV_STATE.lock().unwrap() = Some(next);
    ping();
}

pub(crate) fn download_dev_build(hwnd: HWND) {
    let Some(_guard) = begin_channel_op() else { return };
    let build = {
        let mut g = DEV_STATE.lock().unwrap();
        let Some(st) = g.as_mut() else { return };
        if st.busy || st.signed_verified { return; }
        let Some(b) = st.available.clone() else { return };
        st.busy = true;
        st.is_error = false;
        st.needs_git = false;
        st.note = t!("Проверка входа в GitHub (GCM)…", "Checking GitHub sign-in (GCM)…", ar: "جارٍ التحقق من تسجيل الدخول إلى GitHub (GCM)…", ja: "GitHub サインインを確認中 (GCM)…", pt: "Verificando login no GitHub (GCM)…", zh: "正在检查 GitHub 登录状态 (GCM)…", cs: "Kontrola přihlášení k GitHubu (GCM)…", es: "Comprobando sesión de GitHub (GCM)…", de: "GitHub-Anmeldung wird geprüft (GCM)…", fr: "Vérification de la connexion GitHub (GCM)…", tr: "GitHub oturumu denetleniyor (GCM)…", tw: "正在檢查 GitHub 登入狀態 (GCM)…", ko: "GitHub 로그인 확인 중 (GCM)…", uk: "Перевірка входу в GitHub (GCM)…", pl: "Sprawdzanie logowania GitHub (GCM)…").into();
        b
    };
    let ep = bump_epoch();
    if let Some(st) = DEV_STATE.lock().unwrap().as_mut() { st.epoch = ep; }
    ping();
    let h = hwnd as isize;
    std::thread::spawn(move || {
        let _guard = _guard;
        let runner = SystemCmdRunner;
        let tok = match request_token(AuthMode::ExistingOnly, &runner) {
            Ok(t) => Ok(t),
            Err(DevError::AuthRequired) => {
                if ask_settings_from_worker(h as HWND, gcm_signin_spec()) == BTN_PRIMARY {
                    request_token(AuthMode::AllowInteractive, &runner)
                } else {
                    Err(DevError::AuthCancelled)
                }
            }
            Err(e) => Err(e),
        };
        let next = match tok {
            Ok(token) => {
                if ep == current_epoch() {
                    if let Some(st) = DEV_STATE.lock().unwrap().as_mut() {
                        st.note = t!("Загрузка и проверка SHA-256 архива…", "Downloading and verifying archive SHA-256…", ar: "جارٍ التنزيل والتحقق من SHA-256 للأرشيف…", ja: "アーカイブをダウンロードして SHA-256 を検証中…", pt: "Baixando e verificando SHA-256 do arquivo…", zh: "正在下载并校验压缩包 SHA-256…", cs: "Stahování a ověřování SHA-256 archivu…", es: "Descargando y verificando SHA-256 del archivo…", de: "Archiv wird heruntergeladen und SHA-256 geprüft…", fr: "Téléchargement et vérification SHA-256 de l’archive…", tr: "Arşiv indiriliyor ve SHA-256 doğrulanıyor…", tw: "正在下載並驗證壓縮檔 SHA-256…", ko: "아카이브 다운로드 및 SHA-256 검증 중…", uk: "Завантаження та перевірка SHA-256 архіву…", pl: "Pobieranie i weryfikacja SHA-256 archiwum…").into();
                    }
                    ping();
                }
                match download_and_verify(&build, &dev_downloads_dir(), &WinHttpClient, &token) {
                    Ok(art) => DevUiState {
                        available: Some(build),
                        downloaded_zip: Some(art.zip_path),
                        epoch: ep,
                        note: t!("Архив проверен (SHA-256). Нажмите «Всё равно установить» для установки этой неподписанной сборки.", "Archive verified (SHA-256). Click Install anyway to verify and install this unsigned build.", ar: "تم التحقق من الأرشيف (SHA-256). انقر على التثبيت على أي حال لتثبيت هذا الإصدار غير الموقّع.", ja: "アーカイブを検証しました (SHA-256)。「そのままインストール」を押してこの未署名ビルドをインストールしてください。", pt: "Arquivo verificado (SHA-256). Clique em Instalar mesmo assim para instalar esta build não assinada.", zh: "压缩包已验证 (SHA-256)。点击“仍然安装”以验证并安装此未签名构建。", cs: "Archiv ověřen (SHA-256). Kliknutím na Přesto nainstalovat nainstalujete toto nepodepsané sestavení.", es: "Archivo verificado (SHA-256). Pulsa Instalar de todos modos para verificar e instalar esta compilación sin firmar.", de: "Archiv geprüft (SHA-256). Klicken Sie auf „Trotzdem installieren“, um diesen unsignierten Build zu installieren.", fr: "Archive vérifiée (SHA-256). Cliquez sur Installer quand même pour installer cette version non signée.", tr: "Arşiv doğrulandı (SHA-256). Bu imzasız derlemeyi yüklemek için Yine de yükle’ye tıklayın.", tw: "壓縮檔已驗證 (SHA-256)。按一下「仍然安裝」以驗證並安裝此未簽章建置。", ko: "아카이브가 검증되었습니다(SHA-256). 계속 설치를 클릭해 이 미서명 빌드를 설치하세요.", uk: "Архів перевірено (SHA-256). Натисніть «Все одно встановити», щоб встановити цю непідписану збірку.", pl: "Archiwum zweryfikowane (SHA-256). Kliknij Zainstaluj mimo to, aby zweryfikować i zainstalować tę niepodpisaną kompilację.").into(),
                        ..Default::default()
                    },
                    Err(e) => DevUiState { is_error: true, available: Some(build), epoch: ep, note: e.message(), ..Default::default() },
                }
            }
            Err(e) => {
                if matches!(e, DevError::GitMissing | DevError::GcmMissing)
                    && ask_settings_from_worker(h as HWND, gcm_missing_spec(matches!(e, DevError::GitMissing))) == BTN_PRIMARY
                {
                    super::winrust_channel_io::open_dev_url(GIT_DOWNLOAD_URL);
                }
                DevUiState {
                    is_error: !matches!(e, DevError::AuthCancelled),
                    needs_git: matches!(e, DevError::GitMissing | DevError::GcmMissing),
                    available: Some(build),
                    epoch: ep,
                    note: e.message(),
                    ..Default::default()
                }
            },
        };
        if ep == current_epoch() {
            *DEV_STATE.lock().unwrap() = Some(next);
            ping();
        }
    });
}

pub(crate) fn toggle_dev_channel(hwnd: HWND) {
    let exe = winrust_common::install::self_exe();
    if !exe.is_file() { return; }
    let Some(guard) = begin_channel_op() else { return };
    if update_channel() != UpdateChannel::Developer {
        if ask_settings(hwnd, &enable_dev_spec()) != BTN_PRIMARY { return; }
        super::winrust_updates::clear_wr_check();
        invalidate_dev_state();
        std::thread::spawn(move || {
            let ok = matches!(run_elevated_hidden(&exe, "autoupdate channel dev"), Ok(0));
            drop(guard);
            if ok { check_dev_builds_anon(); }
            ping();
        });
        return;
    }
    if installed_dev_build().is_none() {
        super::winrust_updates::clear_wr_check();
        invalidate_dev_state();
        std::thread::spawn(move || { let _guard = guard; let _ = run_elevated_hidden(&exe, "autoupdate channel stable"); ping(); });
        return;
    }
    let h = hwnd as isize;
    std::thread::spawn(move || {
        let _guard = guard;
        let stable_ver = match resolve_latest_stable_readonly() {
            Ok(v) => v,
            Err(e) => { *DEV_STATE.lock().unwrap() = Some(DevUiState { is_error: true, epoch: current_epoch(), note: e, ..Default::default() }); ping(); return; }
        };
        let args = match ask_settings_from_worker(h as HWND, stable_restore_spec(&stable_ver)) {
            BTN_PRIMARY => format!("autoupdate return-stable {stable_ver}"),
            BTN_SECONDARY => format!("autoupdate channel wait-stable {stable_ver}"),
            _ => return,
        };
        super::winrust_updates::clear_wr_check();
        let ep = bump_epoch();
        *DEV_STATE.lock().unwrap() = Some(DevUiState { busy: true, epoch: ep, note: t!("Переключение канала…", "Switching channel…", ar: "جارٍ تبديل القناة…", ja: "チャンネルを切り替え中…", pt: "Alternando canal…", zh: "正在切换频道…", cs: "Přepínání kanálu…", es: "Cambiando de canal…", de: "Kanal wird gewechselt…", fr: "Changement de canal…", tr: "Kanal değiştiriliyor…", tw: "正在切換頻道…", ko: "채널 전환 중…", uk: "Перемикання каналу…", pl: "Przełączanie kanału…").into(), ..Default::default() });
        ping();
        let res = run_elevated_hidden(&exe, &args);
        let next = match res {
            Ok(0) => DevUiState { epoch: ep, note: t!("Канал обновлён.", "Channel updated.", ar: "تم تحديث القناة.", ja: "チャンネルを更新しました。", pt: "Canal atualizado.", zh: "已更新频道。", cs: "Kanál aktualizován.", es: "Canal actualizado.", de: "Kanal aktualisiert.", fr: "Canal mis à jour.", tr: "Kanal güncellendi.", tw: "已更新頻道設定。", ko: "채널이 업데이트되었습니다.", uk: "Канал оновлено.", pl: "Kanał zaktualizowany.").into(), ..Default::default() },
            Err(ElevatedErr::Canceled) => DevUiState { epoch: ep, note: t!("Переключение отменено.", "Channel change canceled.", ar: "أُلغي تغيير القناة.", ja: "チャンネル変更をキャンセルしました。", pt: "Mudança de canal cancelada.", zh: "已取消切换频道。", cs: "Změna kanálu zrušena.", es: "Cambio de canal cancelado.", de: "Kanalwechsel abgebrochen.", fr: "Changement de canal annulé.", tr: "Kanal değişikliği iptal edildi.", tw: "已取消切換頻道。", ko: "채널 변경이 취소되었습니다.", uk: "Перемикання скасовано.", pl: "Anulowano zmianę kanału.").into(), ..Default::default() },
            _ => DevUiState { is_error: true, epoch: ep, note: t!("Не удалось переключить канал.", "Could not switch update channel.", ar: "تعذّر تبديل قناة التحديث.", ja: "更新チャンネルを切り替えられませんでした。", pt: "Não foi possível alternar o canal.", zh: "无法切换更新频道。", cs: "Nelze přepnout kanál aktualizací.", es: "No se pudo cambiar el canal de actualización.", de: "Update-Kanal konnte nicht gewechselt werden.", fr: "Impossible de changer le canal de mise à jour.", tr: "Güncelleme kanalı değiştirilemedi.", tw: "無法切換更新頻道。", ko: "업데이트 채널을 전환할 수 없습니다.", uk: "Не вдалося перемкнути канал.", pl: "Nie udało się przełączyć kanału aktualizacji.").into(), ..Default::default() },
        };
        *DEV_STATE.lock().unwrap() = Some(next);
        ping();
    });
}

pub(crate) fn retry_dev_plugin_refresh() {
    let exe = winrust_common::install::self_exe();
    if !exe.is_file() { return; }
    let Some(guard) = begin_channel_op() else { return };
    if DEV_STATE.lock().unwrap().as_ref().is_some_and(|s| s.busy) { return; }
    let has_pending_stable = winrust_common::install::read_pending_stable_entry_in(&winrust_common::install::home()).is_some();
    let me = std::env::current_exe().ok();
    let ep = bump_epoch();
    *DEV_STATE.lock().unwrap() = Some(DevUiState { busy: true, epoch: ep, note: t!("Повторное обновление плагинов…", "Retrying plugin refresh…", ar: "إعادة محاولة تحديث الإضافات…", ja: "プラグイン更新を再試行中…", pt: "Tentando atualizar plugins novamente…", zh: "正在重试刷新插件…", cs: "Opakování obnovení zásuvných modulů…", es: "Reintentando actualizar complementos…", de: "Plugin-Aktualisierung wird wiederholt…", fr: "Nouvelle tentative d’actualisation des plugins…", tr: "Eklenti yenileme yeniden deneniyor…", tw: "正在重試重新整理外掛程式…", ko: "플러그인 새로 고침 재시도 중…", uk: "Повторне оновлення плагінів…", pl: "Ponawianie odświeżania wtyczek…").into(), ..Default::default() });
    ping();
    std::thread::spawn(move || {
        let _guard = guard;
        let res = match me.as_deref() {
            Some(cur) => {
                let (target, args) = super::winrust_channel_io::retry_elevation_target(&exe, cur, has_pending_stable);
                run_elevated_hidden(target, args)
            }
            None if !has_pending_stable => run_elevated_hidden(&exe, "autoupdate apply"),
            None => Err(ElevatedErr::Failed),
        };
        let next = match (res, plugins_refresh_pending()) {
            (Ok(0), false) => {
                let _ = write_dev_update_state(now_secs(), None, "Up to date");
                DevUiState { epoch: ep, note: t!("Плагины обновлены.", "Plugins refreshed.", ar: "تم تحديث الإضافات.", ja: "プラグインを更新しました。", pt: "Plugins atualizados.", zh: "插件已刷新。", cs: "Zásuvné moduly obnoveny.", es: "Complementos actualizados.", de: "Plugins aktualisiert.", fr: "Plugins actualisés.", tr: "Eklentiler yenilendi.", tw: "外掛程式已重新整理。", ko: "플러그인이 새로 고쳐졌습니다.", uk: "Плагіни оновлено.", pl: "Wtyczki odświeżone.").into(), ..Default::default() }
            }
            (Err(ElevatedErr::Canceled), _) => DevUiState { is_error: true, epoch: ep, note: t!("Повтор отменён. Обновление плагинов всё ещё не завершено.", "Retry canceled. Plugin refresh is still incomplete.", ar: "أُلغيت إعادة المحاولة. لا يزال تحديث الإضافات غير مكتمل.", ja: "再試行をキャンセルしました。プラグインの更新はまだ完了していません。", pt: "Tentativa cancelada. A atualização dos plugins continua incompleta.", zh: "已取消重试，插件刷新仍未完成。", cs: "Opakování zrušeno. Obnovení zásuvných modulů je stále neúplné.", es: "Reintento cancelado. La actualización de complementos sigue incompleta.", de: "Wiederholung abgebrochen. Plugin-Aktualisierung ist weiterhin unvollständig.", fr: "Nouvelle tentative annulée. L’actualisation des plugins est toujours incomplète.", tr: "Yeniden deneme iptal edildi. Eklenti yenileme hâlâ eksik.", tw: "已取消重試，外掛程式重新整理仍未完成。", ko: "재시도가 취소되었습니다. 플러그인 새로 고침이 아직 완료되지 않았습니다.", uk: "Повтор скасовано. Оновлення плагінів усе ще не завершено.", pl: "Ponowienie anulowane. Odświeżanie wtyczek jest nadal niekompletne.").into(), ..Default::default() },
            _ => DevUiState { is_error: true, epoch: ep, note: t!("Обновление плагинов не завершено — повторите попытку.", "Plugin refresh is still incomplete — retry again.", ar: "لا يزال تحديث الإضافات غير مكتمل — أعد المحاولة.", ja: "プラグインの更新はまだ完了していません。再試行してください。", pt: "A atualização dos plugins ainda está incompleta — tente novamente.", zh: "插件刷新仍未完成，请重试。", cs: "Obnovení zásuvných modulů je stále neúplné — zkuste to znovu.", es: "La actualización de complementos sigue incompleta; inténtalo de nuevo.", de: "Plugin-Aktualisierung weiterhin unvollständig — bitte erneut versuchen.", fr: "L’actualisation des plugins est toujours incomplète — réessayez.", tr: "Eklenti yenileme hâlâ eksik — tekrar deneyin.", tw: "外掛程式重新整理仍未完成，請再試一次。", ko: "플러그인 새로 고침이 아직 완료되지 않았습니다. 다시 시도하세요.", uk: "Оновлення плагінів не завершено — повторіть спробу.", pl: "Odświeżanie wtyczek jest nadal niekompletne — spróbuj ponownie.").into(), ..Default::default() },
        };
        if ep == current_epoch() { *DEV_STATE.lock().unwrap() = Some(next); ping(); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rapid_repeated_dev_checks_do_not_invalidate_active_worker() {
        let mut slot = None;
        let epoch = AtomicU64::new(1);
        let ep1 = begin_dev_check(&mut slot, &epoch).expect("first starts");
        assert_eq!(begin_dev_check(&mut slot, &epoch), None, "second ignored while busy");
        assert_eq!(epoch.load(Ordering::Acquire), ep1, "epoch must not advance while busy");
        assert_eq!(slot.as_ref().map(|s| (s.busy, s.epoch)), Some((true, ep1)));
    }
}
