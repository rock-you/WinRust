//! Developer update channel state transitions, anonymous probing, and verified Stable restoration.
use super::*;
pub(crate) use super::channel_logic::DevProbeOutcome;
pub(super) use super::channel_logic::{
    did_apply_newer_stable, evaluate_dev_probe, evaluate_signed_dev_probe, expected_plugin_marker,
    parse_embedded_dev_build, pending_in as plugins_refresh_pending_in,
    record_manual_build_in, retry_installed_apply_in, run_restore_stage2_in,
    run_stage2_with_dev_backup_in, write_plugin_markers_in,
};
pub(super) use i18n::install::should_refresh_plugins;
use i18n::install::DevBuildIdentity;

include!(concat!(env!("OUT_DIR"), "/dev_build.rs"));

pub(super) fn embedded_dev_build() -> Option<DevBuildIdentity> {
    parse_embedded_dev_build(EMBEDDED_DEV_BUILD)
}
use i18n::dev_updates::{self, Arch, DevError, WinHttpClient};
use i18n::install::{
    DEV_WAIT_BASELINE_VALUE, UPDATE_CHANNEL_VALUE,
    UpdateChannel, dev_wait_baseline,
    installed_dev_build, should_offer_stable_after_wait, write_dev_update_state,
};

pub(super) use i18n::install::{clear_wait_baseline_reg, persist_stable_channel_reg};

pub(crate) fn set_channel(channel: UpdateChannel) -> Result<String, String> {
    let val = channel.to_dword().to_string();
    run("reg", &["add", ARP, "/v", UPDATE_CHANNEL_VALUE, "/t", "REG_DWORD", "/d", &val, "/f"])?;
    if channel == UpdateChannel::Developer {
        let _ = run("reg", &["delete", ARP, "/v", DEV_WAIT_BASELINE_VALUE, "/f"]);
        if let Err(e) = dev_install::sync_watch_task() { log(&format!("set_channel sync_watch_task: {e}")); }
        return Ok(t!("Канал обновлений: Developer", "Update channel: Developer", ar: "قناة التحديث: المطور", ja: "更新チャンネル: 開発者", pt: "Canal de atualização: Desenvolvedor", zh: "更新频道：开发者", cs: "Kanál aktualizací: Vývojář", es: "Canal de actualización: Desarrollador", de: "Update-Kanal: Entwickler", fr: "Canal de mise à jour : Développeur", tr: "Güncelleme kanalı: Geliştirici", tw: "更新頻道：開發者", ko: "업데이트 채널: 개발자", uk: "Канал оновлень: Developer", pl: "Kanał aktualizacji: Deweloper").into());
    }
    if let Err(e) = dev_install::sync_watch_task() { log(&format!("set_channel sync_watch_task: {e}")); }
    Ok(t!("Канал обновлений: Stable", "Update channel: Stable", ar: "قناة التحديث: مستقر", ja: "更新チャンネル: 安定版", pt: "Canal de atualização: Estável", zh: "更新频道：稳定版", cs: "Kanál aktualizací: Stable", es: "Canal de actualización: Estable", de: "Update-Kanal: Stable", fr: "Canal de mise à jour : Stable", tr: "Güncelleme kanalı: Kararlı", tw: "更新頻道：穩定版", ko: "업데이트 채널: 안정판", uk: "Канал оновлень: Stable", pl: "Kanał aktualizacji: Stable").into())
}

/// Switches channel back to Stable without downgrading, waiting until a Stable release newer than `baseline`.
pub(crate) fn wait_for_next_stable(baseline: &str) -> Result<String, String> {
    if ver(baseline.trim()).is_none() {
        return Err(tf!("Неверная версия Stable: {baseline}", "Invalid Stable version: {baseline}", ar: "إصدار مستقر غير صالح: {baseline}", ja: "無効な安定版バージョン: {baseline}", pt: "Versão Estável inválida: {baseline}", zh: "无效的稳定版版本：{baseline}", cs: "Neplatná verze Stable: {baseline}", es: "Versión Estable no válida: {baseline}", de: "Ungültige Stable-Version: {baseline}", fr: "Version Stable non valide : {baseline}", tr: "Geçersiz Kararlı sürüm: {baseline}", tw: "無效的穩定版版本：{baseline}", ko: "잘못된 안정판 버전: {baseline}", uk: "Неправильна версія Stable: {baseline}", pl: "Nieprawidłowa wersja Stable: {baseline}"));
    }
    run("reg", &["add", ARP, "/v", UPDATE_CHANNEL_VALUE, "/t", "REG_DWORD", "/d", "0", "/f"])?;
    run("reg", &["add", ARP, "/v", DEV_WAIT_BASELINE_VALUE, "/t", "REG_SZ", "/d", baseline.trim(), "/f"])?;
    if let Err(e) = dev_install::sync_watch_task() { log(&format!("wait_for_next_stable sync_watch_task: {e}")); }
    let _ = write_dev_update_state(now_secs(), None, &format!("Waiting for Stable newer than {}", baseline.trim()));
    Ok(tf!("Ожидание следующего стабильного выпуска после {}", "Waiting for next Stable release after {}", ar: "بانتظار الإصدار المستقر التالي بعد {}", ja: "{} の次の安定版リリースを待機中", pt: "Aguardando próxima versão Estável após {}", zh: "正在等待 {} 之后的下一个稳定版", cs: "Čekání na další vydání Stable po {}", es: "Esperando la próxima versión Estable tras {}", de: "Warten auf nächstes Stable-Release nach {}", fr: "En attente de la prochaine version Stable après {}", tr: "{} sonrasındaki Kararlı sürüm bekleniyor", tw: "將等待 {} 之後的下一個穩定版發行", ko: "{} 이후 다음 안정판 릴리스 대기 중", uk: "Очікування наступного стабільного випуску після {}", pl: "Oczekiwanie na kolejne wydanie Stable po {}", baseline.trim()))
}

/// Explicitly restores the owner-signed official Stable release (`approved_ver`).
/// Allows same-version or older Stable restoration ONLY here, keeping full Ed25519 + SHA-256 verification mandatory.
pub(crate) fn return_to_stable(approved_ver: &str) -> Result<String, String> {
    if ver(approved_ver.trim()).is_none() {
        return Err(tf!("Неверная версия Stable: {approved_ver}", "Invalid Stable version: {approved_ver}", ar: "إصدار مستقر غير صالح: {approved_ver}", ja: "無効な安定版バージョン: {approved_ver}", pt: "Versão Estável inválida: {approved_ver}", zh: "无效的稳定版版本：{approved_ver}", cs: "Neplatná verze Stable: {approved_ver}", es: "Versión Estable no válida: {approved_ver}", de: "Ungültige Stable-Version: {approved_ver}", fr: "Version Stable non valide : {approved_ver}", tr: "Geçersiz Kararlı sürüm: {approved_ver}", tw: "無效的穩定版版本：{approved_ver}", ko: "잘못된 안정판 버전: {approved_ver}", uk: "Неправильна версія Stable: {approved_ver}", pl: "Nieprawidłowa wersja Stable: {approved_ver}"));
    }
    if !i18n::install::RELEASES_FIT_CPU {
        return Err(i18n::install::no_release_for_cpu());
    }
    let Some(lock) = UpdateLock::acquire() else {
        return Err(t!("обновление уже выполняется", "autoupdate: already running", ar: "التحديث التلقائي: يعمل بالفعل", ja: "自動更新: 実行中です", pt: "autoupdate: já em execução", zh: "自动更新：正在运行", cs: "autoaktualizace: již běží", es: "actualización automática: ya está en ejecución", de: "Auto-Update: läuft bereits", fr: "mise à jour automatique : déjà en cours", tr: "otomatik güncelleme: zaten çalışıyor", tw: "自動更新：正在執行中", ko: "자동 업데이트: 이미 실행 중", uk: "автооновлення: уже виконується", pl: "autoaktualizacja: już działa").into());
    };
    sweep();
    let work = home().join(format!("update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let cfg = ReleaseConfig { base: BASE, approved: Some(approved_ver.trim()), work: &work, home: &home(), running_own: None, key: KEY };
    let r = engine::check_release_with_restore(&cfg, true, &CurlTransport, &targets, &put);
    let swapped_self = r.as_ref().is_ok_and(|m| m.contains("WinRust.exe"));
    if swapped_self {
        sync_arp_version(approved_ver.trim());
    }
    let _ = fs::remove_dir_all(&work);
    let own = if r.is_err() {
        Ok(String::new())
    } else {
        let me = env::current_exe().ok().and_then(|p| p.canonicalize().ok());
        let is_installed = me.is_some() && me == self_exe().canonicalize().ok();
        if swapped_self || !is_installed {
            // Release UpdateLock before spawning the installed `WinRust.exe autoupdate apply`.
            drop(lock);
        }
        run_restore_stage2_in(
            &home(),
            approved_ver.trim(),
            swapped_self,
            is_installed,
            |use_child| {
                if use_child {
                    run_self_apply()
                } else {
                    let w2 = home().join(format!("update-self-{}", std::process::id()));
                    let _ = fs::create_dir_all(&w2);
                    let out = from_self(&w2);
                    let _ = fs::remove_dir_all(&w2);
                    out
                }
            },
            persist_stable_channel_reg,
            clear_wait_baseline_reg,
        )
    };
    let res = combine_outcomes(r, own);
    match &res {
        Ok(m) => {
            if PLUGINS.iter().any(|p| (p.installed)()) {
                let _ = dev_install::sync_watch_task();
            }
            log(&format!("autoupdate return-stable: {m}"));
            save_state(None, "Up to date");
        }
        Err(e) => {
            log(&format!("autoupdate return-stable: ERROR {e}"));
            save_state(None, &i18n::install::friendly_update_error(e));
        }
    }
    res
}

/// Fetches the latest Stable manifest version over stdout without creating temp files or writing `update-state.txt`.
pub(crate) fn probe_stable_version_readonly() -> Result<String, String> {
    if !i18n::install::RELEASES_FIT_CPU {
        return Err(i18n::install::no_release_for_cpu());
    }
    i18n::install::latest_stable_version()
}

/// Strictly retries `autoupdate apply` on the installed `WinRust.exe` without ever falling back to downloads or Stable.
pub(crate) fn retry_plugin_refresh() -> Result<(), String> {
    let me = env::current_exe().map_err(|e| e.to_string())?;
    let target = self_exe();
    let same = me.canonicalize().ok().zip(target.canonicalize().ok()).is_some_and(|(a, b)| a == b);
    retry_installed_apply_in(
        &me,
        &target,
        &home(),
        |exe, args| {
            if same {
                autoupdate_apply()
            } else {
                let o = Command::new(exe).args(args).creation_flags(0x0800_0000).output().map_err(|e| format!("autoupdate apply: {e}"))?;
                let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                if o.status.success() {
                    Ok(out)
                } else if !err.is_empty() {
                    Err(err)
                } else if !out.is_empty() {
                    Err(out)
                } else {
                    Err(format!("autoupdate apply: exit {}", o.status))
                }
            }
        },
        persist_stable_channel_reg,
        clear_wait_baseline_reg,
    )
}

/// Strictly anonymous check for the newest eligible `main` build or pending local plugin refresh.
/// Never invokes GCM, never downloads or executes unsigned artifacts, and never reports UpToDate while plugins are pending.
pub(crate) fn probe_dev_outcome() -> Result<DevProbeOutcome, DevError> {
    let installed = installed_dev_build();
    let pending = plugins_refresh_pending_in(&home(), current());
    if pending {
        let note = match &installed {
            Some(id) => format!("Plugin refresh pending for Commit {}", id.short_sha()),
            None => "Plugin refresh pending".into(),
        };
        let _ = write_dev_update_state(now_secs(), None, &note);
        return Ok(DevProbeOutcome::RefreshPending(installed));
    }
    let arch = Arch::current().ok_or(DevError::UnsupportedArch)?;
    // Prefer the Ed25519-signed rolling `dev` pre-release when a signing key is configured.
    match dev_install::probe_signed_dev(arch) {
        Ok(Some(m)) => {
            return match evaluate_signed_dev_probe(installed.as_ref(), &m, false) {
                DevProbeOutcome::SignedAvailable(m) => {
                    let meta = dev_updates::DevBuild {
                        run_id: m.run_id, run_number: m.run_number, commit_sha: m.commit_sha.clone(), arch: m.arch,
                        artifact_id: 0, artifact_name: m.asset_name.clone(), size_bytes: 0, sha256: m.sha256.clone(),
                        download_url: m.asset_url(), expires_at: None,
                    };
                    let _ = i18n::install::write_dev_update_state_signed(now_secs(), Some(&meta), true, &format!("Commit {} available (signed)", m.short_sha()));
                    Ok(DevProbeOutcome::SignedAvailable(m))
                }
                DevProbeOutcome::RefreshPending(id) => {
                    let _ = write_dev_update_state(now_secs(), None, "Plugin refresh pending");
                    Ok(DevProbeOutcome::RefreshPending(id))
                }
                _ => {
                    let _ = write_dev_update_state(now_secs(), None, "Up to date");
                    Ok(DevProbeOutcome::UpToDate)
                }
            };
        }
        Ok(None) => {}
        Err(e) => {
            let err = DevError::InvalidResponse(e);
            let _ = write_dev_update_state(now_secs(), None, &err.message());
            return Err(err);
        }
    }
    match dev_updates::discover_latest(arch, &WinHttpClient) {
        Ok(build) => match evaluate_dev_probe(installed.as_ref(), &build, false) {
            DevProbeOutcome::UpdateAvailable(b) => {
                let _ = i18n::install::write_dev_update_state_signed(now_secs(), Some(&b), false, &format!("Commit {} available", b.short_sha()));
                Ok(DevProbeOutcome::UpdateAvailable(b))
            }
            DevProbeOutcome::RefreshPending(id) => {
                let _ = write_dev_update_state(now_secs(), None, "Plugin refresh pending");
                Ok(DevProbeOutcome::RefreshPending(id))
            }
            _ => {
                let _ = write_dev_update_state(now_secs(), None, "Up to date");
                Ok(DevProbeOutcome::UpToDate)
            }
        },
        Err(e) => {
            let _ = write_dev_update_state(now_secs(), None, &e.message());
            Err(e)
        }
    }
}

/// Returns whether a Stable update `stable_ver` should proceed given any active wait-for-next-stable baseline.
pub(super) fn stable_allowed_by_wait(stable_ver: &str) -> bool {
    match dev_wait_baseline() {
        Some(baseline) => should_offer_stable_after_wait(&baseline, stable_ver),
        None => true,
    }
}
