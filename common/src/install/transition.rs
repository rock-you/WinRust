//! Durable marker and recovery helpers for Developer -> Stable Stage 2 plugin refreshes.
//! Written only after a verified Stable launcher is installed, and cleared only after
//! Stage 2 writes `plugins.txt` + `plugins-build.txt` (`stable:<ver>`) and persists channel state.
use super::{
    ARP_KEY, DEV_WAIT_BASELINE_VALUE, UPDATE_CHANNEL_VALUE, clear_dev_build_in,
    dev_build_file_in, installed_dev_build_in, parse_ver, plugin_build_marker,
    plugins_build_file_in, plugins_refresh_pending_for_home,
};
use std::{fs, path::{Path, PathBuf}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingStableKind {
    /// Automatic wait-for-next-Stable transition (channel is already Stable with a wait baseline).
    Wait,
    /// Explicitly requested "Install latest Stable release now" (must persist `UpdateChannel = Stable`).
    Restore,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingStable {
    pub version: String,
    pub kind: PendingStableKind,
}

impl PendingStable {
    pub fn wait(version: &str) -> Self { Self { version: version.trim().to_string(), kind: PendingStableKind::Wait } }
    pub fn restore(version: &str) -> Self { Self { version: version.trim().to_string(), kind: PendingStableKind::Restore } }
    pub fn encode(&self) -> String {
        match self.kind {
            PendingStableKind::Wait => self.version.trim().to_string(),
            PendingStableKind::Restore => format!("restore:{}", self.version.trim()),
        }
    }
}

pub fn parse_pending_stable(raw: &str) -> Option<PendingStable> {
    let s = raw.trim();
    let (kind, ver) = match s.strip_prefix("restore:") {
        Some(v) => (PendingStableKind::Restore, v.trim()),
        None => (PendingStableKind::Wait, s),
    };
    parse_ver(ver).map(|_| PendingStable { version: ver.to_string(), kind })
}

pub fn pending_stable_file_in(home_dir: &Path) -> PathBuf { home_dir.join("pending-stable.txt") }

pub fn read_pending_stable_entry_in(home_dir: &Path) -> Option<PendingStable> {
    fs::read_to_string(pending_stable_file_in(home_dir)).ok().and_then(|s| parse_pending_stable(&s))
}

pub fn read_pending_stable_in(home_dir: &Path) -> Option<String> {
    read_pending_stable_entry_in(home_dir).map(|p| p.version)
}

static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Writes `body` to a unique sibling temp file, flushes with `sync_all()`, and atomically replaces `path`.
/// On any failure before rename succeeds, removes the temp file and leaves `path` untouched.
pub fn write_atomic(path: &Path, body: &str) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("state");
    let tmp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    if let Err(e) = f.write_all(body.as_bytes()).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    drop(f);
    fs::rename(&tmp, path).inspect_err(|_| { let _ = fs::remove_file(&tmp); })
}

pub fn write_pending_stable_entry_in(home_dir: &Path, entry: &PendingStable) -> Result<(), String> {
    let v = entry.version.trim();
    if parse_ver(v).is_none() { return Err(format!("invalid pending stable version: {v}")); }
    write_atomic(&pending_stable_file_in(home_dir), &entry.encode()).map_err(|e| format!("pending-stable.txt: {e}"))
}

pub fn write_pending_stable_in(home_dir: &Path, stable_ver: &str) -> Result<(), String> {
    write_pending_stable_entry_in(home_dir, &PendingStable::wait(stable_ver))
}

pub fn clear_pending_stable_in(home_dir: &Path) -> Result<(), String> {
    match fs::remove_file(pending_stable_file_in(home_dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("pending-stable.txt: {e}")),
    }
}

/// Maps `delete_existing_value` results: deleted (`Ok(true)`) and already absent (`Ok(false)`) succeed;
/// genuine Win32 errors propagate.
pub fn map_wait_baseline_delete(res: Result<bool, u32>) -> Result<(), String> {
    res.map(|_| ()).map_err(|rc| format!("delete {DEV_WAIT_BASELINE_VALUE}: win32 {rc}"))
}

pub fn clear_wait_baseline_reg() -> Result<(), String> {
    map_wait_baseline_delete(crate::reg::delete_existing_value(ARP_KEY, DEV_WAIT_BASELINE_VALUE))
}

/// Persists `UpdateChannel = Stable` and deletes `DevWaitBaseline`, propagating any genuine registry error.
pub fn persist_stable_channel_reg() -> Result<(), String> {
    crate::reg::set_dword_err(ARP_KEY, UPDATE_CHANNEL_VALUE, 0)
        .map_err(|rc| format!("set {UPDATE_CHANNEL_VALUE}: win32 {rc}"))?;
    clear_wait_baseline_reg()
}

/// Computes the target plugin marker, honoring any durable `pending-stable.txt` transition first.
pub fn expected_marker_for_home(home_dir: &Path, own_ver: &str) -> String {
    match read_pending_stable_in(home_dir) {
        Some(ver) => plugin_build_marker(None, &ver),
        None => plugin_build_marker(installed_dev_build_in(home_dir).as_ref(), own_ver),
    }
}

/// Writes `plugins.txt` and `plugins-build.txt` atomically, returning an error if either write fails.
pub fn write_plugin_markers_in(home_dir: &Path, own_ver: &str, marker: &str) -> Result<(), String> {
    fs::create_dir_all(home_dir).map_err(|e| format!("home: {e}"))?;
    let write_atomic = |tmp_name: &str, dest: PathBuf, label: &str, body: &str| -> Result<(), String> {
        let tmp = home_dir.join(tmp_name);
        fs::write(&tmp, body).map_err(|e| format!("{label}: {e}"))?;
        fs::rename(&tmp, dest).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("{label}: {e}")
        })
    };
    let pid = std::process::id();
    write_atomic(&format!(".plugins-{pid}.tmp"), home_dir.join("plugins.txt"), "plugins.txt", own_ver.trim())?;
    write_atomic(&format!(".plugins-build-{pid}.tmp"), plugins_build_file_in(home_dir), "plugins-build.txt", marker.trim())
}

#[derive(Debug, PartialEq, Eq)]
enum MarkerRead {
    Absent,
    Value(String),
}

fn read_marker(path: &Path) -> Result<MarkerRead, String> {
    match fs::read_to_string(path) {
        Ok(s) => {
            let t = s.trim();
            if t.is_empty() {
                Err(format!("{}: empty or whitespace-only marker", path.display()))
            } else {
                Ok(MarkerRead::Value(t.to_string()))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(MarkerRead::Absent),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn read_opt(path: PathBuf) -> Option<String> {
    match fs::read_to_string(path) {
        Ok(s) => Some(s.trim().to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        Err(_) => None,
    }
}

/// Runs Stage 2 for a Developer -> Stable transition using durable `pending-stable.txt` state.
/// Reads `pending-stable.txt` automatically on retries/restarts when `target_stable` is `None`.
/// Skips double-finalization when a new child process already completed and cleared the transition.
/// Persists `UpdateChannel = Stable` (for `Restore`) and deletes `DevWaitBaseline` (for both `Restore`
/// and `Wait`) before removing `.dev-build.restore-bak`, `dev-build.txt`, or `pending-stable.txt`.
pub fn run_stage2_with_dev_backup_in(
    home_dir: &Path,
    target_stable: Option<&PendingStable>,
    run_stage2: impl FnOnce() -> Result<String, String>,
    mut persist_stable_reg: impl FnMut() -> Result<(), String>,
    mut clear_wait_reg: impl FnMut() -> Result<(), String>,
) -> Result<String, String> {
    let Some(pending) = target_stable.cloned().or_else(|| read_pending_stable_entry_in(home_dir)) else {
        return run_stage2();
    };
    write_pending_stable_entry_in(home_dir, &pending)?;
    let dev_f = dev_build_file_in(home_dir);
    let bak_f = home_dir.join(".dev-build.restore-bak");
    let had_backup = if dev_f.is_file() {
        fs::rename(&dev_f, &bak_f).map_err(|e| format!("backup dev-build.txt: {e}"))?;
        true
    } else {
        bak_f.is_file()
    };
    let restore_if_needed = |err: String| -> String {
        if had_backup && bak_f.is_file() && !dev_f.is_file() {
            if let Err(re) = fs::rename(&bak_f, &dev_f) {
                return format!("{err}; restore dev-build.txt: {re}");
            }
        }
        err
    };
    let pending_ver = pending.version.trim();
    let dev_ver = if had_backup {
        fs::read_to_string(&bak_f).ok().and_then(|s| super::parse_dev_build(&s)).map(|d| d.version)
    } else {
        None
    };
    let same_semver_or_unknown_dev = had_backup && dev_ver.as_deref().is_none_or(|v| v == pending_ver);
    let plug_before = read_opt(home_dir.join("plugins.txt"));
    let out = match run_stage2() {
        Ok(m) => m,
        Err(e) => return Err(restore_if_needed(e)),
    };
    let want_marker = plugin_build_marker(None, pending_ver);
    let got_marker = match read_marker(&plugins_build_file_in(home_dir)) {
        Ok(m) => m,
        Err(e) => return Err(restore_if_needed(e)),
    };
    let read_trim = |p: PathBuf| fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default();
    let plug_txt = read_trim(home_dir.join("plugins.txt"));
    let marker_ok = matches!(&got_marker, MarkerRead::Value(m) if m == &want_marker);
    let child_finalized = !pending_stable_file_in(home_dir).exists()
        && !bak_f.is_file() && !dev_f.is_file()
        && marker_ok && plug_txt == pending_ver;
    if child_finalized {
        return Ok(out);
    }
    if !marker_ok {
        // Pre-change Stable launchers never write `plugins-build.txt`. Only accept a genuinely absent marker
        // (never read/UTF-8/empty-file errors) when no same-semver/unknown dev backup is unrefreshed, or accept
        // a `dev:*` marker only after `plugins.txt` actually changed to `pending_ver`.
        let ver_txt = read_trim(home_dir.join("version.txt"));
        let plug_changed = plug_before.as_deref().is_some_and(|b| b != pending_ver);
        let legacy_done = ver_txt == pending_ver && plug_txt == pending_ver && match &got_marker {
            MarkerRead::Absent => !same_semver_or_unknown_dev || plug_changed,
            MarkerRead::Value(m) if m.starts_with("dev:") => plug_changed,
            MarkerRead::Value(_) => false,
        };
        if legacy_done {
            if let Err(e) = write_plugin_markers_in(home_dir, pending_ver, &want_marker) {
                return Err(restore_if_needed(e));
            }
        } else {
            return Err(restore_if_needed(format!("plugins-build.txt did not reach {want_marker}")));
        }
    }
    let reg_res = match pending.kind {
        PendingStableKind::Restore => persist_stable_reg().map_err(|e| format!("persist stable channel: {e}")),
        PendingStableKind::Wait => clear_wait_reg().map_err(|e| format!("clear wait baseline: {e}")),
    };
    if let Err(e) = reg_res {
        return Err(restore_if_needed(e));
    }
    if bak_f.is_file() {
        fs::remove_file(&bak_f).map_err(|e| format!("remove dev backup: {e}"))?;
    }
    clear_dev_build_in(home_dir).map_err(|e| format!("dev-build.txt: {e}"))?;
    clear_pending_stable_in(home_dir)?;
    Ok(out)
}

/// Strictly retries `autoupdate apply` on `installed_exe` without ever downloading or falling back to `autoupdate`.
pub fn retry_installed_apply_in(
    current_exe: &Path,
    installed_exe: &Path,
    home_dir: &Path,
    mut run_apply: impl FnMut(&Path, &[&str]) -> Result<String, String>,
    persist_stable_reg: impl FnMut() -> Result<(), String>,
    clear_wait_reg: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let same = current_exe.canonicalize().ok().zip(installed_exe.canonicalize().ok()).is_some_and(|(a, b)| a == b);
    let target = if same { current_exe } else { installed_exe };
    if !target.is_file() {
        return Err("WinRust.exe not found".into());
    }
    if same {
        run_apply(target, &["autoupdate", "apply"])?;
    } else {
        let pending = read_pending_stable_entry_in(home_dir);
        run_stage2_with_dev_backup_in(
            home_dir, pending.as_ref(), || run_apply(target, &["autoupdate", "apply"]),
            persist_stable_reg, clear_wait_reg,
        )?;
    }
    if plugins_refresh_pending_for_home(home_dir) {
        return Err("plugin refresh markers are still pending".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "transition_tests.rs"]
mod tests;
