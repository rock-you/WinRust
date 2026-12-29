//! Pure developer-channel logic with no `crate::` imports so it executes as its own `[[test]]` target.
#[cfg(test)]
use std::fs;
use std::path::Path;
use winrust_common::{
    dev_updates::{DevBuild, DevManifest},
    install::{
        DevBuildIdentity, DevUpdateDecision, PendingStable, UpdateChannel, clear_dev_build_in,
        compare_dev_build, expected_marker_for_home,
        installed_dev_build_in, is_up_to_date, parse_dev_build, plugins_refresh_pending_in,
        should_offer_stable_after_wait, write_dev_build_in,
    },
};

pub(crate) use winrust_common::install::{
    plugins_refresh_pending_in as pending_in, retry_installed_apply_in,
    run_stage2_with_dev_backup_in, write_plugin_markers_in,
};
#[cfg(test)]
use winrust_common::install::{
    dev_build_file_in, plugins_build_file_in,
    read_pending_stable_entry_in, read_pending_stable_in,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ManualPlacement {
    pub(crate) wrote_dev: bool,
    pub(crate) cleared_dev: bool,
    pub(crate) need_plugin_refresh: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DevProbeOutcome {
    UpToDate,
    RefreshPending(Option<DevBuildIdentity>),
    UpdateAvailable(DevBuild),
    SignedAvailable(DevManifest),
}

pub(crate) fn expected_plugin_marker(home_dir: &Path, own_ver: &str) -> String {
    expected_marker_for_home(home_dir, own_ver)
}

/// Parses compile-time embedded developer metadata (always `None` for Stable/PR/fork/local builds).
pub(crate) fn parse_embedded_dev_build(raw: Option<&str>) -> Option<DevBuildIdentity> {
    raw.and_then(parse_dev_build)
}

/// Persists or clears `dev-build.txt` only after a manual installer binary was placed at `WinRust.exe`.
/// Never touches `dev-build.txt` when installing in place (`same`) or when a newer binary is already installed.
pub(crate) fn record_manual_build_in(
    home_dir: &Path,
    same: bool,
    newer_installed: bool,
    own_ver: &str,
    embedded_dev: Option<&DevBuildIdentity>,
) -> std::io::Result<ManualPlacement> {
    if same || newer_installed {
        return Ok(ManualPlacement { wrote_dev: false, cleared_dev: false, need_plugin_refresh: false });
    }
    let had_dev = installed_dev_build_in(home_dir).is_some();
    let (wrote_dev, cleared_dev) = match embedded_dev {
        Some(id) => { write_dev_build_in(home_dir, id)?; (true, false) }
        None => { clear_dev_build_in(home_dir)?; (false, had_dev) }
    };
    let need_plugin_refresh = wrote_dev || cleared_dev || plugins_refresh_pending_in(home_dir, own_ver);
    Ok(ManualPlacement { wrote_dev, cleared_dev, need_plugin_refresh })
}

/// Compares an installed identity with a signed manifest using exact SHA equality and `(run_number, run_id)`.
pub(crate) fn compare_dev_manifest(installed: Option<&DevBuildIdentity>, m: &DevManifest) -> DevUpdateDecision {
    let Some(cur) = installed else { return DevUpdateDecision::UpdateAvailable };
    if cur.commit_sha.eq_ignore_ascii_case(&m.commit_sha) {
        return DevUpdateDecision::UpToDate;
    }
    match (m.run_number, m.run_id).cmp(&(cur.run_number, cur.run_id)) {
        std::cmp::Ordering::Greater => DevUpdateDecision::UpdateAvailable,
        std::cmp::Ordering::Equal => DevUpdateDecision::UpToDate,
        std::cmp::Ordering::Less => DevUpdateDecision::DowngradeRefused,
    }
}

/// Evaluates whether local plugin refresh retry is pending, a newer signed manifest is available, or up to date.
pub(crate) fn evaluate_signed_dev_probe(
    installed: Option<&DevBuildIdentity>,
    manifest: &DevManifest,
    plugins_pending: bool,
) -> DevProbeOutcome {
    if plugins_pending {
        return DevProbeOutcome::RefreshPending(installed.cloned());
    }
    match compare_dev_manifest(installed, manifest) {
        DevUpdateDecision::UpdateAvailable => DevProbeOutcome::SignedAvailable(manifest.clone()),
        DevUpdateDecision::UpToDate | DevUpdateDecision::DowngradeRefused => DevProbeOutcome::UpToDate,
    }
}

/// Evaluates whether local plugin refresh retry is pending, a newer build is available, or up to date.
/// Local plugin recovery always takes priority over `UpdateAvailable` and `UpToDate`.
pub(crate) fn evaluate_dev_probe(
    installed: Option<&DevBuildIdentity>,
    candidate: &DevBuild,
    plugins_pending: bool,
) -> DevProbeOutcome {
    if plugins_pending {
        return DevProbeOutcome::RefreshPending(installed.cloned());
    }
    match compare_dev_build(installed, candidate) {
        DevUpdateDecision::UpdateAvailable => DevProbeOutcome::UpdateAvailable(candidate.clone()),
        DevUpdateDecision::UpToDate | DevUpdateDecision::DowngradeRefused => DevProbeOutcome::UpToDate,
    }
}

/// Returns true only when a Stable apply actually installed a release strictly newer than `wait_baseline`.
/// No-op, up-to-date, waiting, unsupported-CPU, and failed runs always return `false`.
pub(crate) fn did_apply_newer_stable(
    channel: UpdateChannel,
    wait_baseline: Option<&str>,
    version_before: &str,
    version_after: &str,
    swapped_self: bool,
    stage1_msg: Option<&str>,
) -> bool {
    if channel != UpdateChannel::Stable {
        return false;
    }
    let Some(baseline) = wait_baseline else {
        return false;
    };
    let Some(msg) = stage1_msg.map(str::trim).filter(|m| !m.is_empty() && !is_up_to_date(m)) else {
        return false;
    };
    let _ = msg;
    let advanced = swapped_self || version_after.trim() != version_before.trim();
    advanced && should_offer_stable_after_wait(baseline, version_after)
}

/// Runs Stage 2 for an explicit Stable restore whether or not `WinRust.exe` was replaced.
/// Passes `use_child = true` whenever `swapped_self` is true or the caller is not the installed launcher
/// (e.g. standalone Updater), so `from_self()`'s `current_exe` guard can never skip plugin refresh.
/// Writes `pending-stable.txt` and hides `dev-build.txt` before Stage 2, and verifies markers plus
/// registry persistence before removing recovery metadata.
pub(crate) fn run_restore_stage2_in(
    home_dir: &Path,
    approved_ver: &str,
    swapped_self: bool,
    is_installed_launcher: bool,
    run_stage2: impl FnOnce(bool) -> Result<String, String>,
    persist_stable_reg: impl FnMut() -> Result<(), String>,
    clear_wait_reg: impl FnMut() -> Result<(), String>,
) -> Result<String, String> {
    let pending = PendingStable::restore(approved_ver.trim());
    let use_child = swapped_self || !is_installed_launcher;
    run_stage2_with_dev_backup_in(
        home_dir,
        Some(&pending),
        move || run_stage2(use_child),
        persist_stable_reg,
        clear_wait_reg,
    )
}

#[cfg(test)]
#[path = "channel_logic_tests.rs"]
mod tests;
