//! Dedicated Developer Updates panel, toggles, signed/unsigned install, and de-elevated `winrust-dev-dl` launch for WinRust Updater.
use super::layout::*;
use crate::*;
use i18n::dev_updates::{DevBuild, DevError, DevManifest, dev_signing_configured, unsigned_install_spec};
use i18n::dialog::BTN_PRIMARY;
use i18n::install::{
    desktop_dev_downloads_dir, dev_autoupdate_enabled, dev_dl_exe, dev_notify_only_enabled,
    installed_dev_build, plugins_refresh_pending, read_dev_progress, stale_components,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};

pub(super) fn row_dev_ch() -> Box4 { [24.0, 128.0, UW_W - 24.0, 164.0] }
pub(super) fn row_dev_auto() -> Box4 { [24.0, 168.0, UW_W - 24.0, 204.0] }
pub(super) fn row_dev_notify() -> Box4 { [24.0, 208.0, UW_W - 24.0, 244.0] }
pub(super) fn btn_dev_commit() -> Box4 { [24.0, 250.0, 180.0, 278.0] }
pub(super) fn btn_dev_folder() -> Box4 { [188.0, 250.0, 344.0, 278.0] }
pub(super) fn btn_dev_stable() -> Box4 { [352.0, 250.0, UW_W - 24.0, 278.0] }

pub(super) fn hit_dev(lx: f32, ly: f32, prog_active: bool) -> Option<usize> {
    let inside = |b: Box4| lx >= b[0] && lx < b[2] && ly >= b[1] && ly < b[3];
    if inside(row_dev_ch()) || (!prog_active && inside(btn_dev_stable())) { return Some(ID_DEV); }
    if inside(row_dev_auto()) { return Some(ID_DEV_AUTO); }
    if inside(row_dev_notify()) { return Some(ID_DEV_NOTIFY); }
    if !prog_active && inside(btn_dev_commit()) { return Some(ID_DEV_COMMIT); }
    if !prog_active && inside(btn_dev_folder()) { return Some(ID_DEV_FOLDER); }
    None
}

pub(super) fn primary_button(s: &State) -> (bool, &'static str) {
    if s.retry_refresh {
        return (!s.busy, super::channel::retry_label());
    }
    if s.dev_manifest.is_some() {
        return (!s.busy, t!("Установить", "Install now", ar: "التثبيت الآن", ja: "今すぐインストール", pt: "Instalar agora", zh: "立即安装", cs: "Nainstalovat", es: "Instalar ahora", de: "Jetzt installieren", fr: "Installer", tr: "Şimdi yükle", tw: "立即安裝", ko: "지금 설치", uk: "Встановити", pl: "Zainstaluj teraz"));
    }
    if s.dev_build.is_some() && s.dev_zip.is_some() {
        return (!s.busy, t!("Установить*", "Install anyway", ar: "تثبيت على أي حال", ja: "そのまま導入", pt: "Instalar assim", zh: "仍然安装", cs: "Přesto instalovat", es: "Instalar igual", de: "Trotzdem inst.", fr: "Installer quand même", tr: "Yine de yükle", tw: "仍然安裝", ko: "계속 설치", uk: "Все одно встановити", pl: "Zainstaluj mimo to"));
    }
    if s.dev_build.is_some() {
        return (!s.busy, t!("Скачать", "Download", ar: "تنزيل", ja: "ダウンロード", pt: "Baixar", zh: "下载", cs: "Stáhnout", es: "Descargar", de: "Herunterladen", fr: "Télécharger", tr: "İndir", tw: "下載", ko: "다운로드", uk: "Завантажити", pl: "Pobierz"));
    }
    (false, t!("Установить", "Install", ar: "تثبيت", ja: "インストール", pt: "Instalar", zh: "安装", cs: "Instalovat", es: "Instalar", de: "Installieren", fr: "Installer", tr: "Yükle", tw: "安裝", ko: "설치", uk: "Встановити", pl: "Zainstaluj"))
}

#[path = "dev_download.rs"]
mod download;
pub(super) use download::find_existing_zip;
use download::read_helper_status;

pub(super) unsafe fn paint_dev_rows(
    g: *mut GpGraphics,
    dc: HDC,
    s: &State,
    round_box: unsafe fn(*mut GpGraphics, Box4, f32, u32, u32),
    round_fill: unsafe fn(*mut GpGraphics, Box4, f32, u32),
    draw_txt: unsafe fn(HDC, &str, Box4, f32, i32, u32, u32),
) {
    let key_ready = dev_signing_configured();
    let toggle = |b: Box4, id: usize, title: &str, sub: &str, on: bool| {
        let bg = if s.hover == Some(id) { lerp(PANEL, TEXT, 0.04) } else { PANEL };
        round_box(g, b, 6.0, bg, BORDER);
        draw_txt(dc, title, [36.0, b[1] + 2.0, UW_W - 92.0, b[1] + 19.0], 12.2, 600, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        draw_txt(dc, sub, [36.0, b[1] + 17.0, UW_W - 92.0, b[1] + 34.0], 10.6, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        let tr = [UW_W - 76.0, b[1] + 9.0, UW_W - 36.0, b[1] + 27.0];
        round_box(g, tr, 9.0, if on { ACCENT } else { rgb(70, 70, 70) }, if on { ACCENT } else { BORDER });
        let kx = if on { tr[2] - 11.0 } else { tr[0] + 11.0 };
        round_fill(g, [kx - 6.0, tr[1] + 3.0, kx + 6.0, tr[1] + 15.0], 6.0, TEXT);
    };
    let verify = if s.dev_manifest.is_some() {
        t!("Подписано (Ed25519)", "Signed (Ed25519)", ar: "موقّع (Ed25519)", ja: "署名済み (Ed25519)", pt: "Assinado (Ed25519)", zh: "已签名 (Ed25519)", cs: "Podepsáno (Ed25519)", es: "Firmado (Ed25519)", de: "Signiert (Ed25519)", fr: "Signé (Ed25519)", tr: "İmzalı (Ed25519)", tw: "已簽章 (Ed25519)", ko: "서명됨 (Ed25519)", uk: "Підписано (Ed25519)", pl: "Podpisano (Ed25519)")
    } else if !key_ready {
        t!("Без подписи — ключ не настроен", "Unsigned — signing key not configured", ar: "غير موقّع — المفتاح غير مهيأ", ja: "未署名 — キー未設定", pt: "Não assinado — chave ausente", zh: "未签名 — 未配置签名密钥", cs: "Nepodepsáno — klíč chybí", es: "Sin firmar — clave ausente", de: "Unsigniert — Schlüssel fehlt", fr: "Non signé — clé absente", tr: "İmzasız — anahtar yok", tw: "未簽章 — 尚未設定金鑰", ko: "미서명 — 키 미설정", uk: "Без підпису — ключ не налаштовано", pl: "Niepodpisano — brak klucza")
    } else {
        t!("Без подписи — артефакт Actions", "Unsigned — GitHub Actions artifact", ar: "غير موقّع — حزمة Actions", ja: "未署名 — Actions 成果物", pt: "Não assinado — artefato Actions", zh: "未签名 — Actions 产物", cs: "Nepodepsáno — artefakt Actions", es: "Sin firmar — artefato Actions", de: "Unsigniert — Actions-Artefakt", fr: "Non signé — artefact Actions", tr: "İmzasız — Actions yapıtı", tw: "未簽章 — Actions 產物", ko: "미서명 — Actions 아티팩트", uk: "Без підпису — артефакт Actions", pl: "Niepodpisano — artefakt Actions")
    };
    toggle(row_dev_ch(), ID_DEV, t!("Канал разработчика", "Enable Developer Channel", ar: "قناة المطورين", ja: "開発者チャンネル", pt: "Canal de desenvolvedor", zh: "启用开发者频道", cs: "Vývojářský kanál", es: "Canal de desarrollador", de: "Entwickler-Kanal", fr: "Canal développeur", tr: "Geliştirici kanalı", tw: "啟用開發者頻道", ko: "개발자 채널 사용", uk: "Канал розробника", pl: "Kanał deweloperski"), verify, s.dev_on);
    let auto_sub = if key_ready {
        t!("При запуске и раз в час при сети", "At boot and hourly when online", ar: "عند البدء وكل ساعة عند الاتصال", ja: "起動時とオンライン時に毎時", pt: "Ao iniciar e a cada hora", zh: "启动时及联网后每小时", cs: "Při startu a každou hodinu", es: "Al iniciar y cada hora", de: "Beim Start und stündlich", fr: "Au démarrage et toutes les heures", tr: "Açılışta ve saatlik", tw: "開機時及連線後每小時", ko: "부팅 시 및 매시간", uk: "Під час запуску та щогодини", pl: "Przy starcie i co godzinę")
    } else {
        t!("Только поиск и уведомления (ключ не настроен)", "Discovery & alerts only (signing key missing)", ar: "اكتشاف وإشعارات فقط (المفتاح مفقود)", ja: "検出と通知のみ (キー未設定)", pt: "Apenas descoberta e alertas (sem chave)", zh: "仅发现和通知（未配置密钥）", cs: "Pouze vyhledávání a upozornění (chybí klíč)", es: "Solo detección y avisos (sin clave)", de: "Nur Suche und Hinweise (Schlüssel fehlt)", fr: "Détection et alertes seules (clé absente)", tr: "Yalnızca keşif ve uyarı (anahtar yok)", tw: "僅偵測與通知（尚未設定金鑰）", ko: "검색 및 알림만 (키 미설정)", uk: "Лише пошук і сповіщення (немає ключа)", pl: "Tylko wyszukiwanie i alerty (brak klucza)")
    };
    toggle(row_dev_auto(), ID_DEV_AUTO, t!("Автообновление до последнего коммита", "Auto-update to latest commit", ar: "تحديث تلقائي لآخر إيداع", ja: "最新コミットへ自動更新", pt: "Auto-atualizar último commit", zh: "自动更新到最新提交", cs: "Autoaktualizace nejnovějšího commitu", es: "Autoactualizar al último commit", de: "Auto-Update auf neuesten Commit", fr: "Mise à jour auto du dernier commit", tr: "En son commite otomatik güncelle", tw: "自動更新至最新提交", ko: "최신 커밋 자동 업데이트", uk: "Автооновлення до останнього коміту", pl: "Autoaktualizacja ostatniego commita"), auto_sub, s.dev_auto_on);
    let notify_sub = if key_ready {
        t!("Спрашивать перед установкой", "Ask before installing", ar: "السؤال قبل التثبيت", ja: "インストール前に確認", pt: "Perguntar antes de instalar", zh: "安装前询问", cs: "Zeptat se před instalací", es: "Preguntar antes de instalar", de: "Vor Installation fragen", fr: "Demander avant d’installer", tr: "Yüklemeden önce sor", tw: "安裝前詢問", ko: "설치 전 확인", uk: "Питати перед встановленням", pl: "Pytaj przed instalacją")
    } else {
        t!("Заблокировано ВКЛ — автоустановка отключена", "Locked ON — unattended install disabled", ar: "مقفل على التشغيل — التثبيت التلقائي معطّل", ja: "オン固定 — 自動インストールは無効", pt: "Travado LIG — instalação auto desativada", zh: "锁定开启 — 已禁用无人值守安装", cs: "Zamčeno ZAP — bezobslužná instalace vypnuta", es: "Fijo ON — instalación auto desactivada", de: "Fest EIN — automatische Installation aus", fr: "Verrouillé OUI — install. auto désactivée", tr: "AÇIK kilitli — gözetimsiz kurulum kapalı", tw: "鎖定開啟 — 已停用自動安裝", ko: "켜짐 고정 — 자동 설치 비활성화", uk: "Заблоковано УВІМК — автовстановлення вимкнено", pl: "Zablokowane WŁ — instalacja auto wyłączona")
    };
    toggle(row_dev_notify(), ID_DEV_NOTIFY, t!("Только уведомлять", "Notify only", ar: "الإعلام فقط", ja: "通知のみ", pt: "Apenas notificar", zh: "仅通知", cs: "Pouze upozornit", es: "Solo notificar", de: "Nur benachrichtigen", fr: "Notifier seulement", tr: "Yalnızca bildir", tw: "僅通知", ko: "알림만 표시", uk: "Лише сповіщати", pl: "Tylko powiadamiaj"), notify_sub, !key_ready || s.dev_notify_on);
    if !s.prog_active {
        let has_commit = s.dev_manifest.is_some() || s.dev_build.is_some();
        let has_zip = s.dev_zip.is_some();
        let chip = |b: Box4, id: usize, label: &str, on: bool| {
            let bg = if !on { rgb(44, 44, 44) } else if s.hover == Some(id) { lerp(PANEL, TEXT, 0.08) } else { PANEL };
            round_box(g, b, 5.0, bg, BORDER);
            draw_txt(dc, label, b, 11.0, 600, if on { TEXT } else { DIM }, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        };
        chip(btn_dev_commit(), ID_DEV_COMMIT, t!("Открыть коммит", "View commit", ar: "عرض الإيداع", ja: "コミットを表示", pt: "Ver commit", zh: "查看提交", cs: "Zobrazit commit", es: "Ver commit", de: "Commit öffnen", fr: "Voir le commit", tr: "Commiti gör", tw: "檢視提交", ko: "커밋 보기", uk: "Відкрити коміт", pl: "Zobacz commit"), has_commit);
        chip(btn_dev_folder(), ID_DEV_FOLDER, t!("Папка загрузок", "Open folder", ar: "فتح المجلد", ja: "フォルダー", pt: "Abrir pasta", zh: "打开文件夹", cs: "Otevřít složku", es: "Abrir carpeta", de: "Ordner öffnen", fr: "Ouvrir dossier", tr: "Klasörü aç", tw: "開啟資料夾", ko: "폴더 열기", uk: "Папка завантажень", pl: "Otwórz folder"), has_zip);
        chip(btn_dev_stable(), ID_DEV, t!("На Stable", "Return to Stable", ar: "العودة للمستقرة", ja: "安定版へ戻る", pt: "Voltar Estável", zh: "返回稳定版", cs: "Na Stable", es: "Volver a Estable", de: "Zu Stable", fr: "Vers Stable", tr: "Kararlı’ya dön", tw: "返回穩定版", ko: "안정판 복귀", uk: "На Stable", pl: "Na Stable"), true);
    }
}

pub(super) fn handle_dev_pref(hwnd: HWND, st: Arc<Mutex<State>>, auto: bool) {
    if st.lock().unwrap().busy { return; }
    if !auto && !dev_signing_configured() {
        let mut s = st.lock().unwrap();
        s.status = DevError::SigningKeyMissing.message();
        s.has_error = true;
        drop(s);
        unsafe { InvalidateRect(hwnd, null(), 0) };
        return;
    }
    let res = if auto { update::set_dev_autoupdate(!dev_autoupdate_enabled()) } else { update::set_dev_notify_only(!dev_notify_only_enabled()) };
    let mut s = st.lock().unwrap();
    s.dev_auto_on = dev_autoupdate_enabled();
    s.dev_notify_on = !dev_signing_configured() || dev_notify_only_enabled();
    s.has_error = res.is_err();
    s.status = match res { Ok(m) => m, Err(e) => e };
    drop(s);
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

pub(super) fn handle_dev_link(st: Arc<Mutex<State>>, folder: bool) {
    let s = st.lock().unwrap();
    if folder {
        let pair = s.dev_build.clone().zip(s.dev_zip.clone());
        drop(s);
        if let Some((build, zip)) = pair { download::open_folder(&build, &zip); }
        return;
    }
    let url = s.dev_manifest.as_ref().map(DevManifest::commit_url).or_else(|| s.dev_build.as_ref().map(DevBuild::commit_url));
    drop(s);
    if let Some(u) = url { super::channel::open_allowed_url(&u); }
}

pub(super) fn handle_dev_primary(hwnd: HWND, st: Arc<Mutex<State>>) {
    let (m, b, zip) = { let s = st.lock().unwrap(); (s.dev_manifest.clone(), s.dev_build.clone(), s.dev_zip.clone()) };
    if let Some(m) = m {
        spawn_install_dev(hwnd, st, m.commit_sha.clone(), move || update::install_signed_dev(&m.commit_sha, m.run_id, false));
    } else if let (Some(b), Some(zip)) = (b.clone(), zip) {
        let h = hwnd as isize;
        spawn_install_dev(hwnd, st, b.commit_sha.clone(), move || {
            update::install_unsigned_dev_with_consent(&zip, &b.commit_sha, b.run_id, b.artifact_id, move |vb| {
                let s = vb.sha256.get(..12).unwrap_or(&vb.sha256);
                ask_on_ui(h as HWND, unsigned_install_spec(vb.short_sha(), vb.run_number, s)) == BTN_PRIMARY
            })
        });
    } else if let Some(b) = b {
        spawn_dev_download(hwnd, st, b);
    }
}

fn spawn_dev_download(hwnd: HWND, st: Arc<Mutex<State>>, b: DevBuild) {
    update::sync_dev_dl_helper();
    let helper = dev_dl_exe();
    if !helper.is_file() {
        let mut s = st.lock().unwrap();
        s.has_error = true;
        s.status = t!("Не найден помощник загрузки winrust-dev-dl.exe.", "Helper winrust-dev-dl.exe not found.", ar: "لم يُعثر على winrust-dev-dl.exe.", ja: "winrust-dev-dl.exe が見つかりません。", pt: "Auxiliar winrust-dev-dl.exe não encontrado.", zh: "未找到下载助手 winrust-dev-dl.exe。", cs: "Pomocník winrust-dev-dl.exe nebyl nalezen.", es: "No se encontró winrust-dev-dl.exe.", de: "Hilfsprogramm winrust-dev-dl.exe fehlt.", fr: "Assistant winrust-dev-dl.exe introuvable.", tr: "winrust-dev-dl.exe bulunamadı.", tw: "找不到下載助手 winrust-dev-dl.exe。", ko: "winrust-dev-dl.exe 도우미를 찾을 수 없습니다.", uk: "Не знайдено помічник winrust-dev-dl.exe.", pl: "Nie znaleziono pomocnika winrust-dev-dl.exe.").into();
        drop(s);
        unsafe { InvalidateRect(hwnd, null(), 0) };
        return;
    }
    let dir = desktop_dev_downloads_dir();
    download::clear_status(&dir);
    let rid = b.run_id.to_string();
    let aid = b.artifact_id.to_string();
    let ep = {
        let mut s = st.lock().unwrap();
        if s.busy { return; }
        s.busy = true;
        s.has_error = false;
        s.epoch = s.epoch.wrapping_add(1);
        s.status = t!("Загрузка через GCM без прав администратора…", "Downloading via unelevated GCM helper…", ar: "جارٍ التنزيل عبر GCM دون صلاحيات مسؤول…", ja: "一般権限で GCM ダウンロード中…", pt: "Baixando via auxiliar GCM sem elevação…", zh: "正在通过非提权 GCM 助手下载…", cs: "Stahování přes GCM bez oprávnění správce…", es: "Descargando mediante GCM sin elevar…", de: "Download über nicht erhöhten GCM-Helfer…", fr: "Téléchargement via l’assistant GCM non élevé…", tr: "Yükseltilmemiş GCM yardımcısıyla indiriliyor…", tw: "正在透過一般權限 GCM 助手下載…", ko: "일반 권한 GCM 도우미로 다운로드 중…", uk: "Завантаження через GCM без прав адміністратора…", pl: "Pobieranie przez pomocnika GCM bez uprawnień admina…").into();
        s.epoch
    };
    if !winrust_common::launch::executable_args(&helper, &["--dev-download", &rid, &aid]) {
        let mut s = st.lock().unwrap();
        s.busy = false;
        s.has_error = true;
        s.status = t!("Не удалось запустить помощник загрузки.", "Could not start unelevated download helper.", ar: "تعذّر بدء مساعد التنزيل.", ja: "ダウンロード補助を起動できませんでした。", pt: "Não foi possível iniciar o auxiliar de download.", zh: "无法启动非提权下载助手。", cs: "Nelze spustit pomocníka stahování.", es: "No se pudo iniciar el asistente de descarga.", de: "Download-Helfer konnte nicht gestartet werden.", fr: "Impossible de lancer l’assistant de téléchargement.", tr: "İndirme yardımcısı başlatılamadı.", tw: "無法啟動一般權限下載助手。", ko: "다운로드 도우미를 시작할 수 없습니다.", uk: "Не вдалося запустити помічник завантаження.", pl: "Nie udało się uruchomić pomocnika pobierania.").into();
        drop(s);
        unsafe { InvalidateRect(hwnd, null(), 0) };
        return;
    }
    let h = hwnd as isize;
    unsafe { InvalidateRect(hwnd, null(), 0) };
    thread::spawn(move || {
        let mut final_res: Option<(bool, Option<PathBuf>, Option<String>)> = None;
        for _ in 0..360 {
            thread::sleep(std::time::Duration::from_millis(500));
            if st.lock().unwrap().epoch != ep { return; }
            if let Some(r) = read_helper_status(&dir, &b) {
                final_res = Some(r);
                break;
            }
        }
        let mut s = st.lock().unwrap();
        if s.epoch != ep { return; }
        s.busy = false;
        match final_res {
            Some((true, Some(zip), _)) => {
                s.dev_zip = Some(zip);
                s.has_error = false;
                s.status = t!("Архив проверен. Нажмите «Установить*» для установки.", "Archive verified. Click Install anyway to confirm and install.", ar: "تم التحقق من الأرشيف. انقر للتثبيت على أي حال.", ja: "アーカイブを検証しました。「そのまま導入」を押してください。", pt: "Arquivo verificado. Clique em Instalar assim.", zh: "压缩包已验证，点击“仍然安装”确认并安装。", cs: "Archiv ověřen. Klikněte na Přesto instalovat.", es: "Archivo verificado. Pulsa Instalar igual.", de: "Archiv geprüft. Auf „Trotzdem inst.“ klicken.", fr: "Archive vérifiée. Cliquez sur Installer quand même.", tr: "Arşiv doğrulandı. Yine de yükle’ye tıklayın.", tw: "壓縮檔已驗證，請按一下「仍然安裝」。", ko: "아카이브 검증됨. 계속 설치를 클릭하세요.", uk: "Архів перевірено. Натисніть «Все одно встановити».", pl: "Archiwum zweryfikowane. Kliknij Zainstaluj mimo to.").into();
            }
            Some((_, _, Some(err))) => { s.has_error = true; s.status = i18n::dev_updates::progress_label(&err).into(); }
            _ => {
                s.has_error = true;
                s.status = t!("Загрузка не завершилась вовремя.", "Download helper timed out or did not finish.", ar: "انتهت مهلة مساعد التنزيل.", ja: "ダウンロード補助がタイムアウトしました。", pt: "O auxiliar de download expirou.", zh: "下载助手超时或未完成。", cs: "Časový limit pomocníka vypršel.", es: "El asistente de descarga expiró.", de: "Zeitüberschreitung beim Download-Helfer.", fr: "L’assistant de téléchargement a expiré.", tr: "İndirme yardımcısı zaman aşımına uğradı.", tw: "下載助手逾時或未完成。", ko: "다운로드 도우미 시간이 초과되었습니다.", uk: "Час очікування помічника завантаження вийшов.", pl: "Upłynął limit czasu pomocnika pobierania.").into();
            }
        }
        drop(s);
        super::workers::post(h);
    });
}

fn spawn_install_dev(hwnd: HWND, st: Arc<Mutex<State>>, expected_sha: String, run: impl FnOnce() -> Result<String, String> + Send + 'static) {
    let ep = {
        let mut s = st.lock().unwrap();
        if s.busy { return; }
        s.busy = true;
        s.mutating = true;
        s.has_error = false;
        s.prog_active = true;
        s.prog_pct = 5;
        s.prog_label = t!("Установка сборки разработчика…", "Installing developer build…", ar: "جارٍ تثبيت إصدار المطورين…", ja: "開発者ビルドをインストール中…", pt: "Instalando build de desenvolvedor…", zh: "正在安装开发者构建…", cs: "Instalace vývojářského sestavení…", es: "Instalando compilación de desarrollador…", de: "Entwickler-Build wird installiert…", fr: "Installation de la version de développement…", tr: "Geliştirici derlemesi yükleniyor…", tw: "正在安裝開發者建置…", ko: "개발자 빌드 설치 중…", uk: "Встановлення збірки розробника…", pl: "Instalowanie kompilacji deweloperskiej…").into();
        s.status = s.prog_label.clone();
        s.epoch = s.epoch.wrapping_add(1);
        s.epoch
    };
    let h = hwnd as isize;
    unsafe { InvalidateRect(hwnd, null(), 0) };
    let done = Arc::new(AtomicBool::new(false));
    let done_p = done.clone();
    let st_p = st.clone();
    thread::spawn(move || {
        while !done_p.load(Ordering::Acquire) {
            thread::sleep(std::time::Duration::from_millis(250));
            if done_p.load(Ordering::Acquire) { break; }
            let pr = read_dev_progress();
            if pr.active {
                let mut s = st_p.lock().unwrap();
                if s.epoch == ep { s.prog_pct = pr.pct; if !pr.stage.is_empty() { s.prog_label = i18n::dev_updates::progress_label(&pr.stage).into(); } }
                drop(s);
                super::workers::post(h);
            }
        }
    });
    thread::spawn(move || {
        let res = run();
        done.store(true, Ordering::Release);
        let pending = plugins_refresh_pending();
        let ok_id = !pending && installed_dev_build().is_some_and(|id| id.commit_sha.eq_ignore_ascii_case(&expected_sha));
        let comps = i18n::install::installed_components();
        let stale = stale_components(&comps);
        let mut s = st.lock().unwrap();
        s.busy = false;
        s.mutating = false;
        s.prog_active = false;
        s.components = comps;
        super::workers::apply_restart_state(&mut s, stale);
        s.retry_refresh = pending;
        match res {
            Ok(m) if ok_id => { s.has_error = false; s.dev_build = None; s.dev_manifest = None; s.dev_zip = None; s.latest = None; s.status = m; }
            Ok(m) => { s.has_error = true; s.latest = pending.then(|| super::channel::retry_label().into()); s.status = m; }
            Err(e) => { s.has_error = true; if pending { s.latest = Some(super::channel::retry_label().into()); } s.status = e; }
        }
        drop(s);
        super::workers::post(h);
    });
}
