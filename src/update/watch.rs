use super::*;

/// A newer signed release than this one, found by the installer window (None until found, or when up to date).
pub(crate) static NEWER: Mutex<Option<String>> = Mutex::new(None);

/// This build's version. Not the installed one: an old WinRust.exe then called itself new and hid the update (#311).
pub(crate) fn current() -> &'static str {
    concat!("v", env!("CARGO_PKG_VERSION"))
}

/// Asks GitHub for the latest signed manifest (only to compare versions, nothing is installed); remembers a newer one in `NEWER`.
pub(crate) fn look_for_update() -> Option<String> {
    let r = probe().ok().flatten();
    *NEWER.lock().unwrap() = r.clone();
    r
}

pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Checks real internet reachability through Windows' documented `INetworkListManager` COM API.
pub(crate) fn internet_online() -> bool {
    use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NLM_CONNECTIVITY_IPV4_INTERNET, NLM_CONNECTIVITY_IPV6_INTERNET, NetworkListManager};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(nlm) = CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL) else {
            return false;
        };
        let Ok(c) = nlm.GetConnectivity() else {
            return false;
        };
        (c.0 & (NLM_CONNECTIVITY_IPV4_INTERNET.0 | NLM_CONNECTIVITY_IPV6_INTERNET.0)) != 0
    }
}

/// Whether Windows counts the data of the connection used for the internet: mobile broadband, a phone's hotspot, or "Metered
/// connection" switched on in Windows' settings. False when Windows does not tell.
pub(crate) fn metered() -> bool {
    use windows::Win32::Networking::NetworkListManager::{INetworkCostManager, NetworkListManager};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    let mut cost = 0;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance::<_, INetworkCostManager>(&NetworkListManager, None, CLSCTX_ALL).and_then(|m| m.GetCost(&mut cost, null())).is_ok()
            && schedule::is_metered(cost)
    }
}

pub(super) fn save_state(latest: Option<&str>, note: &str) {
    let _ = i18n::install::write_update_state(now_secs(), latest, note);
}


/// One background check (`WinRust.exe autoupdate watch`, started every hour by the WinRust-update task): no window, no tray icon.
/// Up to 0.8.8 this was a loop that never ended; the name stays because installed tasks call it.
pub(crate) fn autoupdate_watch() -> Result<String, String> {
    crate::install::purge_old_quarantine();
    if i18n::install::update_channel() == i18n::install::UpdateChannel::Developer {
        if !i18n::install::dev_autoupdate_enabled() {
            return Ok(t!("автообновление отключено", "autoupdate: disabled", ar: "التحديث التلقائي: معطّل", ja: "自動更新: 無効", pt: "autoupdate: desativado", zh: "自动更新：已禁用", cs: "autoaktualizace: vypnuta", es: "autoupdate: desactivado", de: "autoupdate: deaktiviert", fr: "autoupdate : désactivé", tr: "autoupdate: devre dışı", tw: "自動更新：已停用", ko: "자동 업데이트: 사용 안 함", uk: "автооновлення: вимкнено", pl: "autoaktualizacja: wyłączona").into());
        }
        if !internet_online() {
            return Ok("autoupdate watch: offline".into());
        }
        let notify = i18n::install::dev_notify_only_enabled() || metered();
        match dev_channel::probe_dev_outcome().map_err(|e| e.message()).inspect_err(|e| log(&format!("autoupdate watch (dev): {e}")))? {
            dev_channel::DevProbeOutcome::SignedAvailable(m) => {
                match i18n::install::dev_watch_action(true, notify, true, true) {
                    i18n::install::DevWatchAction::InstallSigned => {
                        return dev_install::install_signed_dev(&m.commit_sha, m.run_id, true);
                    }
                    i18n::install::DevWatchAction::Notify => remind(&format!("dev-{}", m.short_sha()), Some(schedule::AGAIN)),
                    i18n::install::DevWatchAction::Skip => {}
                }
            }
            dev_channel::DevProbeOutcome::UpdateAvailable(build) => {
                // Unsigned artifacts never auto-install; always notify and require explicit per-build confirmation.
                if i18n::install::dev_watch_action(true, notify, false, true) == i18n::install::DevWatchAction::Notify {
                    remind(&format!("dev-{}", build.short_sha()), Some(schedule::AGAIN));
                }
            }
            dev_channel::DevProbeOutcome::RefreshPending(Some(id)) => {
                log(&format!("autoupdate watch (dev): plugin refresh pending for Commit {}", id.short_sha()));
                remind(&format!("dev-{}-refresh", id.short_sha()), Some(schedule::AGAIN));
            }
            dev_channel::DevProbeOutcome::RefreshPending(None) => {
                log("autoupdate watch (dev): plugin refresh pending");
                remind("dev-refresh", Some(schedule::AGAIN));
            }
            dev_channel::DevProbeOutcome::UpToDate => {}
        }
        return Ok(String::new());
    }
    if !autoupdate_enabled() {
        return Ok(t!("автообновление отключено", "autoupdate: disabled", ar: "التحديث التلقائي: معطّل", ja: "自動更新: 無効", pt: "autoupdate: desativado", zh: "自动更新：已禁用", cs: "autoaktualizace: vypnuta", es: "autoupdate: desactivado", de: "autoupdate: deaktiviert", fr: "autoupdate : désactivé", tr: "autoupdate: devre dışı", tw: "自動更新：已停用", ko: "자동 업데이트: 사용 안 함", uk: "автооновлення: вимкнено", pl: "autoaktualizacja: wyłączona").into());
    }
    if !internet_online() {
        return Ok("autoupdate watch: offline".into()); // the task only knows that some network is up
    }
    if i18n::install::dev_wait_baseline().is_some() {
        let Some(v) = probe().inspect_err(|e| log(&format!("autoupdate watch (wait-stable): {e}")))? else {
            return Ok(String::new());
        };
        if !dev_channel::stable_allowed_by_wait(&v) {
            return Ok(String::new());
        }
    }
    if i18n::install::notify_only_enabled() {
        if let Some(v) = probe_latest().inspect_err(|e| log(&format!("autoupdate watch: {e}")))? {
            remind(&v, Some(schedule::AGAIN));
        }
        return Ok(String::new());
    }
    // A release is about 50 MB: where the data is counted, ask first. Back on another connection it installs by itself.
    if metered() && let Some(v) = probe_latest().inspect_err(|e| log(&format!("autoupdate watch: {e}")))? {
        let dev = i18n::install::installed_dev_build().is_some();
        if schedule::needs_download(&v, fs::read_to_string(version_file()).ok().as_deref(), dev) {
            log(&format!("autoupdate watch: {v}: metered connection, not downloaded"));
            remind(&v, Some(schedule::AGAIN));
            return Ok(String::new());
        }
    }
    // Default matches upstream behavior: silent background apply when Auto-update is on.
    let r = autoupdate(None);
    if r.is_ok() && !i18n::install::stale_components(&i18n::install::installed_components()).is_empty() {
        remind(&tracked_version(), None); // programs still run their old copy until they are restarted
    }
    r
}

fn notified_file() -> PathBuf {
    home().join("notified.txt")
}

pub(super) fn mark_notified(version: &str) {
    let _ = fs::write(notified_file(), version);
}

/// Shows the popup when it is due. One that nobody could see (a game in front, nobody signed in) is tried again next hour.
fn remind(version: &str, again: Option<std::time::Duration>) {
    let text = fs::read_to_string(notified_file()).ok();
    let age = fs::metadata(notified_file()).and_then(|m| m.modified()).ok().map(|t| t.elapsed().unwrap_or_default());
    if schedule::due(text.as_deref().zip(age), version, again) && notify_user_update(version) {
        mark_notified(version);
    }
}

/// Launches the fullscreen-safe update popup (`WinRust Updater.exe --notify <ver>`).
/// From an interactive session it checks `is_fullscreen_or_busy()` first; from Session 0 (SYSTEM)
/// it launches into the active console user's session so the popup itself checks fullscreen state there.
/// False when nobody saw it.
pub(crate) fn notify_user_update(version: &str) -> bool {
    let exe = {
        let s = self_exe();
        let u = i18n::install::updater_exe();
        if i18n::install::settings_installed() && s.is_file() {
            s
        } else if u.is_file() {
            u
        } else {
            s
        }
    };
    if !exe.is_file() {
        return false;
    }
    let mut my_session = 0u32;
    let ok = unsafe {
        use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
        ProcessIdToSessionId(std::process::id(), &mut my_session) != 0
    };
    if ok && my_session != 0 {
        return !i18n::install::is_fullscreen_or_busy() && Command::new(exe).args(["--notify", version]).creation_flags(0x0800_0000).spawn().is_ok();
    }
    // Session 0 (SYSTEM watcher): launch inside the active console user's session.
    spawn_notify_in_console_session(&exe, version)
}

/// Exit code of `--notify` when a fullscreen program kept the popup away.
pub(crate) const NOTIFY_SUPPRESSED: u32 = 3;

pub(super) fn spawn_notify_in_console_session(exe: &Path, version: &str) -> bool {
    use windows_sys::Win32::{
        Security::{DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TOKEN_ALL_ACCESS, TokenLinkedToken, TokenPrimary},
        System::{
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken},
            Threading::{CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, GetExitCodeProcess, PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject},
        },
    };
    unsafe {
        let sid = WTSGetActiveConsoleSessionId();
        if sid == u32::MAX {
            return false;
        }
        let mut user_tok: HANDLE = null_mut();
        if WTSQueryUserToken(sid, &mut user_tok) == 0 {
            return false;
        }
        // Prefer linked elevated token so a requireAdministrator exe can open inside the user's session without error 740.
        let mut linked: HANDLE = null_mut();
        let mut ret = 0u32;
        let use_tok = if GetTokenInformation(user_tok, TokenLinkedToken, (&mut linked as *mut HANDLE).cast(), size_of::<HANDLE>() as u32, &mut ret) != 0 && !linked.is_null() {
            linked
        } else {
            user_tok
        };
        let mut prim: HANDLE = null_mut();
        let dup = DuplicateTokenEx(use_tok, TOKEN_ALL_ACCESS, null(), SecurityImpersonation, TokenPrimary, &mut prim) != 0;
        if !linked.is_null() {
            CloseHandle(linked);
        }
        CloseHandle(user_tok);
        if !dup {
            return false;
        }
        // The popup must see the console user's USERPROFILE/APPDATA/TEMP, not SYSTEM's (#2326): from Session 0 a null
        // environment block inherits the watcher's. Without the user's block nothing safe can be started, and false is
        // what the caller already retries on (notified.txt stays untouched, so the next hourly run tries again).
        let mut env: *mut core::ffi::c_void = null_mut();
        if CreateEnvironmentBlock(&mut env, prim, 0) == 0 {
            CloseHandle(prim);
            return false;
        }
        // the version is argv-quoted: it normally holds only [A-Za-z0-9.-], but that invariant lives far away
        // (the manifest parser), and the command line here must not depend on it
        let mut cmd = wide(&format!("\"{}\" --notify {}", exe.display(), winrust_common::launch::quoted_arg(version)));
        let mut si: STARTUPINFOW = zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let desktop = wide(r"winsta0\default");
        si.lpDesktop = desktop.as_ptr() as *mut u16;
        let mut pi: PROCESS_INFORMATION = zeroed();
        let started = CreateProcessAsUserW(prim, null(), cmd.as_mut_ptr(), null(), null(), 0, CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT, env, null(), &si, &mut pi) != 0;
        DestroyEnvironmentBlock(env);
        CloseHandle(prim);
        if !started {
            return false;
        }
        let mut code = 0;
        WaitForSingleObject(pi.hProcess, 60_000); // the popup closes itself after 20 s
        GetExitCodeProcess(pi.hProcess, &mut code);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        code != NOTIFY_SUPPRESSED
    }
}
