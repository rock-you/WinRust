//! Automatic updates without a UAC prompt: a scheduled task runs `WinRust.exe autoupdate watch` as SYSTEM every hour.
//! On the default Stable channel, it reads the latest release's signed manifest (manifest.rs), downloads only the exes
//! whose hash differs from the installed copy, checks each against the manifest and swaps it in.
//! On the optional Developer channel (off by default, persisted in HKLM), hourly SYSTEM checks are strictly anonymous
//! and notify-only; signed developer releases can auto-install when enabled, while unsigned Actions builds download via unelevated GCM and confirm every install.
//! Only files that are already in Program Files get replaced.
//!
//! A running exe cannot be overwritten but can be renamed: the old one becomes `<name>.exe.old` (deleted on the next run)
//! and the new one is used from the program's next start (sign-in, reboot, or when rs-shell restarts it).
use crate::*;
mod engine;
mod manifest;
mod schedule;
mod swap;
pub(crate) use swap::target_files;
use engine::{ReleaseConfig, ReleaseTransport, combine_outcomes, place_own};
use i18n::install::{ARP_KEY as ARP, autoupdate_enabled, home, self_exe, version_file};
use manifest::{marker_outdated, sha256_hex, ver};

/// The owner's ed25519 public key (`winrust-sign keygen`). The private half never enters the repository.
const KEY: &str = include_str!("../../update-key.pub");
pub(crate) const BASE: &str = i18n::install::RELEASE_BASE;
const TASK: &str = "WinRust-update";
const UPDATER_LNK: &str = "WinRust Updater";

mod apply;
mod channel_logic;
mod dev_channel;
mod dev_install;
mod dev_install_logic;
mod locks;
mod settings;
mod release_targets;
mod stage2;
mod watch;

use apply::*;
use locks::*;
use settings::*;
use release_targets::*;
use stage2::*;
use watch::*;

pub(crate) use apply::{autoupdate, autoupdate_apply};
pub(crate) use dev_channel::{DevProbeOutcome, probe_dev_outcome, probe_stable_version_readonly, retry_plugin_refresh, return_to_stable, set_channel, wait_for_next_stable};
pub(crate) use dev_install::{dev_cli, install_signed_dev, install_unsigned_dev_with_consent, set_dev_autoupdate, set_dev_notify_only};
pub(crate) use settings::{
    manual_check, probe_latest, set_autoupdate, set_notify_only, sync_dev_dl_helper,
    sync_updater_presence, tracked_version, updater_sync,
};
pub(crate) use release_targets::StaleCheck;
pub(crate) use watch::{NEWER, autoupdate_watch, current, internet_online, look_for_update, NOTIFY_SUPPRESSED};
