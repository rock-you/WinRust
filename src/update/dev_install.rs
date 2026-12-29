//! Signed unattended dev-release updates, explicit confirmed unsigned installs, and verified Stage 1/2 recovery.
use super::*;
use super::dev_install_logic::{
    DevProgressGuard, execute_dev_swap_in, finalize_dev_outcome, verify_staged_dev_identity,
    verify_unsigned_consent,
};
pub(crate) use i18n::dev_updates::probe_signed_dev;
use i18n::dev_updates::{
    self, Arch, DevBuild, DevError, MAX_INSTALLER_BYTES, WinHttpClient,
    download_public_dev_asset,
    extract_verified_installer_to, unsigned_install_spec,
};
use i18n::install::{
    DEV_AUTO_UPDATE_VALUE, DEV_NOTIFY_ONLY_VALUE, DevBuildIdentity, DevUpdateDecision,
    UpdateChannel, compare_dev_build, dev_autoupdate_enabled, dev_notify_only_enabled,
    extract_embedded_dev_identity_from_exe, installed_dev_build, task_enabled_for_channel,
    unattended_signed_allowed, update_channel,
};
use sha2::{Digest, Sha256};

pub(crate) fn dev_signing_configured() -> bool {
    dev_updates::dev_signing_configured()
}

pub(crate) fn sync_watch_task() -> Result<(), String> {
    let want = task_enabled_for_channel(update_channel(), autoupdate_enabled(), dev_autoupdate_enabled());
    if want { register_watch_task() } else { crate::task::set_enabled(TASK, false) }
}

pub(crate) fn set_dev_autoupdate(on: bool) -> Result<String, String> {
    run("reg", &["add", ARP, "/v", DEV_AUTO_UPDATE_VALUE, "/t", "REG_DWORD", "/d", if on { "1" } else { "0" }, "/f"])?;
    sync_watch_task()?;
    let msg = if on {
        t!("автообновление dev-канала включено", "developer auto-update enabled", ar: "تم تفعيل التحديث التلقائي لقناة المطورين", ja: "開発者チャンネルの自動更新を有効にしました", pt: "atualização automática do canal dev ativada", zh: "已启用开发者频道自动更新", cs: "automatické aktualizace vývojářského kanálu zapnuty", es: "actualización automática de desarrollo activada", de: "Auto-Update für Entwickler-Kanal aktiviert", fr: "mise à jour auto du canal dev activée", tr: "geliştirici kanalı otomatik güncelleme etkin", tw: "已啟用開發者頻道自動更新", ko: "개발자 채널 자동 업데이트 사용", uk: "автооновлення dev-каналу ввімкнено", pl: "włączono automatyczne aktualizacje kanału dev")
    } else {
        t!("автообновление dev-канала отключено", "developer auto-update disabled", ar: "تم تعطيل التحديث التلقائي لقناة المطورين", ja: "開発者チャンネルの自動更新を無効にしました", pt: "atualização automática do canal dev desativada", zh: "已禁用开发者频道自动更新", cs: "automatické aktualizace vývojářského kanálu vypnuty", es: "actualización automática de desarrollo desactivada", de: "Auto-Update für Entwickler-Kanal deaktiviert", fr: "mise à jour auto du canal dev désactivée", tr: "geliştirici kanalı otomatik güncelleme devre dışı", tw: "已停用開發者頻道自動更新", ko: "개발자 채널 자동 업데이트 사용 안 함", uk: "автооновлення dev-каналу вимкнено", pl: "wyłączono automatyczne aktualizacje kanału dev")
    };
    Ok(msg.into())
}

pub(crate) fn set_dev_notify_only(on: bool) -> Result<String, String> {
    if !on && !dev_signing_configured() { return Err(DevError::SigningKeyMissing.message()); }
    run("reg", &["add", ARP, "/v", DEV_NOTIFY_ONLY_VALUE, "/t", "REG_DWORD", "/d", if on { "1" } else { "0" }, "/f"])?;
    let msg = if on {
        t!("уведомления dev-канала перед установкой включены", "developer notify-before-install enabled", ar: "تم تفعيل إشعار قناة المطورين قبل التثبيت", ja: "開発者チャンネルのインストール前通知を有効にしました", pt: "notificação antes de instalar no canal dev ativada", zh: "已启用开发者频道安装前通知", cs: "upozornění před instalací ve vývojářském kanálu zapnuto", es: "notificación previa de desarrollo activada", de: "Benachrichtigung vor Installation im Entwickler-Kanal aktiviert", fr: "notification avant installation du canal dev activée", tr: "geliştirici kanalı yükleme öncesi bildirimi etkin", tw: "已啟用開發者頻道安裝前通知", ko: "개발자 채널 설치 전 알림 사용", uk: "сповіщення dev-каналу перед встановленням увімкнено", pl: "włączono powiadamianie przed instalacją w kanale dev")
    } else {
        t!("автоматическая установка подписанных dev-сборок включена", "automatic signed developer installs enabled", ar: "تم تفعيل التثبيت التلقائي لإصدارات المطورين الموقّعة", ja: "署名済み開発者ビルドの自動インストールを有効にしました", pt: "instalação automática de builds dev assinadas ativada", zh: "已启用已签名开发者构建的自动安装", cs: "automatická instalace podepsaných vývojářských sestavení zapnuta", es: "instalación automática de compilaciones dev firmadas activada", de: "automatische Installation signierter Entwickler-Builds aktiviert", fr: "installation automatique des builds dev signés activée", tr: "imzalı geliştirici derlemelerinin otomatik kurulumu etkin", tw: "已啟用已簽章開發者建置的自動安裝", ko: "서명된 개발자 빌드 자동 설치 사용", uk: "автоматичне встановлення підписаних dev-збірок увімкнено", pl: "włączono automatyczną instalację podpisanych kompilacji dev")
    };
    Ok(msg.into())
}

fn verify_candidate_order(installed: Option<&DevBuildIdentity>, sha: &str, run_num: u64, run_id: u64, arch: Arch, version: &str) -> Result<(), String> {
    let dummy = DevBuild {
        run_id, run_number: run_num, commit_sha: sha.to_string(), arch,
        artifact_id: 1, artifact_name: String::new(), size_bytes: 1, sha256: String::new(),
        download_url: String::new(), expires_at: None,
    };
    match compare_dev_build(installed, &dummy) {
        DevUpdateDecision::UpdateAvailable => Ok(()),
        DevUpdateDecision::UpToDate => Err(format!("already installed: Commit {}", sha.get(..7).unwrap_or(sha))),
        DevUpdateDecision::DowngradeRefused => Err(format!("older developer build refused ({run_num}/{run_id}, {version})")),
    }
}

struct DevStageGuard(PathBuf);
impl Drop for DevStageGuard {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn make_stage_dir() -> Result<DevStageGuard, String> {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = home().join(format!("dev-stage-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(DevStageGuard(dir))
}

fn session_interactive_and_system() -> (bool, bool) {
    use windows_sys::Win32::{
        Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
        System::{RemoteDesktop::ProcessIdToSessionId, Threading::{GetCurrentProcess, OpenProcessToken}},
    };
    const SYSTEM_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
    unsafe {
        let mut sid = 0u32;
        let interactive = ProcessIdToSessionId(std::process::id(), &mut sid) != 0 && sid != 0;
        let mut tok: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 || tok.is_null() {
            return (false, true); // fail closed
        }
        #[repr(C, align(8))]
        struct Buf([u8; 128]);
        let mut buf = Buf([0u8; 128]);
        let mut len = 0u32;
        let is_system = if GetTokenInformation(tok, TokenUser, buf.0.as_mut_ptr().cast(), size_of::<Buf>() as u32, &mut len) != 0 && (len as usize) >= size_of::<TOKEN_USER>() {
            let u = &*(buf.0.as_ptr() as *const TOKEN_USER);
            u.User.Sid.is_null() || EqualSid(u.User.Sid, SYSTEM_SID.as_ptr() as *mut _) != 0
        } else {
            true // fail closed
        };
        CloseHandle(tok);
        (interactive, is_system)
    }
}

fn finish_dev_swap(
    lock: UpdateLock,
    staged_exe: &Path,
    expected: &DevBuildIdentity,
    signed: bool,
    unattended: bool,
    prog: &mut DevProgressGuard,
) -> Result<String, String> {
    let h = home();
    let target = self_exe();
    let mut lock_opt = Some(lock);
    let (outcome, post_lock) = execute_dev_swap_in(
        &h,
        &target,
        expected,
        || {
            if unattended {
                if !unattended_signed_allowed(update_channel(), dev_autoupdate_enabled(), dev_notify_only_enabled(), dev_signing_configured()) {
                    return Err("unattended developer auto-update preferences changed before install".into());
                }
            } else if update_channel() != UpdateChannel::Developer {
                return Err("update channel switched away from Developer before install".into());
            }
            Ok(())
        },
        || {
            prog.step(65, "Installing WinRust.exe…");
            swap::swap_launcher(staged_exe, &target)
        },
        swap::restore_launcher,
        || {
            prog.step(80, "Refreshing installed plugins…");
            drop(lock_opt.take());
            run_self_apply()
        },
        || {
            for _ in 0..10 {
                if let Some(l) = UpdateLock::acquire() { return Ok(l); }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            Err("autoupdate: already running".into())
        },
    );
    finalize_dev_outcome(outcome, post_lock, expected, signed, prog, |is_signed, status| {
        let _ = if is_signed {
            i18n::install::write_dev_update_state_signed(now_secs(), None, true, status)
        } else {
            i18n::install::write_dev_update_state(now_secs(), None, status)
        };
    })
}

/// Signed install from the Ed25519-verified rolling `dev` pre-release.
/// When `unattended == true`, revalidates opt-in, auto-update, notify-only, and signing key before downloading AND before swapping.
pub(crate) fn install_signed_dev(commit_sha: &str, run_id: u64, unattended: bool) -> Result<String, String> {
    if !dev_signing_configured() { return Err(DevError::SigningKeyMissing.message()); }
    if unattended && !unattended_signed_allowed(update_channel(), dev_autoupdate_enabled(), dev_notify_only_enabled(), true) {
        return Err("unattended developer auto-update is disabled".into());
    }
    let Some(lock) = UpdateLock::acquire() else { return Err("autoupdate: already running".into()); };
    let mut prog = DevProgressGuard::start(10, "Verifying signed manifest…");
    let res = (|| -> Result<String, String> {
        sweep();
        let arch = Arch::current().ok_or_else(|| DevError::UnsupportedArch.message())?;
        let m = probe_signed_dev(arch)?.ok_or_else(|| "signed developer release not found".to_string())?;
        if !m.commit_sha.eq_ignore_ascii_case(commit_sha.trim()) || m.run_id != run_id {
            return Err("developer release changed; check again".into());
        }
        verify_candidate_order(installed_dev_build().as_ref(), &m.commit_sha, m.run_number, m.run_id, arch, &m.version)?;
        let stage = make_stage_dir()?;
        let staged_exe = stage.0.join("WinRust.exe");
        prog.step(30, "Downloading signed developer build…");
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&staged_exe).map_err(|e| e.to_string())?;
        struct HashW<'a> { f: &'a mut fs::File, h: Sha256 }
        impl std::io::Write for HashW<'_> {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.f.write_all(b)?; self.h.update(b); Ok(b.len()) }
            fn flush(&mut self) -> std::io::Result<()> { self.f.flush() }
        }
        let mut hw = HashW { f: &mut f, h: Sha256::new() };
        download_public_dev_asset(&m.asset_url(), MAX_INSTALLER_BYTES, &mut hw).map_err(|e| e.message())?;
        let got_sha = dev_updates::hex_lower(&hw.h.finalize());
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        if !got_sha.eq_ignore_ascii_case(&m.sha256) {
            return Err("signed developer build SHA-256 mismatch".into());
        }
        prog.step(55, "Validating embedded build identity…");
        let emb = extract_embedded_dev_identity_from_exe(&staged_exe, &m.commit_sha, m.run_id, m.run_number, arch).map_err(|e| e.to_string())?;
        let expected = verify_staged_dev_identity(emb, &m.commit_sha, m.run_id, m.run_number, arch, Some(&m.version))?;
        finish_dev_swap(lock, &staged_exe, &expected, true, unattended, &mut prog)
    })();
    if let Err(e) = &res && !prog.is_finished() { prog.finish_err("Failed", e); }
    res
}

/// Explicit per-build confirmed install for unsigned GitHub Actions artifacts.
/// Rejects SYSTEM / non-interactive callers unconditionally and extracts the actual build version from the staged exe.
pub(crate) fn install_unsigned_dev_with_consent(
    zip_path: &Path,
    commit_sha: &str,
    run_id: u64,
    artifact_id: u64,
    confirm: impl FnOnce(&DevBuild) -> bool,
) -> Result<String, String> {
    let (interactive, is_system) = session_interactive_and_system();
    verify_unsigned_consent(interactive, is_system, true)?;
    if !dev_updates::is_valid_commit_sha(commit_sha) || run_id == 0 || artifact_id == 0 {
        return Err("invalid unsigned build parameters".into());
    }
    let Some(lock) = UpdateLock::acquire() else { return Err("autoupdate: already running".into()); };
    let mut prog = DevProgressGuard::start(15, "Re-verifying GitHub Actions metadata…");
    let res = (|| -> Result<String, String> {
        sweep();
        let arch = Arch::current().ok_or_else(|| DevError::UnsupportedArch.message())?;
        let build = dev_updates::find_build_by_ids(arch, run_id, artifact_id, &WinHttpClient).map_err(|e| e.message())?;
        if !build.commit_sha.eq_ignore_ascii_case(commit_sha) {
            return Err("commit mismatch".into());
        }
        let stage = make_stage_dir()?;
        let staged_exe = stage.0.join("WinRust.exe");
        prog.step(35, "Verifying and extracting archive…");
        extract_verified_installer_to(zip_path, &build.sha256, build.size_bytes, &staged_exe).map_err(|e| e.message())?;
        prog.step(50, "Validating embedded build identity…");
        let emb = extract_embedded_dev_identity_from_exe(&staged_exe, &build.commit_sha, build.run_id, build.run_number, arch).map_err(|e| e.to_string())?;
        let expected = verify_staged_dev_identity(emb, &build.commit_sha, build.run_id, build.run_number, arch, None)?;
        verify_candidate_order(installed_dev_build().as_ref(), &expected.commit_sha, expected.run_number, expected.run_id, arch, &expected.version)?;
        prog.step(55, "Waiting for explicit confirmation…");
        verify_unsigned_consent(interactive, is_system, confirm(&build))?;
        finish_dev_swap(lock, &staged_exe, &expected, false, false, &mut prog)
    })();
    if let Err(e) = &res && !prog.is_finished() { prog.finish_err("Failed", e); }
    res
}

/// CLI dispatch for Developer Channel auto-update subcommands (unsigned install ALWAYS prompts interactively).
pub(crate) fn dev_cli(words: &[&str]) -> Result<String, String> {
    match words {
        ["autoupdate", "dev-auto", "on"] => set_dev_autoupdate(true),
        ["autoupdate", "dev-auto", "off"] => set_dev_autoupdate(false),
        ["autoupdate", "dev-notify", "on"] => set_dev_notify_only(true),
        ["autoupdate", "dev-notify", "off"] => set_dev_notify_only(false),
        ["autoupdate", "dev-check"] => dev_channel::probe_dev_outcome().map(|_| "ok".into()).map_err(|e| e.message()),
        ["autoupdate", "dev-apply", sha, rid] => rid.parse::<u64>().map_err(|_| "invalid run_id".into()).and_then(|id| install_signed_dev(sha, id, false)),
        ["autoupdate", "dev-install-unsigned", zip, sha, rid, aid] => {
            let r = rid.parse::<u64>().map_err(|_| "invalid run_id".to_string())?;
            let a = aid.parse::<u64>().map_err(|_| "invalid artifact_id".to_string())?;
            install_unsigned_dev_with_consent(Path::new(zip), sha, r, a, |b| {
                let s = b.sha256.get(..12).unwrap_or(&b.sha256);
                i18n::dialog::ask(null_mut(), &unsigned_install_spec(b.short_sha(), b.run_number, s)) == i18n::dialog::BTN_PRIMARY
            })
        }
        _ => Err("usage: autoupdate dev-auto|dev-notify on|off | dev-check | dev-apply | dev-install-unsigned".into()),
    }
}
