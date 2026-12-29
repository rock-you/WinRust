//! Pure Developer Channel install verification, consent gating, and Stage 1/2 recovery logic (`[[test]]` target).
use std::{fs, path::Path};
use winrust_common::{
    dev_updates::Arch,
    install::{
        DevBuildIdentity, clear_dev_build_in, dev_build_file_in,
        installed_dev_build_in, plugins_build_file_in,
        plugins_refresh_pending_in, read_pending_stable_in, write_atomic, write_dev_build_in,
    },
};

pub(crate) const IDENTITY_MISMATCH_ERR: &str = "swapped developer build identity mismatch";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DevRecoveryOutcome {
    AbortedBeforeSwap(String),
    Installed(String),
    RolledBackCleanly { reason: String },
    PendingPluginRefresh { reason: String },
    RollbackIncomplete { reason: String },
    ConcurrentUpdateActive { reason: String },
    SupersededByConcurrentInstall { reason: String },
}

#[path = "dev_progress.rs"]
mod progress;
pub(crate) use progress::DevProgressGuard;

/// Finalizes progress and update-state files while keeping `_post_lock` held across writes.
/// On concurrent/superseded outcomes, disowns `prog` and writes neither progress nor state.
pub(crate) fn finalize_dev_outcome<L>(
    outcome: DevRecoveryOutcome,
    _post_lock: Option<L>,
    expected: &DevBuildIdentity,
    signed: bool,
    prog: &mut DevProgressGuard,
    write_state: impl FnOnce(bool, &str),
) -> Result<String, String> {
    match outcome {
        DevRecoveryOutcome::Installed(msg) => {
            prog.finish_ok("Complete");
            write_state(signed, &format!("Installed Commit {}", expected.short_sha()));
            Ok(if msg.is_empty() { format!("Installed Commit {}", expected.short_sha()) } else { msg })
        }
        DevRecoveryOutcome::AbortedBeforeSwap(e) => {
            prog.finish_err("Canceled", &e);
            Err(e)
        }
        DevRecoveryOutcome::RolledBackCleanly { reason } => {
            prog.finish_err("Rolled back cleanly", &reason);
            Err(format!("{reason} (rolled back cleanly)"))
        }
        DevRecoveryOutcome::PendingPluginRefresh { reason } => {
            write_state(false, &format!("Plugin refresh pending for Commit {}", expected.short_sha()));
            prog.finish_err("Plugin refresh pending — retry required", &reason);
            Err(format!("WinRust.exe updated to Commit {}, but plugin refresh is incomplete (retry plugin refresh): {reason}", expected.short_sha()))
        }
        DevRecoveryOutcome::RollbackIncomplete { reason } => {
            write_state(false, "Plugin refresh pending — incomplete rollback");
            prog.finish_err("Rollback incomplete — retry plugin refresh", &reason);
            Err(reason)
        }
        DevRecoveryOutcome::ConcurrentUpdateActive { reason }
        | DevRecoveryOutcome::SupersededByConcurrentInstall { reason } => {
            prog.disown();
            Err(reason)
        }
    }
}

/// Enforces explicit interactive per-build user consent for unsigned developer artifacts across every entry point.
pub(crate) fn verify_unsigned_consent(
    interactive_session: bool,
    is_system: bool,
    confirmed_for_build: bool,
) -> Result<(), String> {
    if is_system {
        return Err("unsigned developer builds cannot be installed as SYSTEM".into());
    }
    if !interactive_session {
        return Err("unsigned developer builds require an interactive desktop session".into());
    }
    if !confirmed_for_build {
        return Err("unsigned developer installation canceled (explicit per-build confirmation required)".into());
    }
    Ok(())
}

/// Validates embedded developer build metadata extracted from the staged binary BEFORE touching Program Files.
pub(crate) fn verify_staged_dev_identity(
    found: Option<DevBuildIdentity>,
    expected_sha: &str,
    expected_run_id: u64,
    expected_run_number: u64,
    expected_arch: Arch,
    expected_version: Option<&str>,
) -> Result<DevBuildIdentity, String> {
    let id = found.ok_or_else(|| "staged binary is missing matching embedded developer build identity".to_string())?;
    if !id.commit_sha.eq_ignore_ascii_case(expected_sha)
        || id.run_id != expected_run_id
        || id.run_number != expected_run_number
        || id.arch != expected_arch
    {
        return Err("staged binary embedded developer identity does not match expected build".into());
    }
    if let Some(want_v) = expected_version && id.version.trim() != want_v.trim() {
        return Err(format!("staged binary version {} does not match manifest version {}", id.version, want_v));
    }
    Ok(id)
}

/// Verifies Stage 2 genuinely refreshed plugins and advanced markers for `expected` (never trusts empty `Ok`).
pub(crate) fn verify_stage2_markers_in(home_dir: &Path, expected: &DevBuildIdentity) -> Result<(), String> {
    let got_dev = installed_dev_build_in(home_dir);
    if got_dev.as_ref() != Some(expected) {
        return Err("dev-build.txt does not match expected developer build".into());
    }
    let read = |p| fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default();
    let ver = read(home_dir.join("version.txt"));
    let plug = read(home_dir.join("plugins.txt"));
    let pb = read(plugins_build_file_in(home_dir));
    if ver != expected.version || plug != expected.version || pb != expected.plugin_marker() {
        return Err(format!("plugin refresh markers incomplete (got plugins={plug:?}, build={pb:?})"));
    }
    if plugins_refresh_pending_in(home_dir, &expected.version) {
        return Err("plugin refresh markers are still pending".into());
    }
    Ok(())
}

/// Rollback deletes markers recorded as absent. A failed read must not authorize that deletion.
fn snapshot_markers(home: &Path) -> Result<[Option<String>; 3], String> {
    let read = |path: &Path| match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    };
    Ok([
        read(&dev_build_file_in(home))?,
        read(&home.join("version.txt"))?,
        read(&plugins_build_file_in(home))?,
    ])
}

/// Restores launcher and every saved marker, verifying every step succeeds before reporting clean rollback.
/// If rollback is partial or fails, removes `plugins-build.txt` so offline recovery stays retryable.
pub(crate) fn rollback_launcher_and_markers_in(
    home_dir: &Path,
    target_exe: &Path,
    prev_dev: Option<&str>,
    prev_ver: Option<&str>,
    prev_pb: Option<&str>,
    restore_exe: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let mut errs = Vec::new();
    if let Err(e) = restore_exe(target_exe) {
        errs.push(format!("restore launcher: {e}"));
    } else if !target_exe.is_file() {
        errs.push("restore launcher: target exe missing after recovery".into());
    }
    if errs.is_empty() {
        let dev_res = match prev_dev {
            Some(t) => write_atomic(&dev_build_file_in(home_dir), t).map_err(|e| e.to_string()),
            None => clear_dev_build_in(home_dir).map_err(|e| e.to_string()),
        };
        if let Err(e) = dev_res { errs.push(format!("restore dev-build.txt: {e}")); }
        let ver_res = match prev_ver {
            Some(t) => write_atomic(&home_dir.join("version.txt"), t).map_err(|e| e.to_string()),
            None => remove_if_exists(&home_dir.join("version.txt")),
        };
        if let Err(e) = ver_res { errs.push(format!("restore version.txt: {e}")); }
        let pb_res = match prev_pb {
            Some(t) => write_atomic(&plugins_build_file_in(home_dir), t).map_err(|e| e.to_string()),
            None => remove_if_exists(&plugins_build_file_in(home_dir)),
        };
        if let Err(e) = pb_res { errs.push(format!("restore plugins-build.txt: {e}")); }
    }
    if !errs.is_empty() {
        // Keep plugin refresh explicitly pending whenever rollback could not be verified end-to-end.
        let _ = remove_if_exists(&plugins_build_file_in(home_dir));
        return Err(errs.join("; "));
    }
    Ok(())
}

fn remove_if_exists(p: &Path) -> Result<(), String> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Executes the swap + Stage 2 transition while preserving strict consistency between launcher, plugins, and markers.
/// - Revalidates preferences immediately before swapping (prevents mid-download revocation races).
/// - Pre-Stage-2 failures attempt verified full rollback; failed rollback keeps retryable pending state.
/// - After releasing the lock for Stage 2, reacquires synchronization via `reacquire_lock` and verifies
///   `expected` is still the current on-disk installation (no newer dev build or Stable restore took over)
///   BEFORE touching any file or marker during recovery, returning the held post-lock alongside the outcome
///   so callers can finalize progress and state files while still synchronized.
pub(crate) fn execute_dev_swap_in<L, B>(
    home_dir: &Path,
    target_exe: &Path,
    expected: &DevBuildIdentity,
    revalidate_prefs: impl FnOnce() -> Result<(), String>,
    swap_exe: impl FnOnce() -> Result<B, String>,
    restore_backup: impl FnOnce(&Path, B) -> Result<(), String>,
    run_stage2: impl FnOnce() -> Result<String, String>,
    reacquire_lock: impl FnOnce() -> Result<L, String>,
) -> (DevRecoveryOutcome, Option<L>) {
    if let Err(e) = revalidate_prefs() {
        return (DevRecoveryOutcome::AbortedBeforeSwap(e), None);
    }
    let [prev_dev, prev_ver, prev_pb] = match snapshot_markers(home_dir) {
        Ok(markers) => markers,
        Err(e) => return (DevRecoveryOutcome::AbortedBeforeSwap(e), None),
    };
    let backup = match swap_exe() {
        Ok(backup) => backup,
        Err(e) => return (DevRecoveryOutcome::AbortedBeforeSwap(e), None),
    };
    let restore_exe = |target: &Path| restore_backup(target, backup);
    let write_res = write_dev_build_in(home_dir, expected)
        .and_then(|()| write_atomic(&home_dir.join("version.txt"), &expected.version));
    if let Err(e) = write_res {
        let err_s = e.to_string();
        let out = match rollback_launcher_and_markers_in(home_dir, target_exe, prev_dev.as_deref(), prev_ver.as_deref(), prev_pb.as_deref(), restore_exe) {
            Ok(()) => DevRecoveryOutcome::RolledBackCleanly { reason: err_s },
            Err(re) => DevRecoveryOutcome::RollbackIncomplete { reason: format!("{err_s}; rollback failed: {re}") },
        };
        return (out, None);
    }
    let stage2_res = run_stage2();
    let post_lock = match reacquire_lock() {
        Ok(l) => l,
        Err(le) => {
            let detail = match stage2_res {
                Ok(_) => format!("could not reacquire update lock after Stage 2: {le}"),
                Err(se) => format!("{se} (could not reacquire update lock for recovery: {le})"),
            };
            return (DevRecoveryOutcome::ConcurrentUpdateActive { reason: detail }, None);
        }
    };
    let still_current = read_pending_stable_in(home_dir).is_none()
        && installed_dev_build_in(home_dir).as_ref() == Some(expected);
    if !still_current {
        let detail = match stage2_res {
            Ok(_) => "another installation superseded this build during Stage 2".into(),
            Err(se) => format!("{se} (recovery skipped: superseded by a newer concurrent installation)"),
        };
        return (DevRecoveryOutcome::SupersededByConcurrentInstall { reason: detail }, Some(post_lock));
    }
    let out = match stage2_res {
        Ok(msg) => match verify_stage2_markers_in(home_dir, expected) {
            Ok(()) => DevRecoveryOutcome::Installed(msg),
            Err(e) => DevRecoveryOutcome::PendingPluginRefresh { reason: e },
        },
        Err(e) if e.contains(IDENTITY_MISMATCH_ERR) => {
            // Identity check runs in `from_self()` before touching any plugin, so full rollback is safe under `post_lock`.
            match rollback_launcher_and_markers_in(home_dir, target_exe, prev_dev.as_deref(), prev_ver.as_deref(), prev_pb.as_deref(), restore_exe) {
                Ok(()) => DevRecoveryOutcome::RolledBackCleanly { reason: e },
                Err(re) => DevRecoveryOutcome::RollbackIncomplete { reason: format!("{e}; rollback failed: {re}") },
            }
        }
        Err(e) => {
            // Stage 2 may have updated some plugins or hit UpdateLock contention: keep new launcher + markers
            // consistent and ensure `plugins-build.txt` stays pending for offline retry.
            let pb = fs::read_to_string(plugins_build_file_in(home_dir)).ok();
            if pb.as_deref().is_some_and(|s| s.trim() == expected.plugin_marker()) {
                let _ = remove_if_exists(&plugins_build_file_in(home_dir));
            }
            DevRecoveryOutcome::PendingPluginRefresh { reason: e }
        }
    };
    (out, Some(post_lock))
}

#[cfg(test)]
#[path = "dev_install_logic_tests.rs"]
mod tests;
