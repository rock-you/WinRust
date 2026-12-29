//! Update channel preference, installed developer build identity, and wait-for-next-stable baseline.
use super::{ARP_KEY, home, parse_ver};
use crate::dev_updates::{Arch, DevBuild, OFFICIAL_REPO, is_valid_commit_sha};
use std::{fs, path::{Path, PathBuf}};

pub const UPDATE_CHANNEL_VALUE: &str = "UpdateChannel";
pub const DEV_WAIT_BASELINE_VALUE: &str = "DevWaitBaseline";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateChannel { Stable, Developer }

impl UpdateChannel {
    pub fn from_dword(v: Option<u32>) -> Self {
        if v == Some(1) { Self::Developer } else { Self::Stable }
    }
    pub const fn to_dword(self) -> u32 {
        match self { Self::Stable => 0, Self::Developer => 1 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevBuildIdentity {
    pub commit_sha: String,
    pub run_id: u64,
    pub run_number: u64,
    pub arch: Arch,
    pub version: String,
}

impl DevBuildIdentity {
    pub fn short_sha(&self) -> &str { self.commit_sha.get(..7).unwrap_or(&self.commit_sha) }
    pub fn display_label(&self) -> String { format!("Commit {}", self.short_sha()) }
    pub fn commit_url(&self) -> String { format!("https://github.com/{OFFICIAL_REPO}/commit/{}", self.commit_sha) }
    pub fn plugin_marker(&self) -> String { format!("dev:{}:{}", self.run_id, self.commit_sha) }

    pub fn from_build(build: &DevBuild, version: &str) -> Self {
        Self {
            commit_sha: build.commit_sha.to_ascii_lowercase(),
            run_id: build.run_id,
            run_number: build.run_number,
            arch: build.arch,
            version: version.trim().to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevUpdateDecision {
    UpToDate,
    DowngradeRefused,
    UpdateAvailable,
}

/// Strictly separates selected channel from actually installed identity.
pub fn installed_version_display(installed_ver: Option<&str>, dev: Option<&DevBuildIdentity>) -> String {
    if let Some(d) = dev {
        return d.display_label();
    }
    installed_ver.unwrap_or("-").to_string()
}

/// Compares developer builds by exact commit equality and monotonic `(run_number, run_id)`.
/// Never compares commit SHAs lexicographically.
pub fn compare_dev_build(installed: Option<&DevBuildIdentity>, candidate: &DevBuild) -> DevUpdateDecision {
    let Some(cur) = installed else {
        return DevUpdateDecision::UpdateAvailable;
    };
    if cur.commit_sha.eq_ignore_ascii_case(&candidate.commit_sha) {
        return DevUpdateDecision::UpToDate;
    }
    match (candidate.run_number, candidate.run_id).cmp(&(cur.run_number, cur.run_id)) {
        std::cmp::Ordering::Greater => DevUpdateDecision::UpdateAvailable,
        std::cmp::Ordering::Equal => DevUpdateDecision::UpToDate,
        std::cmp::Ordering::Less => DevUpdateDecision::DowngradeRefused,
    }
}

/// Returns true only when `stable_ver` is strictly newer than the recorded wait baseline.
pub fn should_offer_stable_after_wait(baseline: &str, stable_ver: &str) -> bool {
    parse_ver(baseline.trim()).zip(parse_ver(stable_ver.trim())).is_some_and(|(b, s)| s > b)
}

pub fn plugin_build_marker(dev: Option<&DevBuildIdentity>, semver: &str) -> String {
    match dev {
        Some(d) => d.plugin_marker(),
        None => format!("stable:{}", semver.trim()),
    }
}

/// Whether embedded plugins must be re-applied for `own_ver` (handles same-semver dev builds and Stable restores).
pub fn should_refresh_plugins(
    version_txt: &str,
    own_ver: &str,
    plugins_txt: &str,
    plugins_build_txt: &str,
    expected_marker: &str,
) -> bool {
    if version_txt.trim() != own_ver.trim() {
        return false;
    }
    let marker = expected_marker.trim();
    if plugins_build_txt.trim().is_empty() {
        if marker.starts_with("dev:") {
            return true;
        }
        return plugins_txt.trim() != own_ver.trim();
    }
    plugins_build_txt.trim() != marker
}

pub fn plugins_refresh_pending_in(home_dir: &Path, own_ver: &str) -> bool {
    let read = |p: PathBuf| fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default();
    let marker = super::transition::expected_marker_for_home(home_dir, own_ver);
    let pending_stable = super::transition::read_pending_stable_in(home_dir).is_some();
    pending_stable || should_refresh_plugins(
        &read(home_dir.join("version.txt")), own_ver,
        &read(home_dir.join("plugins.txt")), &read(plugins_build_file_in(home_dir)), &marker,
    )
}

pub fn plugins_refresh_pending_for_home(home_dir: &Path) -> bool {
    let v = fs::read_to_string(home_dir.join("version.txt")).map(|s| s.trim().to_string()).unwrap_or_default();
    if v.is_empty() { return super::transition::read_pending_stable_in(home_dir).is_some(); }
    plugins_refresh_pending_in(home_dir, &v)
}

pub fn plugins_refresh_pending() -> bool { plugins_refresh_pending_for_home(&home()) }

pub fn format_dev_build(id: &DevBuildIdentity) -> String {
    format!(
        "commit={}\nrun_id={}\nrun_number={}\narch={}\nversion={}\n",
        id.commit_sha.to_ascii_lowercase(),
        id.run_id,
        id.run_number,
        id.arch.label(),
        id.version.trim()
    )
}

/// Parses `dev-build.txt`; returns `None` on any missing or corrupt field.
pub fn parse_dev_build(text: &str) -> Option<DevBuildIdentity> {
    let (mut commit, mut run_id, mut run_number, mut arch, mut version) = (None, None, None, None, None);
    for line in text.lines() {
        let l = line.trim();
        if let Some(v) = l.strip_prefix("commit=") {
            commit = is_valid_commit_sha(v).then(|| v.to_ascii_lowercase());
        } else if let Some(v) = l.strip_prefix("run_id=") {
            run_id = v.parse::<u64>().ok().filter(|&n| n > 0);
        } else if let Some(v) = l.strip_prefix("run_number=") {
            run_number = v.parse::<u64>().ok().filter(|&n| n > 0);
        } else if let Some(v) = l.strip_prefix("arch=") {
            arch = match v {
                "x64" => Some(Arch::X64),
                "arm64" => Some(Arch::Arm64),
                _ => None,
            };
        } else if let Some(v) = l.strip_prefix("version=") {
            version = parse_ver(v).map(|_| v.to_string());
        }
    }
    Some(DevBuildIdentity {
        commit_sha: commit?,
        run_id: run_id?,
        run_number: run_number?,
        arch: arch?,
        version: version?,
    })
}

pub fn dev_build_file_in(home_dir: &Path) -> PathBuf {
    home_dir.join("dev-build.txt")
}

pub fn plugins_build_file_in(home_dir: &Path) -> PathBuf {
    home_dir.join("plugins-build.txt")
}

pub fn installed_dev_build_in(home_dir: &Path) -> Option<DevBuildIdentity> {
    fs::read_to_string(dev_build_file_in(home_dir)).ok().and_then(|s| parse_dev_build(&s))
}

pub fn write_dev_build_in(home_dir: &Path, id: &DevBuildIdentity) -> std::io::Result<()> {
    super::transition::write_atomic(&dev_build_file_in(home_dir), &format_dev_build(id))
}

pub fn clear_dev_build_in(home_dir: &Path) -> std::io::Result<()> {
    match fs::remove_file(dev_build_file_in(home_dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn installed_dev_build() -> Option<DevBuildIdentity> {
    installed_dev_build_in(&home())
}

pub fn update_channel() -> UpdateChannel {
    UpdateChannel::from_dword(crate::reg::get_dword(ARP_KEY, UPDATE_CHANNEL_VALUE))
}

pub fn dev_wait_baseline() -> Option<String> {
    crate::reg::get_text(ARP_KEY, DEV_WAIT_BASELINE_VALUE)
        .map(|s| s.trim().to_string())
        .filter(|s| parse_ver(s).is_some())
}

pub fn dev_update_state_file() -> PathBuf {
    PathBuf::from(crate::launch::program_data_dir())
        .join("WinRust")
        .join("dev-update-state.txt")
}

pub fn dev_downloads_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("WinRust")
        .join("dev-downloads")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevCheckState {
    pub checked: Option<u64>,
    pub commit_sha: Option<String>,
    pub run_id: Option<u64>,
    pub run_number: Option<u64>,
    pub signed: bool,
    pub note: String,
}

pub fn parse_dev_update_state(text: &str) -> DevCheckState {
    let mut st = DevCheckState::default();
    for line in text.lines() {
        let l = line.trim();
        if let Some(v) = l.strip_prefix("checked=") {
            st.checked = v.parse::<u64>().ok();
        } else if let Some(v) = l.strip_prefix("commit=") {
            st.commit_sha = is_valid_commit_sha(v).then(|| v.to_ascii_lowercase());
        } else if let Some(v) = l.strip_prefix("run_id=") {
            st.run_id = v.parse::<u64>().ok().filter(|&n| n > 0);
        } else if let Some(v) = l.strip_prefix("run_number=") {
            st.run_number = v.parse::<u64>().ok().filter(|&n| n > 0);
        } else if let Some(v) = l.strip_prefix("signed=") {
            st.signed = v == "1";
        } else if let Some(v) = l.strip_prefix("note=") {
            st.note = v.to_string();
        }
    }
    st
}

pub fn read_dev_update_state() -> DevCheckState {
    fs::read_to_string(dev_update_state_file())
        .ok()
        .map(|s| parse_dev_update_state(&s))
        .unwrap_or_default()
}

pub fn write_dev_update_state(checked: u64, build: Option<&DevBuild>, note: &str) -> std::io::Result<()> {
    write_dev_update_state_signed(checked, build, false, note)
}

pub fn write_dev_update_state_signed(checked: u64, build: Option<&DevBuild>, signed: bool, note: &str) -> std::io::Result<()> {
    let clean_note = note.replace(['\r', '\n'], " ");
    let sflag = u8::from(signed);
    let body = match build {
        Some(b) => format!(
            "checked={checked}\ncommit={}\nrun_id={}\nrun_number={}\nsigned={sflag}\nnote={clean_note}\n",
            b.commit_sha.to_ascii_lowercase(), b.run_id, b.run_number
        ),
        None => format!("checked={checked}\ncommit=\nrun_id=\nrun_number=\nsigned=0\nnote={clean_note}\n"),
    };
    super::transition::write_atomic(&dev_update_state_file(), &body)
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod channel_tests;
