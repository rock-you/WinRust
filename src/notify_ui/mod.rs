//! Fullscreen-safe update notifications:
//! - When `topbar` is NOT installed: uses the native Windows 10/11 Toast notification system (Action Center)
//!   with "Not now" and "Update now" buttons (no PowerShell, pure WinRT COM).
//! - When `topbar` IS installed (or if native Windows toasts fail/are disabled): shows a custom dark bottom-right
//!   popup anchored above `topbar` / the taskbar.
//! Both paths respect `SHQueryUserNotificationState` so nothing pops up over fullscreen games or apps.
use crate::*;


mod popup;
mod toast;

pub(crate) use toast::{
    launch_dev_uri, launch_notice, parse_apply_uri, parse_dev_uri, refresh_toast_if_registered, unregister_toast,
};
use popup::show_custom_popup;
use toast::show_windows_toast;

/// Handles `--apply-uri`, `--notify`, and `--updater` entry modes. Returns `true` when handled.
pub(crate) fn handle_mode_args(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("--apply-uri") => {
            let raw = args.get(1).map(String::as_str).unwrap_or("");
            if let Some(ver) = parse_apply_uri(raw) {
                launch_notice(&i18n::install::UpdateNotice::Stable(ver));
            } else if let Some(action) = parse_dev_uri(raw) {
                launch_dev_uri(action);
            }
            true
        }
        Some("--notify") => {
            let raw = args.get(1).map(String::as_str).unwrap_or("");
            if i18n::install::parse_notify_id(raw).is_none() { std::process::exit(2); }
            let force = cfg!(debug_assertions) && args.iter().any(|a| a == "--force");
            if !show(raw, force) { std::process::exit(NOTIFY_SUPPRESSED as i32); }
            true
        }
        Some("--updater") => {
            let demo = cfg!(debug_assertions) && args.iter().any(|a| a == "--demo-update");
            let dev_intent = if args.iter().any(|a| a == "--dev-refresh") {
                Some(i18n::install::DevNoticeAction::Refresh)
            } else if args.iter().any(|a| a == "--dev-check") {
                Some(i18n::install::DevNoticeAction::Check)
            } else {
                None
            };
            let apply = args.iter().position(|a| a == "--apply")
                .and_then(|i| args.get(i + 1))
                .filter(|v| i18n::install::parse_ver(v).is_some())
                .cloned();
            updater_ui::run(demo, apply, dev_intent);
            true
        }
        _ => false,
    }
}

/// Shows an update notification unless a fullscreen game/app/presentation is active (unless `ignore_fullscreen` is true).
/// Rejects malformed/untrusted notification identifiers before showing anything.
/// Returns `false` if suppressed due to fullscreen/busy mode or invalid identifier.
pub(crate) fn show(raw_id: &str, ignore_fullscreen: bool) -> bool {
    let Some(notice) = i18n::install::parse_notify_id(raw_id) else {
        return false;
    };
    if !ignore_fullscreen && i18n::install::is_fullscreen_or_busy() {
        return false;
    }
    if !bar_dir().join("topbar.exe").is_file() {
        if show_windows_toast(&notice).is_ok() {
            return true;
        }
    }
    show_custom_popup(&notice);
    true
}
