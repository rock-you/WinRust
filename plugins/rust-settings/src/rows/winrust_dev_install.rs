//! Dedicated Developer Updates section, signed/unsigned installation, and live progress polling in Settings.
use super::*;
use super::winrust_apply::{ElevatedErr, run_elevated_hidden};
use super::winrust_channel::{DEV_STATE, DevUiState, bump_epoch, current_epoch};
use super::winrust_channel_io::{begin_channel_op, channel_op_busy};
use std::path::Path;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use winrust_common::dev_updates::{DevBuild, DevError, dev_signing_configured, is_valid_commit_sha};
use winrust_common::install::{dev_autoupdate_enabled, dev_notify_only_enabled, installed_dev_build, plugins_refresh_pending, read_dev_progress, read_dev_update_state, self_exe};

pub(crate) fn winrust_dev_auto_on() -> Option<bool> {
    self_exe().is_file().then(dev_autoupdate_enabled)
}

pub(crate) fn winrust_dev_notify_on() -> Option<bool> {
    self_exe().is_file().then(|| !dev_signing_configured() || dev_notify_only_enabled())
}

pub(crate) fn set_dev_autoupdate(on: bool) {
    run_winrust(if on { "autoupdate dev-auto on" } else { "autoupdate dev-auto off" });
}

pub(crate) fn set_dev_notify_only(on: bool) {
    if !dev_signing_configured() {
        note(DevError::SigningKeyMissing.message());
        return;
    }
    run_winrust(if on { "autoupdate dev-notify on" } else { "autoupdate dev-notify off" });
}

pub(super) fn signed_install_args(sha: &str, run_id: u64) -> Option<String> {
    (is_valid_commit_sha(sha) && run_id > 0)
        .then(|| format!("autoupdate dev-apply {} {run_id}", sha.to_ascii_lowercase()))
}

pub(super) fn unsigned_install_args(zip: &Path, sha: &str, run_id: u64, artifact_id: u64) -> Option<String> {
    let p = zip.to_str()?.trim();
    if p.is_empty() || !is_valid_commit_sha(sha) || run_id == 0 || artifact_id == 0 { return None; }
    if p.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n' || b == b'"') { return None; }
    Some(format!("autoupdate dev-install-unsigned \"{p}\" {} {run_id} {artifact_id}", sha.to_ascii_lowercase()))
}

fn spawn_elevated_dev_install(args: String, expected_sha: String, signed_verified: bool, avail: Option<DevBuild>, zip: Option<std::path::PathBuf>) {
    let exe = self_exe();
    if !exe.is_file() { return; }
    let Some(guard) = begin_channel_op() else { return };
    let ep = bump_epoch();
    let start_label = t!("Подготовка установки…", "Preparing installation…", ar: "جارٍ تجهيز التثبيت…", ja: "インストールを準備中…", pt: "Preparando instalação…", zh: "正在准备安装…", cs: "Příprava instalace…", es: "Preparando la instalación…", de: "Installation wird vorbereitet…", fr: "Préparation de l’installation…", tr: "Kurulum hazırlanıyor…", tw: "正在準備安裝…", ko: "설치 준비 중…", uk: "Підготовка встановлення…", pl: "Przygotowywanie instalacji…").to_string();
    *DEV_STATE.lock().unwrap() = Some(DevUiState {
        busy: true, signed_verified, available: avail.clone(), downloaded_zip: zip.clone(),
        prog_label: Some(start_label.clone()), prog_pct: 5, note: start_label, epoch: ep, ..Default::default()
    });
    ping();
    let done = Arc::new(AtomicBool::new(false));
    let done_p = done.clone();
    std::thread::spawn(move || {
        while !done_p.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if done_p.load(Ordering::Acquire) || ep != current_epoch() { break; }
            let pr = read_dev_progress();
            if pr.active {
                if let Some(st) = DEV_STATE.lock().unwrap().as_mut() {
                    st.prog_pct = pr.pct;
                    if !pr.stage.is_empty() { st.note = winrust_common::dev_updates::progress_label(&pr.stage).into(); st.prog_label = Some(st.note.clone()); }
                }
                ping();
            }
        }
    });
    std::thread::spawn(move || {
        let _guard = guard;
        let code = run_elevated_hidden(&exe, &args);
        done.store(true, Ordering::Release);
        let pr = read_dev_progress();
        let pending = plugins_refresh_pending();
        let installed_ok = !pending && installed_dev_build().is_some_and(|id| id.commit_sha.eq_ignore_ascii_case(&expected_sha));
        let next = match code {
            Ok(0) if installed_ok => DevUiState {
                prog_pct: 100, epoch: ep,
                note: t!("Сборка разработчика установлена.", "Developer build installed.", ar: "تم تثبيت إصدار المطورين.", ja: "開発者ビルドをインストールしました。", pt: "Build de desenvolvedor instalada.", zh: "开发者构建已安装。", cs: "Vývojářské sestavení nainstalováno.", es: "Compilación de desarrollador instalada.", de: "Entwickler-Build installiert.", fr: "Version de développement installée.", tr: "Geliştirici derlemesi yüklendi.", tw: "開發者建置已安裝完成。", ko: "개발자 빌드가 설치되었습니다.", uk: "Збірку розробника встановлено.", pl: "Zainstalowano kompilację deweloperską.").into(),
                ..Default::default()
            },
            Err(ElevatedErr::Canceled) => DevUiState {
                is_error: true, signed_verified, available: avail, downloaded_zip: zip, epoch: ep,
                note: t!("Установка отменена.", "Installation canceled.", ar: "أُلغي التثبيت.", ja: "インストールがキャンセルされました。", pt: "Instalação cancelada.", zh: "已取消安装。", cs: "Instalace zrušena.", es: "Instalación cancelada.", de: "Installation abgebrochen.", fr: "Installation annulée.", tr: "Kurulum iptal edildi.", tw: "已取消安裝。", ko: "설치가 취소되었습니다.", uk: "Встановлення скасовано.", pl: "Anulowano instalację.").into(),
                ..Default::default()
            },
            _ => DevUiState {
                is_error: true, signed_verified, available: avail, downloaded_zip: zip, epoch: ep,
                note: pr.error.map(|e| winrust_common::dev_updates::progress_label(&e).to_owned()).unwrap_or_else(|| if pending { super::winrust_channel_io::pending_note() } else { t!("Не удалось установить сборку разработчика.", "Could not install developer build.", ar: "تعذّر تثبيت إصدار المطورين.", ja: "開発者ビルドをインストールできませんでした。", pt: "Não foi possível instalar a build de desenvolvedor.", zh: "无法安装开发者构建。", cs: "Nelze nainstalovat vývojářské sestavení.", es: "No se pudo instalar la compilación de desarrollador.", de: "Entwickler-Build konnte nicht installiert werden.", fr: "Impossible d’installer la version de développement.", tr: "Geliştirici derlemesi yüklenemedi.", tw: "無法安裝開發者建置。", ko: "개발자 빌드를 설치할 수 없습니다.", uk: "Не вдалося встановити збірку розробника.", pl: "Nie udało się zainstalować kompilacji deweloperskiej.").into() }),
                ..Default::default()
            },
        };
        if ep == current_epoch() { *DEV_STATE.lock().unwrap() = Some(next); ping(); }
    });
}

pub(crate) fn install_signed_dev(sha: String, run_id: u64) {
    if !dev_signing_configured() { note(DevError::SigningKeyMissing.message()); return; }
    let Some(args) = signed_install_args(&sha, run_id) else { return };
    let Some(build) = DEV_STATE.lock().unwrap().as_ref()
        .filter(|s| s.signed_verified && !s.busy)
        .and_then(|s| s.available.clone())
        .filter(|b| b.commit_sha == sha && b.run_id == run_id) else { return };
    spawn_elevated_dev_install(args, sha, true, Some(build), None);
}

pub(crate) fn install_unsigned_dev(_hwnd: HWND) {
    let (build, zip) = {
        let g = DEV_STATE.lock().unwrap();
        let Some(s) = g.as_ref() else { return };
        if s.busy || s.signed_verified || channel_op_busy() { return; }
        let (Some(b), Some(z)) = (s.available.clone(), s.downloaded_zip.clone()) else { return };
        (b, z)
    };
    if !zip.is_file() { return; }
    // `WinRust.exe autoupdate dev-install-unsigned` enforces per-build interactive confirmation after re-verifying metadata & SHA-256.
    let Some(args) = unsigned_install_args(&zip, &build.commit_sha, build.run_id, build.artifact_id) else { return };
    spawn_elevated_dev_install(args, build.commit_sha.clone(), false, Some(build), Some(zip));
}

fn short_commit(s: &str) -> &str {
    s.get(..7).unwrap_or(s)
}

pub(super) fn developer_section_rows(dev_st: &DevUiState, pending: bool, installed_row: Row) -> Vec<Row> {
    let key_ready = dev_signing_configured();
    let saved = read_dev_update_state();
    let latest_txt = match dev_st.available.as_ref().map(DevBuild::short_sha).or_else(|| saved.commit_sha.as_deref().map(short_commit)) {
        Some(short) => format!("Commit {short}"),
        None => t!("Нет обновлений", "Up to date", ar: "لا توجد تحديثات", ja: "最新です", pt: "Atualizado", zh: "已是最新", cs: "Aktuální", es: "Al día", de: "Aktuell", fr: "À jour", tr: "Güncel", tw: "已是最新", ko: "최신 상태", uk: "Немає оновлень", pl: "Aktualne").into(),
    };
    let signed_verified = key_ready && dev_st.signed_verified && dev_st.available.is_some();
    let verify_txt = if key_ready && dev_st.available.is_none() {
        "—"
    } else if signed_verified {
        t!("Подписано (Ed25519)", "Signed (Ed25519)", ar: "موقّع (Ed25519)", ja: "署名済み (Ed25519)", pt: "Assinado (Ed25519)", zh: "已签名 (Ed25519)", cs: "Podepsáno (Ed25519)", es: "Firmado (Ed25519)", de: "Signiert (Ed25519)", fr: "Signé (Ed25519)", tr: "İmzalı (Ed25519)", tw: "已簽章 (Ed25519)", ko: "서명됨 (Ed25519)", uk: "Підписано (Ed25519)", pl: "Podpisano (Ed25519)")
    } else if !key_ready {
        t!("Без подписи — ключ подписи не настроен", "Unsigned — signing key not configured", ar: "غير موقّع — مفتاح التوقيع غير مهيأ", ja: "未署名 — 署名キーが未設定", pt: "Não assinado — chave não configurada", zh: "未签名 — 未配置签名密钥", cs: "Nepodepsáno — podpisový klíč není nastaven", es: "Sin firmar — clave no configurada", de: "Unsigniert — Signaturschlüssel fehlt", fr: "Non signé — clé non configurée", tr: "İmzasız — imza anahtarı yok", tw: "未簽章 — 尚未設定簽章金鑰", ko: "미서명 — 서명 키가 구성되지 않음", uk: "Без підпису — ключ підпису не налаштовано", pl: "Niepodpisano — brak klucza podpisywania")
    } else {
        t!("Без подписи — артефакт GitHub Actions", "Unsigned — GitHub Actions artifact", ar: "غير موقّع — حزمة GitHub Actions", ja: "未署名 — GitHub Actions 成果物", pt: "Não assinado — artefato do GitHub Actions", zh: "未签名 — GitHub Actions 产物", cs: "Nepodepsáno — artefakt GitHub Actions", es: "Sin firmar — artefacto de GitHub Actions", de: "Unsigniert — GitHub Actions-Artefakt", fr: "Non signé — artefact GitHub Actions", tr: "İmzasız — GitHub Actions yapıtı", tw: "未簽章 — GitHub Actions 產物", ko: "미서명 — GitHub Actions 아티팩트", uk: "Без підпису — артефакт GitHub Actions", pl: "Niepodpisano — artefakt GitHub Actions")
    };
    let status = if pending && (dev_st.note.is_empty() || winrust_common::install::is_up_to_date(&dev_st.note)) {
        super::winrust_channel_io::pending_note()
    } else if !dev_st.note.is_empty() {
        dev_st.note.clone()
    } else {
        t!("Не проверялось", "Not checked yet", ar: "لم يُتحقق بعد", ja: "まだ確認されていません", pt: "Ainda não verificado", zh: "尚未检查", cs: "Zatím nekontrolováno", es: "Aún no comprobado", de: "Noch nicht geprüft", fr: "Pas encore vérifié", tr: "Henüz denetlenmedi", tw: "尚未檢查", ko: "아직 확인하지 않음", uk: "Ще не перевірялося", pl: "Jeszcze nie sprawdzono").into()
    };
    let mut rows = vec![
        Row::Header(t!("Обновления разработчика", "Developer Updates", ar: "تحديثات المطورين", ja: "開発者アップデート", pt: "Atualizações de desenvolvedor", zh: "开发者更新", cs: "Vývojářské aktualizace", es: "Actualizaciones de desarrollador", de: "Entwickler-Updates", fr: "Mises à jour développeur", tr: "Geliştirici güncellemeleri", tw: "開發者更新", ko: "개발자 업데이트", uk: "Оновлення розробника", pl: "Aktualizacje deweloperskie").into()),
        installed_row,
        Row::Info(t!("Последняя сборка", "Latest available", ar: "أحدث إصدار متاح", ja: "利用可能な最新ビルド", pt: "Última disponível", zh: "最新可用", cs: "Nejnovější dostupná", es: "Última disponible", de: "Neueste verfügbar", fr: "Dernière disponible", tr: "En son sürüm", tw: "最新可用建置", ko: "최신 사용 가능", uk: "Остання доступна", pl: "Najnowsza dostępna").into(), latest_txt),
        Row::Info(t!("Проверка подписи", "Verification", ar: "التحقق", ja: "検証状態", pt: "Verificação", zh: "验证状态", cs: "Ověření", es: "Verificación", de: "Verifizierung", fr: "Vérification", tr: "Doğrulama", tw: "驗證狀態", ko: "검증 상태", uk: "Перевірка підпису", pl: "Weryfikacja").into(), verify_txt.into()),
        Row::Info(t!("Состояние", "Status", ar: "الحالة", ja: "状態", pt: "Status", zh: "状态", cs: "Stav", es: "Estado", de: "Status", fr: "État", tr: "Durum", tw: "狀態", ko: "상태", uk: "Стан", pl: "Stan").into(), status),
    ];
    if let Some(lbl) = &dev_st.prog_label {
        rows.push(Row::Progress(lbl.clone(), dev_st.prog_pct));
    }
    rows.push(Row::Switch(
        t!("Включить канал разработчика", "Enable Developer Channel", ar: "تفعيل قناة المطورين", ja: "開発者チャンネルを有効化", pt: "Ativar canal de desenvolvedor", zh: "启用开发者频道", cs: "Povolit vývojářský kanál", es: "Activar canal de desarrollador", de: "Entwickler-Kanal aktivieren", fr: "Activer le canal développeur", tr: "Geliştirici kanalını etkinleştir", tw: "啟用開發者頻道", ko: "개발자 채널 사용", uk: "Увімкнути канал розробника", pl: "Włącz kanał deweloperski").into(),
        super::winrust_channel::winrust_dev_channel_on, Op::WinRustDevChannel,
    ));
    let auto_row = Row::Switch(
        t!("Автоматически обновлять до последнего успешного коммита", "Automatically update to the latest successful commit", ar: "التحديث تلقائيًا إلى أحدث إيداع ناجح", ja: "最新の成功コミットに自動更新", pt: "Atualizar automaticamente para o último commit bem-sucedido", zh: "自动更新到最新成功的提交", cs: "Automaticky aktualizovat na nejnovější úspěšný commit", es: "Actualizar automáticamente al último commit correcto", de: "Automatisch auf den neuesten erfolgreichen Commit aktualisieren", fr: "Mettre à jour automatiquement vers le dernier commit réussi", tr: "En son başarılı commite otomatik güncelle", tw: "自動更新至最新成功的提交", ko: "최신 성공 커밋으로 자동 업데이트", uk: "Автоматично оновлювати до останнього успішного коміту", pl: "Automatycznie aktualizuj do najnowszego udanego commita").into(),
        winrust_dev_auto_on, Op::WinRustDevAuto,
    );
    let notify_row = Row::Switch(
        t!("Только уведомлять (спрашивать перед установкой)", "Notify only (ask before installing)", ar: "الإعلام فقط (السؤال قبل التثبيت)", ja: "通知のみ (インストール前に確認)", pt: "Apenas notificar (perguntar antes de instalar)", zh: "仅通知（安装前询问）", cs: "Pouze upozornit (zeptat se před instalací)", es: "Solo notificar (preguntar antes de instalar)", de: "Nur benachrichtigen (vor Installation fragen)", fr: "Notifier seulement (demander avant d’installer)", tr: "Yalnızca bildir (yüklemeden önce sor)", tw: "僅通知（安裝前詢問）", ko: "알림만 표시 (설치 전 확인)", uk: "Лише сповіщати (питати перед встановленням)", pl: "Tylko powiadamiaj (pytaj przed instalacją)").into(),
        winrust_dev_notify_on, Op::WinRustDevNotify,
    );
    if !key_ready {
        let hint = DevError::SigningKeyMissing.message();
        rows.push(Row::Hint(Box::new(auto_row), hint.clone()));
        rows.push(Row::Hint(Box::new(notify_row), hint));
    } else {
        rows.push(auto_row);
        rows.push(notify_row);
    }
    if !dev_st.busy && !channel_op_busy() {
        if pending {
            rows.push(Row::Item(t!("Повторить обновление плагинов", "Retry plugin refresh", ar: "إعادة محاولة تحديث الإضافات", ja: "プラグイン更新を再試行", pt: "Tentar atualizar plugins novamente", zh: "重试刷新插件", cs: "Opakovat obnovení zásuvných modulů", es: "Reintentar actualización de complementos", de: "Plugin-Aktualisierung wiederholen", fr: "Réessayer l’actualisation des plugins", tr: "Eklenti yenilemeyi tekrar dene", tw: "重試重新整理外掛程式", ko: "플러그인 새로 고침 재시도", uk: "Повторити оновлення плагінів", pl: "Ponów odświeżanie wtyczek").into(), String::new(), Cmd::WinRustDevRetry));
        }
        rows.push(Row::Item(t!("Проверить обновления разработчика", "Check for developer updates", ar: "التحقق من تحديثات المطورين", ja: "開発者アップデートを確認", pt: "Verificar atualizações de desenvolvedor", zh: "检查开发者更新", cs: "Zkontrolovat vývojářské aktualizace", es: "Buscar actualizaciones de desarrollador", de: "Nach Entwickler-Updates suchen", fr: "Rechercher des mises à jour développeur", tr: "Geliştirici güncellemelerini denetle", tw: "檢查開發者更新", ko: "개발자 업데이트 확인", uk: "Перевірити оновлення розробника", pl: "Sprawdź aktualizacje deweloperskie").into(), String::new(), Cmd::WinRustUpdate));
        if let Some(b) = &dev_st.available {
            let short = b.short_sha();
            if signed_verified {
                rows.push(Row::Item(tf!("Установить сейчас (Commit {short})", "Install now (Commit {short})", ar: "التثبيت الآن (Commit {short})", ja: "今すぐインストール (Commit {short})", pt: "Instalar agora (Commit {short})", zh: "立即安装 (Commit {short})", cs: "Nainstalovat nyní (Commit {short})", es: "Instalar ahora (Commit {short})", de: "Jetzt installieren (Commit {short})", fr: "Installer maintenant (Commit {short})", tr: "Şimdi yükle (Commit {short})", tw: "立即安裝 (Commit {short})", ko: "지금 설치 (Commit {short})", uk: "Встановити зараз (Commit {short})", pl: "Zainstaluj teraz (Commit {short})"), String::new(), Cmd::WinRustDevInstallSigned(b.commit_sha.clone(), b.run_id)));
            } else {
                rows.push(Row::Item(tf!("Скачать последнюю сборку (Commit {short})", "Download latest build (Commit {short})", ar: "تنزيل أحدث إصدار (Commit {short})", ja: "最新ビルドをダウンロード (Commit {short})", pt: "Baixar build mais recente (Commit {short})", zh: "下载最新构建 (Commit {short})", cs: "Stáhnout nejnovější sestavení (Commit {short})", es: "Descargar última compilación (Commit {short})", de: "Neuesten Build herunterladen (Commit {short})", fr: "Télécharger la dernière version (Commit {short})", tr: "En son derlemeyi indir (Commit {short})", tw: "下載最新建置 (Commit {short})", ko: "최신 빌드 다운로드 (Commit {short})", uk: "Завантажити останню збірку (Commit {short})", pl: "Pobierz najnowszą kompilację (Commit {short})"), String::new(), Cmd::WinRustDevDownload));
            }
            if dev_st.downloaded_zip.is_some() && !signed_verified {
                rows.push(Row::Item(tf!("Всё равно установить (без подписи) — Commit {short}", "Install anyway (unsigned) — Commit {short}", ar: "التثبيت على أي حال (غير موقّع) — Commit {short}", ja: "そのままインストール (未署名) — Commit {short}", pt: "Instalar mesmo assim (não assinada) — Commit {short}", zh: "仍然安装（未签名）— Commit {short}", cs: "Přesto nainstalovat (nepodepsané) — Commit {short}", es: "Instalar de todos modos (sin firmar) — Commit {short}", de: "Trotzdem installieren (unsigniert) — Commit {short}", fr: "Installer quand même (non signé) — Commit {short}", tr: "Yine de yükle (imzasız) — Commit {short}", tw: "仍然安裝（未簽章）— Commit {short}", ko: "계속 설치 (미서명) — Commit {short}", uk: "Все одно встановити (без підпису) — Commit {short}", pl: "Zainstaluj mimo to (niepodpisane) — Commit {short}"), String::new(), Cmd::WinRustDevInstallUnsigned));
            }
            rows.push(Row::Item(tf!("Посмотреть коммит {short} на GitHub", "View commit {short} on GitHub", ar: "عرض الإيداع {short} على GitHub", ja: "GitHub でコミット {short} を表示", pt: "Ver commit {short} no GitHub", zh: "在 GitHub 上查看提交 {short}", cs: "Zobrazit commit {short} na GitHubu", es: "Ver commit {short} en GitHub", de: "Commit {short} auf GitHub ansehen", fr: "Voir le commit {short} sur GitHub", tr: "{short} commitini GitHub’da görüntüle", tw: "在 GitHub 檢視提交 {short}", ko: "GitHub에서 커밋 {short} 보기", uk: "Переглянути коміт {short} на GitHub", pl: "Zobacz commit {short} na GitHubie"), String::new(), Cmd::WinRustDevOpenUrl(b.commit_url())));
        }
        if dev_st.needs_git {
            rows.push(Row::Item(t!("Скачать Git for Windows", "Download Git for Windows", ar: "تنزيل Git for Windows", ja: "Git for Windows をダウンロード", pt: "Baixar Git for Windows", zh: "下载 Git for Windows", cs: "Stáhnout Git for Windows", es: "Descargar Git for Windows", de: "Git for Windows herunterladen", fr: "Télécharger Git for Windows", tr: "Git for Windows indir", tw: "下載 Git for Windows", ko: "Git for Windows 다운로드", uk: "Завантажити Git for Windows", pl: "Pobierz Git for Windows").into(), String::new(), Cmd::WinRustDevOpenUrl(super::winrust_channel_io::GIT_DOWNLOAD_URL.into())));
        }
        if let Some(dir) = dev_st.downloaded_zip.as_deref().and_then(|p| p.parent()) {
            rows.push(Row::Item(t!("Открыть папку загрузок", "Open download folder", ar: "فتح مجلد التنزيلات", ja: "ダウンロードフォルダーを開く", pt: "Abrir pasta de downloads", zh: "打开下载文件夹", cs: "Otevřít složku stažených souborů", es: "Abrir carpeta de descargas", de: "Download-Ordner öffnen", fr: "Ouvrir le dossier de téléchargement", tr: "İndirme klasörünü aç", tw: "開啟下載資料夾", ko: "다운로드 폴더 열기", uk: "Відкрити папку завантажень", pl: "Otwórz folder pobrań").into(), String::new(), Cmd::WinRustDevOpenFolder(dir.to_string_lossy().into_owned())));
        }
        rows.push(Row::Item(t!("Вернуться на Stable", "Return to Stable", ar: "العودة إلى المستقرة", ja: "安定版に戻る", pt: "Voltar para Estável", zh: "返回稳定版", cs: "Návrat na Stable", es: "Volver a Estable", de: "Zu Stable zurückkehren", fr: "Revenir à Stable", tr: "Kararlı kanala dön", tw: "返回穩定版", ko: "안정판으로 돌아가기", uk: "Повернутися на Stable", pl: "Wróć do Stable").into(), String::new(), Cmd::WinRustDevReturnStable));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_commit_handles_truncated_or_non_ascii_state() {
        assert_eq!(short_commit("abc"), "abc");
        assert_eq!(short_commit("123456é"), "123456é");
        assert_eq!(short_commit("0123456789"), "0123456");
    }

    #[test]
    fn install_args_validate_sha_ids_and_paths() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(signed_install_args(sha, 42).as_deref(), Some("autoupdate dev-apply 0123456789abcdef0123456789abcdef01234567 42"));
        assert_eq!(signed_install_args("bad", 42), None);
        assert_eq!(signed_install_args(sha, 0), None);
        assert_eq!(unsigned_install_args(Path::new(r"C:\tmp\a.zip"), sha, 42, 7).as_deref(), Some("autoupdate dev-install-unsigned \"C:\\tmp\\a.zip\" 0123456789abcdef0123456789abcdef01234567 42 7"));
        for bad in ["", "C:\\a\"b.zip", "C:\\a\nb.zip", "C:\\a\0b.zip"] {
            assert_eq!(unsigned_install_args(Path::new(bad), sha, 42, 7), None, "{bad:?}");
        }
        assert_eq!(unsigned_install_args(Path::new(r"C:\tmp\a.zip"), sha, 0, 7), None);
        assert_eq!(unsigned_install_args(Path::new(r"C:\tmp\a.zip"), sha, 42, 0), None);
    }
}
