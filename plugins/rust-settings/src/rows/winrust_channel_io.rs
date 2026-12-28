//! Read-only Stable baseline lookup and allowlisted external link / folder launchers for Developer updates.
use super::*;
use winrust_common::dev_updates::is_valid_commit_sha;
use winrust_common::dialog::{BTN_CANCEL, DialogSpec, DialogTheme, ask_with_theme};
use std::sync::{Mutex, atomic::{AtomicBool, Ordering}, mpsc};

pub(super) const GIT_DOWNLOAD_URL: &str = "https://git-scm.com/download/win";

static CHANNEL_OP_BUSY: AtomicBool = AtomicBool::new(false);

/// RAII guard preventing overlapping channel transitions, downloads, and plugin refresh retries.
pub(super) struct ChannelOpGuard<'a>(&'a AtomicBool);
impl<'a> ChannelOpGuard<'a> {
    pub(super) fn try_acquire(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Self(flag))
    }
}
impl Drop for ChannelOpGuard<'_> {
    fn drop(&mut self) { self.0.store(false, Ordering::Release); }
}

pub(super) fn begin_channel_op() -> Option<ChannelOpGuard<'static>> { ChannelOpGuard::try_acquire(&CHANNEL_OP_BUSY) }
pub(super) fn channel_op_busy() -> bool { CHANNEL_OP_BUSY.load(Ordering::Acquire) }

struct AskReq { spec: DialogSpec, tx: mpsc::Sender<i32> }
static ASK_QUEUE: Mutex<(bool, Vec<AskReq>)> = Mutex::new((false, Vec::new()));

fn enqueue_ask(q: &Mutex<(bool, Vec<AskReq>)>, spec: DialogSpec) -> Option<mpsc::Receiver<i32>> {
    let mut g = q.lock().unwrap();
    if g.0 { return None; }
    let (tx, rx) = mpsc::channel();
    g.1.push(AskReq { spec, tx });
    Some(rx)
}

fn close_ask_queue(q: &Mutex<(bool, Vec<AskReq>)>) -> Vec<AskReq> {
    let mut g = q.lock().unwrap();
    g.0 = true;
    std::mem::take(&mut g.1)
}

/// Shows a themed Settings dialog on the UI thread so modal ownership stays same-thread and deadlock-free.
pub(super) fn ask_settings_from_worker(owner: HWND, spec: DialogSpec) -> i32 {
    unsafe {
        if owner.is_null() || IsWindow(owner) == 0 { return BTN_CANCEL; }
        let same_thread = GetWindowThreadProcessId(owner, std::ptr::null_mut()) == windows_sys::Win32::System::Threading::GetCurrentThreadId();
        if same_thread { return ask_settings(owner, &spec); }
        let Some(rx) = enqueue_ask(&ASK_QUEUE, spec) else { return BTN_CANCEL };
        if PostMessageW(owner, WM_ASK_DIALOG, 0, 0) == 0 {
            let _ = close_ask_queue_pop(&ASK_QUEUE);
            return BTN_CANCEL;
        }
        rx.recv().unwrap_or(BTN_CANCEL)
    }
}

fn close_ask_queue_pop(q: &Mutex<(bool, Vec<AskReq>)>) -> Vec<AskReq> {
    let mut g = q.lock().unwrap();
    std::mem::take(&mut g.1)
}

pub(crate) fn handle_ask_dialog(hwnd: HWND) {
    let reqs = close_ask_queue_pop(&ASK_QUEUE);
    for req in reqs {
        let ans = ask_settings(hwnd, &req.spec);
        let _ = req.tx.send(ans);
    }
}

pub(crate) fn drain_ask_dialogs() {
    for req in close_ask_queue(&ASK_QUEUE) {
        let _ = req.tx.send(BTN_CANCEL);
    }
}

/// Resolves the live `rust-settings` theme, Aurora backdrop, custom accent, and corners for modal dialogs.
pub(super) fn settings_dialog_theme() -> DialogTheme {
    crate::glass::reload_aurora();
    let t = crate::draw::theme();
    let st = winrust_common::style::style();
    DialogTheme {
        bg: t.bg, card: t.card, sep: t.sep, hover: t.hover, accent: t.accent,
        fg: t.fg, dim: t.dim, light: t.light, square: t.square, glass: t.glass,
        glows: st.glows(), accent_primary_buttons: true,
        use_style_backdrop: matches!(st, winrust_common::style::Style::Road | winrust_common::style::Style::Ruby | winrust_common::style::Style::Terminal | winrust_common::style::Style::Win98),
    }
}

pub(super) fn ask_settings(owner: HWND, spec: &DialogSpec) -> i32 {
    ask_with_theme(owner, spec, Some(settings_dialog_theme()))
}

pub(super) fn pending_note() -> String {
    t!("Обновление плагинов не завершено — повторите без повторной загрузки.", "Plugin refresh incomplete — retry without downloading again.", ar: "تحديث الإضافات غير مكتمل — أعد المحاولة دون تنزيل مرة أخرى.", ja: "プラグイン更新が未完了です。再ダウンロードせずに再試行してください。", pt: "Atualização de plugins incompleta — tente novamente sem baixar de novo.", zh: "插件刷新未完成，请直接重试（无需重新下载）。", cs: "Obnovení zásuvných modulů je neúplné — opakujte bez nového stahování.", es: "Actualización de complementos incompleta; reintenta sin volver a descargar.", de: "Plugin-Aktualisierung unvollständig — ohne erneuten Download wiederholen.", fr: "Actualisation des plugins incomplète — réessayez sans retélécharger.", tr: "Eklenti yenileme eksik — yeniden indirmeden tekrar deneyin.", tw: "外掛程式重新整理尚未完成，請直接重試（無需重新下載）。", ko: "플러그인 새로 고침이 완료되지 않았습니다. 다시 다운로드하지 않고 재시도하세요.", uk: "Оновлення плагінів не завершено — повторіть без повторного завантаження.", pl: "Odświeżanie wtyczek niekompletne — ponów bez ponownego pobierania.").into()
}

pub(super) fn stale_notice_note() -> String {
    t!("Канал обновлён до Stable — уведомление канала разработчика больше не активно.", "Update channel is now Stable — this developer notification is no longer active.", ar: "أصبحت القناة مستقرة الآن — إشعار المطورين هذا لم يعد نشطًا.", ja: "更新チャンネルは安定版です。この開発者通知はもう有効ではありません。", pt: "O canal agora é Estável — esta notificação de desenvolvedor não está mais ativa.", zh: "更新频道现为稳定版，此开发者通知已失效。", cs: "Kanál aktualizací je nyní Stable — toto vývojářské oznámení již není aktivní.", es: "El canal ahora es Estable; esta notificación de desarrollador ya no está activa.", de: "Der Update-Kanal ist jetzt Stable — diese Entwicklerbenachrichtigung ist nicht mehr aktiv.", fr: "Le canal est désormais Stable — cette notification développeur n’est plus active.", tr: "Güncelleme kanalı artık Kararlı — bu geliştirici bildirimi artık etkin değil.", tw: "更新頻道目前已設為穩定版，此開發者通知已不再生效。", ko: "업데이트 채널이 안정판으로 바뀌어 이 개발자 알림은 더 이상 유효하지 않습니다.", uk: "Канал оновлено до Stable — сповіщення каналу розробника більше не активне.", pl: "Kanał aktualizacji to teraz Stable — to powiadomienie deweloperskie nie jest już aktywne.").into()
}

pub(super) fn winrust_dev_rows() -> Vec<Row> {
    use winrust_common::install::{UpdateChannel, installed_dev_build, plugins_refresh_pending, update_channel};
    let mut rows = vec![
        Row::Header(t!("Канал разработчика", "Developer", ar: "المطور", ja: "開発者", pt: "Desenvolvedor", zh: "开发者", cs: "Vývojář", es: "Desarrollador", de: "Entwickler", fr: "Développeur", tr: "Geliştirici", tw: "開發者", ko: "개발자", uk: "Розробник", pl: "Deweloper").into()),
        Row::Switch(t!("Получать сборки разработчика", "Receive developer builds", ar: "استلام إصدارات المطورين", ja: "開発者ビルドを受け取る", pt: "Receber builds de desenvolvedor", zh: "接收开发者构建", cs: "Přijímat vývojářská sestavení", es: "Recibir compilaciones de desarrollador", de: "Entwickler-Builds erhalten", fr: "Recevoir les versions de développement", tr: "Geliştirici derlemelerini al", tw: "接收開發者建置", ko: "개발자 빌드 받기", uk: "Отримувати збірки розробника", pl: "Otrzymuj kompilacje deweloperskie").into(), super::winrust_channel::winrust_dev_channel_on, Op::WinRustDevChannel),
    ];
    if update_channel() == UpdateChannel::Developer {
        return rows; // status and actions are shown in the primary update controls
    }
    let st = super::winrust_channel::current_dev_ui();
    let pending = plugins_refresh_pending();
    if !(installed_dev_build().is_some() || pending || st.needs_git || st.downloaded_zip.is_some()) {
        return rows;
    }
    let note = if pending && (st.note.is_empty() || winrust_common::install::is_up_to_date(&st.note)) { pending_note() } else { st.note.clone() };
    if !note.is_empty() { rows.push(Row::Info(t!("Сборка main", "Main build", ar: "إصدار main", ja: "main ビルド", pt: "Build main", zh: "main 构建", cs: "Sestavení main", es: "Compilación main", de: "main-Build", fr: "Build main", tr: "main derlemesi", tw: "main 建置", ko: "main 빌드", uk: "Збірка main", pl: "Kompilacja main").into(), note)); }
    rows.extend(dev_action_rows(&st, pending));
    rows
}

pub(super) fn dev_action_rows(st: &super::winrust_channel::DevUiState, pending: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    if !st.busy && !channel_op_busy() {
        if pending {
            rows.push(Row::Item(t!("Повторить обновление плагинов", "Retry plugin refresh", ar: "إعادة محاولة تحديث الإضافات", ja: "プラグイン更新を再試行", pt: "Tentar atualizar plugins novamente", zh: "重试刷新插件", cs: "Opakovat obnovení zásuvných modulů", es: "Reintentar actualización de complementos", de: "Plugin-Aktualisierung wiederholen", fr: "Réessayer l’actualisation des plugins", tr: "Eklenti yenilemeyi tekrar dene", tw: "重試重新整理外掛程式", ko: "플러그인 새로 고침 재시도", uk: "Повторити оновлення плагінів", pl: "Ponów odświeżanie wtyczek").into(), String::new(), Cmd::WinRustDevRetry));
        }
        if let Some(b) = &st.available {
            let short = b.short_sha();
            rows.push(Row::Item(tf!("Скачать сборку (Commit {short})", "Download build (Commit {short})", ar: "تنزيل الإصدار (Commit {short})", ja: "ビルドをダウンロード (Commit {short})", pt: "Baixar build (Commit {short})", zh: "下载构建 (Commit {short})", cs: "Stáhnout sestavení (Commit {short})", es: "Descargar compilación (Commit {short})", de: "Build herunterladen (Commit {short})", fr: "Télécharger le build (Commit {short})", tr: "Derlemeyi indir (Commit {short})", tw: "下載建置 (Commit {short})", ko: "빌드 다운로드 (Commit {short})", uk: "Завантажити збірку (Commit {short})", pl: "Pobierz kompilację (Commit {short})"), String::new(), Cmd::WinRustDevDownload));
            rows.push(Row::Item(tf!("Открыть коммит {short} на GitHub", "Open commit {short} on GitHub", ar: "فتح الإيداع {short} على GitHub", ja: "GitHub でコミット {short} を開く", pt: "Abrir commit {short} no GitHub", zh: "在 GitHub 上打开提交 {short}", cs: "Otevřít commit {short} na GitHubu", es: "Abrir commit {short} en GitHub", de: "Commit {short} auf GitHub öffnen", fr: "Ouvrir le commit {short} sur GitHub", tr: "{short} commitini GitHub’da aç", tw: "在 GitHub 開啟 commit {short}", ko: "GitHub에서 커밋 {short} 열기", uk: "Відкрити коміт {short} на GitHub", pl: "Otwórz commit {short} na GitHubie"), String::new(), Cmd::WinRustDevOpenUrl(b.commit_url())));
        }
        if st.needs_git {
            rows.push(Row::Item(t!("Скачать Git for Windows", "Download Git for Windows", ar: "تنزيل Git for Windows", ja: "Git for Windows をダウンロード", pt: "Baixar Git for Windows", zh: "下载 Git for Windows", cs: "Stáhnout Git for Windows", es: "Descargar Git for Windows", de: "Git for Windows herunterladen", fr: "Télécharger Git for Windows", tr: "Git for Windows indir", tw: "下載 Git for Windows", ko: "Git for Windows 다운로드", uk: "Завантажити Git for Windows", pl: "Pobierz Git for Windows").into(), String::new(), Cmd::WinRustDevOpenUrl(GIT_DOWNLOAD_URL.into())));
        }
        if let Some(dir) = st.downloaded_zip.as_deref().and_then(|p| p.parent()) {
            rows.push(Row::Item(t!("Открыть папку загрузок", "Open download folder", ar: "فتح مجلد التنزيلات", ja: "ダウンロードフォルダーを開く", pt: "Abrir pasta de downloads", zh: "打开下载文件夹", cs: "Otevřít složku stažených souborů", es: "Abrir carpeta de descargas", de: "Download-Ordner öffnen", fr: "Ouvrir le dossier de téléchargement", tr: "İndirme klasörünü aç", tw: "開啟下載資料夾", ko: "다운로드 폴더 열기", uk: "Відкрити папку завантажень", pl: "Otwórz folder pobrań").into(), String::new(), Cmd::WinRustDevOpenFolder(dir.to_string_lossy().into_owned())));
        }
    }
    rows
}

pub(super) fn is_allowed_external_url(url: &str) -> bool {
    url == GIT_DOWNLOAD_URL
        || url.strip_prefix("https://github.com/HuhDept/WinRust/commit/").is_some_and(is_valid_commit_sha)
}

pub(crate) fn open_dev_url(url: &str) {
    if is_allowed_external_url(url) {
        let _ = winrust_common::launch::url(url);
    }
}

pub(crate) fn open_dev_folder(dir: &str) {
    if !std::path::Path::new(dir).is_dir() {
        return;
    }
    // Keep ShellExecuteW for verified local folders so names ending in `.exe`/`.cmd` are not misclassified as programs.
    unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(), wide("open").as_ptr(), wide(dir).as_ptr(),
            std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL,
        );
    }
}

/// Fetches the latest Stable manifest version without modifying `update-state.txt`.
pub(super) fn resolve_latest_stable_readonly() -> Result<String, String> {
    winrust_common::install::latest_stable_version()
}

pub(super) fn retry_elevation_target<'a>(self_exe: &'a std::path::Path, current_exe: &'a std::path::Path, has_pending_stable: bool) -> (&'a std::path::Path, &'static str) {
    if has_pending_stable { (current_exe, "--retry-plugin-refresh") } else { (self_exe, "autoupdate apply") }
}

/// Elevated helper invoked by Settings when `pending-stable.txt` exists so pre-change Stable
/// launchers that never write `plugins-build.txt` still finalize markers and registry state offline.
pub(crate) fn run_retry_plugin_refresh_cli() -> i32 {
    use std::os::windows::process::CommandExt;
    use winrust_common::install::{clear_wait_baseline_reg, home, persist_stable_channel_reg, retry_installed_apply_in, self_exe};
    if !winrust_common::launch::elevated() {
        return 1;
    }
    let Ok(me) = std::env::current_exe() else {
        return 1;
    };
    let target = self_exe();
    let res = retry_installed_apply_in(
        &me,
        &target,
        &home(),
        |exe, args| {
            let o = std::process::Command::new(exe).args(args).creation_flags(0x0800_0000).output().map_err(|e| format!("autoupdate apply: {e}"))?;
            let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if o.status.success() { Ok(out) } else if !err.is_empty() { Err(err) } else if !out.is_empty() { Err(out) } else { Err(format!("autoupdate apply: exit {}", o.status)) }
        },
        persist_stable_channel_reg,
        clear_wait_baseline_reg,
    );
    if res.is_ok() { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::is_allowed_external_url;

    #[test]
    fn external_url_allowlist_permits_only_commit_and_git_download() {
        assert!(is_allowed_external_url(super::GIT_DOWNLOAD_URL));
        assert!(is_allowed_external_url("https://github.com/HuhDept/WinRust/commit/d1ccf226a3407f1a6f8c5e27cb175f7d9c777b5a"));
        assert!(!is_allowed_external_url("https://github.com/HuhDept/WinRust/commit/bad"));
        assert!(!is_allowed_external_url("https://evil.example/payload.exe"));
    }

    #[test]
    fn retry_elevation_target_uses_settings_helper_when_pending_stable_exists() {
        let winrust = std::path::Path::new(r"C:\Program Files\WinRust\WinRust.exe");
        let settings = std::path::Path::new(r"C:\Program Files\rust-settings\rust-settings.exe");
        assert_eq!(super::retry_elevation_target(winrust, settings, true), (settings, "--retry-plugin-refresh"));
        assert_eq!(super::retry_elevation_target(winrust, settings, false), (winrust, "autoupdate apply"));
    }

    #[test]
    fn channel_op_guard_blocks_overlap_and_releases_on_drop_and_panic() {
        use std::sync::atomic::AtomicBool;
        let flag = AtomicBool::new(false);
        let g1 = super::ChannelOpGuard::try_acquire(&flag).expect("first acquires");
        assert!(super::ChannelOpGuard::try_acquire(&flag).is_none(), "second blocked while held");
        drop(g1);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g2 = super::ChannelOpGuard::try_acquire(&flag).expect("re-acquires after drop");
            panic!("simulated exit");
        }));
        assert!(res.is_err());
        assert!(super::ChannelOpGuard::try_acquire(&flag).is_some(), "released after panic unwind");
    }

    #[test]
    fn ask_queue_cancels_pending_and_rejects_after_close() {
        let q = std::sync::Mutex::new((false, Vec::new()));
        let rx = super::enqueue_ask(&q, winrust_common::dev_updates::enable_dev_spec()).expect("queued");
        for req in super::close_ask_queue(&q) {
            let _ = req.tx.send(winrust_common::dialog::BTN_CANCEL);
        }
        assert_eq!(rx.recv().unwrap(), winrust_common::dialog::BTN_CANCEL);
        assert!(super::enqueue_ask(&q, winrust_common::dev_updates::enable_dev_spec()).is_none());
    }
}
