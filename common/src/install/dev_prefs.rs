//! Separate Developer Channel auto-update preferences, watch/consent policy, embedded exe identity, and progress helpers.
use super::{
    ARP_KEY, DevBuildIdentity, UpdateChannel, home, parse_dev_build, transition::write_atomic,
};
use crate::dev_updates::Arch;
use std::{fs, io::Read, path::{Path, PathBuf}};

pub const DEV_AUTO_UPDATE_VALUE: &str = "DevAutoUpdate";
pub const DEV_NOTIFY_ONLY_VALUE: &str = "DevAutoUpdateNotifyOnly";
pub const DEV_PROGRESS_STALE_SECS: u64 = 600;

/// Defaults to OFF (`false`) — Developer automatic updates require explicit opt-in.
pub const fn dev_autoupdate_enabled_for(reg_value: Option<u32>) -> bool {
    matches!(reg_value, Some(1))
}

/// Defaults to ON (`true`) — ask before installing unless the user explicitly enables silent signed installs.
pub const fn dev_notify_only_enabled_for(reg_value: Option<u32>) -> bool {
    !matches!(reg_value, Some(0))
}

pub fn dev_autoupdate_enabled() -> bool {
    dev_autoupdate_enabled_for(crate::reg::get_dword(ARP_KEY, DEV_AUTO_UPDATE_VALUE))
}

pub fn dev_notify_only_enabled() -> bool {
    dev_notify_only_enabled_for(crate::reg::get_dword(ARP_KEY, DEV_NOTIFY_ONLY_VALUE))
}

/// Determines whether the hourly `WinRust-update` scheduled task should be active for the selected channel.
pub const fn task_enabled_for_channel(ch: UpdateChannel, stable_auto: bool, dev_auto: bool) -> bool {
    match ch {
        UpdateChannel::Stable => stable_auto,
        UpdateChannel::Developer => dev_auto,
    }
}

/// True ONLY when every unattended signed-install prerequisite holds simultaneously.
pub const fn unattended_signed_allowed(ch: UpdateChannel, dev_auto: bool, dev_notify: bool, key_ready: bool) -> bool {
    matches!(ch, UpdateChannel::Developer) && dev_auto && !dev_notify && key_ready
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevWatchAction {
    Skip,
    Notify,
    InstallSigned,
}

/// Pure policy matrix for hourly Developer checks. Unsigned builds NEVER trigger unattended installation.
pub const fn dev_watch_action(auto_on: bool, notify_on: bool, signed: bool, update_available: bool) -> DevWatchAction {
    if !auto_on || !update_available {
        return DevWatchAction::Skip;
    }
    if !signed || notify_on {
        return DevWatchAction::Notify;
    }
    DevWatchAction::InstallSigned
}

/// `%ProgramFiles%\WinRust\winrust-dev-dl.exe`: dedicated `asInvoker` helper for unelevated GCM downloads.
pub fn dev_dl_exe() -> PathBuf {
    home().join("winrust-dev-dl.exe")
}

/// Desktop user's `%LOCALAPPDATA%\WinRust\dev-downloads`, even when queried from an elevated Updater process.
pub fn desktop_dev_downloads_dir() -> PathBuf {
    crate::launch::user_profile()
        .map(|p| p.join("AppData").join("Local").join("WinRust").join("dev-downloads"))
        .unwrap_or_else(super::dev_downloads_dir)
}

pub fn dev_progress_file() -> PathBuf {
    PathBuf::from(crate::launch::program_data_dir())
        .join("WinRust")
        .join("dev-install-progress.txt")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevProgress {
    pub active: bool,
    pub interrupted: bool,
    pub pct: u8,
    pub pid: u32,
    pub updated_at: u64,
    pub op_id: String,
    pub stage: String,
    pub error: Option<String>,
}

static OP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Generates a process-and-time-unique operation ID to prevent concurrent installers from clobbering progress.
pub fn new_dev_progress_op_id() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let seq = OP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{nanos}-{seq}", std::process::id())
}

/// Atomically writes `dev-install-progress.txt` at `path`.
/// When `require_owner` is true, refuses to overwrite if a different `op_id` currently owns `path`, returning `Ok(false)`.
pub fn write_dev_progress_in(
    path: &Path,
    op_id: &str,
    require_owner: bool,
    active: bool,
    pct: u8,
    stage: &str,
    error: Option<&str>,
) -> std::io::Result<bool> {
    if require_owner && let Ok(raw) = fs::read_to_string(path) {
        let cur = parse_dev_progress(&raw);
        if !cur.op_id.is_empty() && cur.op_id != op_id {
            return Ok(false);
        }
    }
    let clean_op = op_id.replace(['\r', '\n'], "");
    let clean_stage = stage.replace(['\r', '\n'], " ");
    let clean_err = error.unwrap_or("").replace(['\r', '\n'], " ");
    let pid = if active { std::process::id() } else { 0 };
    let body = format!(
        "active={}\npct={}\npid={pid}\nupdated_at={}\nop_id={clean_op}\nstage={clean_stage}\nerror={clean_err}\n",
        u8::from(active), pct.min(100), unix_now()
    );
    write_atomic(path, &body)?;
    Ok(true)
}

pub fn write_dev_progress_owned(
    op_id: &str,
    require_owner: bool,
    active: bool,
    pct: u8,
    stage: &str,
    error: Option<&str>,
) -> std::io::Result<bool> {
    write_dev_progress_in(&dev_progress_file(), op_id, require_owner, active, pct, stage, error)
}

pub fn write_dev_progress(active: bool, pct: u8, stage: &str, error: Option<&str>) -> std::io::Result<()> {
    let _ = write_dev_progress_owned("", false, active, pct, stage, error)?;
    Ok(())
}

pub fn parse_dev_progress(text: &str) -> DevProgress {
    let mut p = DevProgress::default();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("active=") {
            p.active = v.trim() == "1";
        } else if let Some(v) = line.strip_prefix("pct=") {
            p.pct = v.trim().parse::<u8>().unwrap_or(0).min(100);
        } else if let Some(v) = line.strip_prefix("pid=") {
            p.pid = v.trim().parse::<u32>().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("updated_at=") {
            p.updated_at = v.trim().parse::<u64>().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("op_id=") {
            p.op_id = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("stage=") {
            p.stage = v.to_string();
        } else if let Some(v) = line.strip_prefix("error=") {
            let e = v.trim();
            if !e.is_empty() { p.error = Some(e.to_string()); }
        }
    }
    p
}

/// Clears stale `active=1` progress left behind by a crash or reboot.
pub fn evaluate_progress_staleness(mut p: DevProgress, now_secs: u64, pid_alive: impl FnOnce(u32) -> bool) -> DevProgress {
    if !p.active {
        return p;
    }
    let expired = p.updated_at == 0
        || now_secs.saturating_sub(p.updated_at) > DEV_PROGRESS_STALE_SECS
        || p.updated_at > now_secs.saturating_add(60);
    if p.pid == 0 || expired || !pid_alive(p.pid) {
        p.active = false;
        p.interrupted = true;
        if p.error.is_none() {
            p.error = Some("Previous developer installation was interrupted".into());
        }
    }
    p
}

fn pid_is_alive(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, STILL_ACTIVE},
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    if pid == 0 { return false; }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return false; }
        let mut code = 0u32;
        let alive = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(h);
        alive
    }
}

pub fn read_dev_progress() -> DevProgress {
    let Ok(text) = fs::read_to_string(dev_progress_file()) else {
        return DevProgress::default();
    };
    evaluate_progress_staleness(parse_dev_progress(&text), unix_now(), pid_is_alive)
}

/// Scans `bytes` for the exact compile-time `build.rs` developer metadata block matching the expected
/// commit/run/arch and extracts its actual embedded semver (`version=vX.Y.Z`). Rejects conflicting matches.
pub fn extract_embedded_dev_identity_from_bytes(
    bytes: &[u8],
    expected_sha: &str,
    expected_run_id: u64,
    expected_run_number: u64,
    expected_arch: Arch,
) -> Option<DevBuildIdentity> {
    let prefix = format!(
        "commit={}\nrun_id={expected_run_id}\nrun_number={expected_run_number}\narch={}\nversion=",
        expected_sha.to_ascii_lowercase(),
        expected_arch.label()
    );
    let needle = prefix.as_bytes();
    let mut found: Option<DevBuildIdentity> = None;
    let mut pos = 0usize;
    while pos + needle.len() < bytes.len() {
        let Some(rel) = bytes[pos..].windows(needle.len()).position(|w| w == needle) else { break };
        let start = pos + rel;
        let ver_start = start + needle.len();
        let tail = &bytes[ver_start..bytes.len().min(ver_start + 32)];
        if let Some(nl) = tail.iter().position(|&b| b == b'\n') {
            if let Ok(block) = std::str::from_utf8(&bytes[start..ver_start + nl + 1]) {
                if let Some(id) = parse_dev_build(block) {
                    if let Some(prev) = &found && prev != &id {
                        return None; // ambiguous embedded identity
                    }
                    found = Some(id);
                }
            }
        }
        pos = start + 1;
    }
    found
}

/// Streams a staged installer executable in chunks (with overlap) to extract its embedded `DevBuildIdentity`
/// without executing the binary or loading the whole file into memory.
pub fn extract_embedded_dev_identity_from_exe(
    path: &Path,
    expected_sha: &str,
    expected_run_id: u64,
    expected_run_number: u64,
    expected_arch: Arch,
) -> std::io::Result<Option<DevBuildIdentity>> {
    let mut f = fs::File::open(path)?;
    const OVERLAP: usize = 256;
    const CHUNK: usize = 256 * 1024;
    let mut buf = vec![0u8; OVERLAP + CHUNK];
    let mut carry = 0usize;
    let mut found: Option<DevBuildIdentity> = None;
    loop {
        let n = f.read(&mut buf[carry..])?;
        if n == 0 { break; }
        let slice = &buf[..carry + n];
        if let Some(id) = extract_embedded_dev_identity_from_bytes(slice, expected_sha, expected_run_id, expected_run_number, expected_arch) {
            if let Some(prev) = &found && prev != &id {
                return Ok(None);
            }
            found = Some(id);
        }
        if carry + n > OVERLAP {
            let keep = carry + n - OVERLAP;
            buf.copy_within(keep..carry + n, 0);
            carry = OVERLAP;
        } else {
            carry += n;
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_channel_task_isolation() {
        assert!(!dev_autoupdate_enabled_for(None));
        assert!(!dev_autoupdate_enabled_for(Some(0)));
        assert!(dev_autoupdate_enabled_for(Some(1)));
        assert!(dev_notify_only_enabled_for(None));
        assert!(dev_notify_only_enabled_for(Some(1)));
        assert!(!dev_notify_only_enabled_for(Some(0)));
        for sa in [false, true] {
            for da in [false, true] {
                assert_eq!(task_enabled_for_channel(UpdateChannel::Stable, sa, da), sa);
                assert_eq!(task_enabled_for_channel(UpdateChannel::Developer, sa, da), da);
            }
        }
    }

    #[test]
    fn unattended_signed_matrix_enforces_every_prerequisite() {
        for ch in [UpdateChannel::Stable, UpdateChannel::Developer] {
            for auto in [false, true] {
                for notify in [false, true] {
                    for key in [false, true] {
                        let expected = ch == UpdateChannel::Developer && auto && !notify && key;
                        assert_eq!(unattended_signed_allowed(ch, auto, notify, key), expected, "{ch:?}/{auto}/{notify}/{key}");
                    }
                }
            }
        }
    }

    #[test]
    fn watch_matrix_blocks_unsigned_unattended_installs() {
        assert_eq!(dev_watch_action(false, false, true, true), DevWatchAction::Skip);
        assert_eq!(dev_watch_action(true, false, true, false), DevWatchAction::Skip);
        assert_eq!(dev_watch_action(true, true, true, true), DevWatchAction::Notify);
        assert_eq!(dev_watch_action(true, false, false, true), DevWatchAction::Notify);
        assert_eq!(dev_watch_action(true, true, false, true), DevWatchAction::Notify);
        assert_eq!(dev_watch_action(true, false, true, true), DevWatchAction::InstallSigned);
    }

    #[test]
    fn progress_staleness_clears_crashed_and_post_reboot_state() {
        let alive = parse_dev_progress("active=1\npct=40\npid=1234\nupdated_at=1000\nstage=Working\nerror=\n");
        let kept = evaluate_progress_staleness(alive.clone(), 1020, |_| true);
        assert!(kept.active && !kept.interrupted && kept.pct == 40);

        let dead = evaluate_progress_staleness(alive.clone(), 1020, |_| false);
        assert!(!dead.active && dead.interrupted && dead.error.is_some());

        let old = evaluate_progress_staleness(alive.clone(), 2000, |_| true);
        assert!(!old.active && old.interrupted);

        let future = evaluate_progress_staleness(alive, 500, |_| true);
        assert!(!future.active && future.interrupted);

        let done = parse_dev_progress("active=0\npct=100\npid=0\nupdated_at=1000\nstage=Complete\nerror=\n");
        let unchanged = evaluate_progress_staleness(done, 99999, |_| false);
        assert!(!unchanged.active && !unchanged.interrupted && unchanged.error.is_none());
    }

    #[test]
    fn progress_ownership_blocks_stale_operation_from_overwriting_newer_operation() {
        let dir = std::env::temp_dir().join(format!("winrust-prog-own-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("dev-install-progress.txt");

        assert!(write_dev_progress_in(&file, "op-old", false, true, 15, "Old install", None).unwrap());
        assert!(write_dev_progress_in(&file, "op-old", true, true, 65, "Old swapping", None).unwrap());
        // Newer concurrent installer claims ownership (under UpdateLock).
        assert!(write_dev_progress_in(&file, "op-new", false, true, 30, "Newer install", None).unwrap());
        // Older installer's delayed step / finish_err / Drop MUST NOT overwrite op-new's progress.
        assert!(!write_dev_progress_in(&file, "op-old", true, false, 0, "Failed", Some("old err")).unwrap());
        let cur = parse_dev_progress(&fs::read_to_string(&file).unwrap());
        assert_eq!((cur.active, cur.pct, cur.op_id.as_str(), cur.stage.as_str(), cur.error.as_deref()), (true, 30, "op-new", "Newer install", None));
        // Newer owner can finalize cleanly.
        assert!(write_dev_progress_in(&file, "op-new", true, false, 100, "Complete", None).unwrap());
        let done = parse_dev_progress(&fs::read_to_string(&file).unwrap());
        assert_eq!((done.active, done.pct, done.op_id.as_str()), (false, 100, "op-new"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn embedded_identity_extraction_handles_cross_version_chunk_boundary_and_rejects_mismatch() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let block = format!("commit={sha}\nrun_id=777\nrun_number=321\narch=x64\nversion=v0.10.2\n");
        let mut img = vec![0x90u8; 256 * 1024 - 20]; // straddles the 256 KiB chunk boundary!
        img.extend_from_slice(block.as_bytes());
        img.extend_from_slice(&[0u8; 64]);
        let path = std::env::temp_dir().join(format!("winrust-emb-test-{}.bin", std::process::id()));
        fs::write(&path, &img).unwrap();
        let got = extract_embedded_dev_identity_from_exe(&path, sha, 777, 321, Arch::X64).unwrap().unwrap();
        assert_eq!(got.version, "v0.10.2");
        assert_eq!(extract_embedded_dev_identity_from_exe(&path, sha, 778, 321, Arch::X64).unwrap(), None);
        assert_eq!(extract_embedded_dev_identity_from_exe(&path, sha, 777, 321, Arch::Arm64).unwrap(), None);
        let _ = fs::remove_file(&path);
    }
}
