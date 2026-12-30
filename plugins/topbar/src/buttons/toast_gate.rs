//! Gating for WinRust notification banners (`Opt::NoToasts` mode + Windows native toast host detection).

const NATIVE_TOAST_HOSTS: [&str; 3] = ["ShellExperienceHost.exe", "ShellAppRuntime.exe", "ShellHost.exe"];
const PUSH_NOTIF_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\PushNotifications";

/// Persisted values of `topbar-no-toasts.txt`:
/// `0` (absent) = Auto, `1` = Off, `2` = Always.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastMode {
    Auto,
    Off,
    Always,
}

pub(crate) fn toast_mode_from_opt(raw: u32) -> ToastMode {
    match raw {
        0 => ToastMode::Auto,
        2 => ToastMode::Always,
        _ => ToastMode::Off,
    }
}

pub(crate) fn toast_enabled(raw: u32) -> bool {
    toast_mode_from_opt(raw) != ToastMode::Off
}

pub(crate) fn is_native_toast_host_proc(name: &str) -> bool {
    NATIVE_TOAST_HOSTS.iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// Pure check: Windows 11 can still render native toast banners without `explorer.exe` whenever
/// `ToastEnabled` is not 0 and a Shell Experience toast host process is running (#4154).
pub(crate) fn native_toast_host_active<I, S>(procs: I, toast_enabled_dword: Option<u32>) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    toast_enabled_dword.unwrap_or(1) != 0 && procs.into_iter().any(|p| is_native_toast_host_proc(p.as_ref()))
}

/// Checks whether Windows' native toast host is currently active (fast-paths out when `ToastEnabled == 0`).
pub(crate) fn detect_native_toast_host() -> bool {
    let reg_val = winrust_common::reg::get_dword(PUSH_NOTIF_KEY, "ToastEnabled");
    if reg_val == Some(0) {
        return false;
    }
    let procs = winrust_common::proc::list();
    native_toast_host_active(procs.iter().map(|(_, name)| name.as_str()), reg_val)
}

/// Refresh native toast host state on shell changes and every 5 s to avoid walking processes every 1 s tick. Only `Auto`
/// asks for it (#4626); coming back to it, `known` is still -1 and the host is looked for at once.
pub(crate) fn should_poll_native_toast_host(mode: ToastMode, tick: u32, shell_changed: bool, known: i8) -> bool {
    mode == ToastMode::Auto && (shell_changed || known < 0 || tick.is_multiple_of(5))
}

/// Pure gating: WinRust pops app notifications in `Always` mode, never in `Off` mode, and in `Auto` mode
/// only when neither Explorer nor Windows' native toast host is presenting native banners (#4154).
pub(crate) fn should_pop_toasts(
    tray_present: bool,
    tray_visible: bool,
    explorer_shell: bool,
    native_toast_host: bool,
    mode: ToastMode,
) -> bool {
    match mode {
        ToastMode::Off => false,
        ToastMode::Always => true,
        ToastMode::Auto => !(tray_visible || (tray_present && explorer_shell) || native_toast_host),
    }
}

/// Pure gating: poll WinRT notifications (and run the DB watcher) whenever WinRust pops banners or Oxid's bell is on.
pub(crate) fn should_poll_notifs(pop: bool, mac_bell: bool) -> bool {
    pop || mac_bell
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_mode_decodes_backward_compatibly() {
        assert_eq!(toast_mode_from_opt(0), ToastMode::Auto);
        assert_eq!(toast_mode_from_opt(1), ToastMode::Off);
        assert_eq!(toast_mode_from_opt(2), ToastMode::Always);
        assert_eq!(toast_mode_from_opt(99), ToastMode::Off);
        assert!(toast_enabled(0));
        assert!(!toast_enabled(1));
        assert!(toast_enabled(2));
        assert!(!toast_enabled(99));
    }

    #[test]
    fn native_toast_host_detection_checks_processes_and_toast_enabled_reg() {
        assert!(native_toast_host_active(["topbar.exe", "ShellExperienceHost.exe"], Some(1)));
        assert!(native_toast_host_active(["shellappruntime.exe"], None));
        assert!(native_toast_host_active(["ShellHost.exe"], Some(1)));
        assert!(!native_toast_host_active(["topbar.exe", "rs-shell.exe"], Some(1)));
        assert!(!native_toast_host_active(["ShellExperienceHost.exe"], Some(0)));
        assert!(!native_toast_host_active(std::iter::empty::<&str>(), None));
    }

    #[test]
    fn native_toast_host_poll_cadence_runs_on_shell_change_and_every_5s() {
        let auto = |tick, shell_changed| should_poll_native_toast_host(ToastMode::Auto, tick, shell_changed, 0);
        assert!(auto(0, false));
        assert!(!auto(1, false));
        assert!(auto(1, true));
        assert!(!auto(4, false));
        assert!(auto(5, false));
    }

    #[test]
    fn native_toast_host_is_looked_for_in_auto_only_and_at_once_when_auto_returns() {
        for mode in [ToastMode::Off, ToastMode::Always] {
            assert!(!should_poll_native_toast_host(mode, 5, true, -1));
        }
        assert!(should_poll_native_toast_host(ToastMode::Auto, 1, false, -1));
        assert!(!should_poll_native_toast_host(ToastMode::Auto, 1, false, 1));
    }

    #[test]
    fn notification_gating_respects_explorer_native_toast_host_and_mode() {
        // Auto mode, Explorer absent and no native toast host: WinRust pops and polls.
        assert!(should_pop_toasts(false, false, false, false, ToastMode::Auto));
        assert!(should_poll_notifs(true, false));
        // Auto mode, Explorer launched temporarily as helper (hidden tray, non-shell, no native host): WinRust still pops.
        assert!(should_pop_toasts(true, false, false, false, ToastMode::Auto));
        // Auto mode, Explorer visible OR acting as Windows shell (even with hidden tray): avoid duplicate banners.
        assert!(!should_pop_toasts(true, true, false, false, ToastMode::Auto));
        assert!(!should_pop_toasts(true, true, true, false, ToastMode::Auto));
        assert!(!should_pop_toasts(true, false, true, false, ToastMode::Auto));
        // Auto mode, rs-shell replaces Explorer but Windows 11 native toast host is active (#4154): suppress duplicate.
        assert!(!should_pop_toasts(false, false, false, true, ToastMode::Auto));
        assert!(!should_poll_notifs(false, false));
        assert!(should_poll_notifs(false, true)); // Oxid bell still counts
        // Off mode suppresses pops regardless of Explorer or native host state.
        assert!(!should_pop_toasts(false, false, false, false, ToastMode::Off));
        assert!(!should_pop_toasts(true, false, false, false, ToastMode::Off));
        // Always mode pops even when Explorer or Windows 11 native toast host is active.
        assert!(should_pop_toasts(false, false, false, true, ToastMode::Always));
        assert!(should_pop_toasts(true, true, true, true, ToastMode::Always));
    }
}
