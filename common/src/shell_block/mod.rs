//! Blocks unneeded Windows shell processes configured by rtaskmgr's Speed page and the Windows Search host
//! process when rust-search replaces Windows Search.
//!
//! Packaged AppX apps are activated by `svchost.exe`, which ignores their IFEO `Debugger` value (#2788).
//! `topbar` and `rs-launcher` both call `guard_loop()`, which coordinates via a named mutex so only a single
//! `SetWinEventHook` + 30 s sweep runs across the session. When nothing is blocked, the guard holds no hook
//! and sleeps on a registry-change event (zero idle CPU). Repeated respawns are throttled by `backoff`.

pub mod backoff;
mod guard;

pub use guard::guard_loop;

pub const SHELL_EXES: [&str; 4] = ["StartMenuExperienceHost.exe", "Widgets.exe", "WidgetService.exe", "PhoneExperienceHost.exe"];
pub const IFEO_SUBKEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
pub const IFEO_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
pub const ALL_MASK: u8 = (1 << SHELL_EXES.len()) - 1;
pub const SEARCH_BIT: u8 = 1 << 4;
pub const KEEP_SEARCH_KEY: &str = r"HKLM\SOFTWARE\plugin-launcher";
pub const KEEP_SEARCH_VAL: &str = "KeepWindowsSearch";

/// Windows Search host executable for a given Windows build number.
pub fn search_host_exe(build: u32) -> &'static str {
    match build {
        ..19041 => "SearchUI.exe",
        19041..22000 => "SearchApp.exe",
        _ => "SearchHost.exe",
    }
}

/// Shell host executables eligible for blocking on a given Windows build.
/// Win10 1803/1809 LTSC (`< 18362`) has no standalone StartMenuExperienceHost and must never block `ShellExperienceHost.exe`.
pub fn shell_exes_for_build(build: u32) -> &'static [&'static str] {
    match build {
        ..18362 => &[],
        18362..22000 => &SHELL_EXES[..1],
        _ => &SHELL_EXES,
    }
}

/// Machine-wide HKLM policy `(key, value_name)` that disables Windows News & Interests / Widgets on `build`.
pub fn feeds_policy_for_build(build: u32) -> Option<(&'static str, &'static str)> {
    match build {
        19041..22000 => Some((r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Feeds", "EnableFeeds")),
        22000.. => Some((r"HKLM\SOFTWARE\Policies\Microsoft\Dsh", "AllowNewsAndInterests")),
        _ => None,
    }
}

/// What Windows runs instead of a blocked exe: `systray.exe` shows nothing and exits immediately.
pub fn noop_debugger() -> String {
    format!(r"{}\System32\systray.exe", crate::launch::windows_dir().trim_end_matches('\\'))
}

/// Full registry path of `exe`'s IFEO key (`HKLM\...\Image File Execution Options\<exe>`).
pub fn ifeo_key(exe: &str) -> String {
    format!(r"{IFEO_KEY}\{exe}")
}

/// Whether an IFEO `Debugger` value was written by WinRust's shell blocker (and not another debugger/tool).
pub fn is_noop_debugger(v: &str) -> bool {
    v.to_lowercase().ends_with(r"\system32\systray.exe")
}

/// Whether an IFEO `Debugger` value was written by WinRust to block the Windows Search host.
pub fn is_search_block_debugger(v: &str) -> bool {
    v.trim().eq_ignore_ascii_case("cmd.exe /c exit") || is_noop_debugger(v)
}

/// Current IFEO `Debugger` string for `exe`, if present.
pub fn debugger(exe: &str) -> Option<String> {
    crate::reg::get_text(&ifeo_key(exe), "Debugger")
}

/// Bitmask over `SHELL_EXES` whose IFEO `Debugger` is ours, computed via `get_debugger`.
pub fn mask_from(mut get_debugger: impl FnMut(&str) -> Option<String>) -> u8 {
    let mut mask = 0u8;
    for (i, exe) in SHELL_EXES.iter().enumerate() {
        if get_debugger(exe).is_some_and(|d| is_noop_debugger(&d)) {
            mask |= 1 << i;
        }
    }
    mask
}

/// Unified guard bitmask for `build`: build-appropriate `SHELL_EXES` (bits 0..3) + `SEARCH_BIT` (bit 4) when
/// Windows Search is not kept and its build-mapped host has our IFEO block.
pub fn guard_mask_for_build(build: u32, keep_windows_search: bool, mut get_debugger: impl FnMut(&str) -> Option<String>) -> u8 {
    let mut mask = 0u8;
    for (i, exe) in shell_exes_for_build(build).iter().enumerate() {
        if get_debugger(exe).is_some_and(|d| is_noop_debugger(&d)) {
            mask |= 1 << i;
        }
    }
    if !keep_windows_search && get_debugger(search_host_exe(build)).is_some_and(|d| is_search_block_debugger(&d)) {
        mask |= SEARCH_BIT;
    }
    mask
}

pub(super) fn active_guard_mask() -> u8 {
    let keep = crate::reg::get_dword(KEEP_SEARCH_KEY, KEEP_SEARCH_VAL) == Some(1);
    guard_mask_for_build(crate::windows_build(), keep, debugger)
}

/// Live bitmask of `SHELL_EXES` currently blocked with our IFEO `Debugger`.
pub fn blocked_mask() -> u8 {
    mask_from(debugger)
}

pub fn all_blocked() -> bool {
    blocked_mask() == ALL_MASK
}

pub fn any_blocked() -> bool {
    blocked_mask() != 0
}

/// Whether `name` matches any exe whose bit is set in `mask` (ASCII case-insensitive).
pub fn matches_mask(mask: u8, name: &str) -> bool {
    mask != 0 && SHELL_EXES.iter().enumerate().any(|(i, exe)| mask & (1 << i) != 0 && name.eq_ignore_ascii_case(exe))
}

/// Returns the backoff slot index (`0..4` for shell exes, `4` for search host) if `name` matches `mask` on `build`.
pub fn matches_guard_slot(build: u32, mask: u8, name: &str) -> Option<usize> {
    if mask == 0 {
        return None;
    }
    for (i, exe) in shell_exes_for_build(build).iter().enumerate() {
        if mask & (1 << i) != 0 && name.eq_ignore_ascii_case(exe) {
            return Some(i);
        }
    }
    if mask & SEARCH_BIT != 0 && name.eq_ignore_ascii_case(search_host_exe(build)) {
        return Some(4);
    }
    None
}

/// Ends every running process matching `mask` in a single process snapshot. Returns how many were ended.
pub fn kill_matching(mask: u8) -> usize {
    if mask == 0 {
        return 0;
    }
    let me = std::process::id();
    let mut killed = 0;
    for (pid, name) in crate::proc::list() {
        if pid != me && matches_mask(mask, &name) {
            crate::proc::kill(pid);
            killed += 1;
        }
    }
    killed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct GuardDiff {
    pub(super) hook: Option<bool>,
    pub(super) sweep: u8,
}

pub(super) fn transition(prev: u8, next: u8) -> GuardDiff {
    let hook = match (prev != 0, next != 0) {
        (false, true) => Some(true),
        (true, false) => Some(false),
        _ => None,
    };
    GuardDiff { hook, sweep: next & !prev }
}

pub(super) fn should_check_window(mask: u8, id_object: i32, id_child: i32, pid: u32, last_pid: u32) -> bool {
    mask != 0 && id_object == 0 && id_child == 0 && pid != 0 && pid != last_pid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_maps_search_host_shell_exes_and_feeds_policy() {
        for b in [0, 17134, 17763, 18361] {
            assert_eq!(search_host_exe(b), "SearchUI.exe", "build {b}");
            assert!(shell_exes_for_build(b).is_empty(), "build {b} must not block any shell exe");
            assert_eq!(feeds_policy_for_build(b), None, "build {b}");
        }
        for b in [18362, 18363, 19040] {
            assert_eq!(search_host_exe(b), "SearchUI.exe", "build {b}");
            assert_eq!(shell_exes_for_build(b), &["StartMenuExperienceHost.exe"]);
            assert_eq!(feeds_policy_for_build(b), None);
        }
        for b in [19041, 19044, 19045, 21999] {
            assert_eq!(search_host_exe(b), "SearchApp.exe", "build {b}");
            assert_eq!(shell_exes_for_build(b), &["StartMenuExperienceHost.exe"]);
            assert_eq!(feeds_policy_for_build(b), Some((r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Feeds", "EnableFeeds")));
        }
        for b in [22000, 22631, 26100] {
            assert_eq!(search_host_exe(b), "SearchHost.exe", "build {b}");
            assert_eq!(shell_exes_for_build(b), &SHELL_EXES);
            assert_eq!(feeds_policy_for_build(b), Some((r"HKLM\SOFTWARE\Policies\Microsoft\Dsh", "AllowNewsAndInterests")));
        }
    }

    #[test]
    fn guard_mask_combines_build_shell_exes_and_search_respecting_keep_switch() {
        let all_blocked = |exe: &str| match exe {
            "SearchUI.exe" | "SearchApp.exe" | "SearchHost.exe" => Some("cmd.exe /c exit".into()),
            _ => Some(r"C:\Windows\System32\systray.exe".into()),
        };

        assert_eq!(guard_mask_for_build(17763, false, all_blocked), SEARCH_BIT);
        assert_eq!(guard_mask_for_build(17763, true, all_blocked), 0);
        assert_eq!(matches_guard_slot(17763, SEARCH_BIT, "searchui.exe"), Some(4));
        assert_eq!(matches_guard_slot(17763, SEARCH_BIT, "SearchHost.exe"), None);
        assert_eq!(matches_guard_slot(17763, ALL_MASK | SEARCH_BIT, "StartMenuExperienceHost.exe"), None);
        assert_eq!(matches_guard_slot(17763, ALL_MASK | SEARCH_BIT, "ShellExperienceHost.exe"), None);

        assert_eq!(guard_mask_for_build(19044, false, all_blocked), 0b0001 | SEARCH_BIT);
        assert_eq!(guard_mask_for_build(19044, true, all_blocked), 0b0001);
        assert_eq!(matches_guard_slot(19044, 0b0001 | SEARCH_BIT, "SearchApp.exe"), Some(4));
        assert_eq!(matches_guard_slot(19044, 0b0001 | SEARCH_BIT, "StartMenuExperienceHost.exe"), Some(0));
        assert_eq!(matches_guard_slot(19044, ALL_MASK | SEARCH_BIT, "Widgets.exe"), None);

        assert_eq!(guard_mask_for_build(22631, false, all_blocked), ALL_MASK | SEARCH_BIT);
        assert_eq!(guard_mask_for_build(22631, true, all_blocked), ALL_MASK);
        assert_eq!(matches_guard_slot(22631, ALL_MASK | SEARCH_BIT, "searchhost.exe"), Some(4));
        assert_eq!(matches_guard_slot(22631, ALL_MASK | SEARCH_BIT, "Widgets.exe"), Some(1));

        assert_eq!(guard_mask_for_build(22631, false, |_| Some(r"C:\Debuggers\windbg.exe".into())), 0);
    }

    #[test]
    fn debugger_detection_and_paths() {
        let dbg = noop_debugger();
        assert!(is_noop_debugger(&dbg), "our own noop debugger must match: {dbg}");
        assert!(is_noop_debugger(r"C:\WINDOWS\System32\systray.exe"));
        assert!(is_noop_debugger(r"D:\Win\SYSTEM32\SYSTRAY.EXE"));
        assert!(!is_noop_debugger("cmd.exe /c exit"));
        assert!(is_search_block_debugger("cmd.exe /c exit"));
        assert!(is_search_block_debugger("CMD.EXE /C EXIT"));
        assert!(is_search_block_debugger(&dbg));
        assert!(!is_search_block_debugger(r"C:\Debuggers\windbg.exe"));
        assert!(!is_noop_debugger(r"C:\Tools\systray.exe"));
        assert!(!is_noop_debugger(""));
        assert_eq!(ifeo_key("StartMenuExperienceHost.exe"), format!(r"{IFEO_KEY}\StartMenuExperienceHost.exe"));
    }

    #[test]
    fn mask_counts_only_our_debugger_and_matches_case_insensitively() {
        assert_eq!(mask_from(|_| None), 0);
        assert_eq!(mask_from(|_| Some("cmd.exe /c exit".into())), 0);
        let full = mask_from(|_| Some(r"C:\Windows\System32\systray.exe".into()));
        assert_eq!(full, ALL_MASK);

        let partial = mask_from(|exe| match exe {
            "StartMenuExperienceHost.exe" => Some(r"C:\Windows\System32\systray.exe".into()),
            "Widgets.exe" => Some(r"C:\Debuggers\windbg.exe".into()),
            "PhoneExperienceHost.exe" => Some(r"c:\windows\system32\systray.exe".into()),
            _ => None,
        });
        assert_eq!(partial, 0b1001);
        assert!(matches_mask(partial, "StartMenuExperienceHost.exe"));
        assert!(matches_mask(partial, "startmenuexperiencehost.exe"));
        assert!(matches_mask(partial, "PHONEEXPERIENCEHOST.EXE"));
        assert!(!matches_mask(partial, "Widgets.exe"));
        assert!(!matches_mask(partial, "WidgetService.exe"));
        assert!(!matches_mask(partial, "SearchHost.exe"));
        assert!(!matches_mask(partial, "MyStartMenuExperienceHost.exe"));
        assert!(!matches_mask(0, "StartMenuExperienceHost.exe"));
    }

    #[test]
    fn transitions_install_sweep_and_disarm_cleanly() {
        assert_eq!(transition(0, 0), GuardDiff { hook: None, sweep: 0 });
        assert_eq!(transition(0, ALL_MASK), GuardDiff { hook: Some(true), sweep: ALL_MASK });
        assert_eq!(transition(0, 0b0001), GuardDiff { hook: Some(true), sweep: 0b0001 });
        assert_eq!(transition(0b0001, 0b0011), GuardDiff { hook: None, sweep: 0b0010 });
        assert_eq!(transition(0b0011, ALL_MASK), GuardDiff { hook: None, sweep: 0b1100 });
        assert_eq!(transition(ALL_MASK, ALL_MASK), GuardDiff { hook: None, sweep: 0 });
        assert_eq!(transition(ALL_MASK, 0b0001), GuardDiff { hook: None, sweep: 0 });
        assert_eq!(transition(0b0001, 0), GuardDiff { hook: Some(false), sweep: 0 });
        assert_eq!(transition(ALL_MASK, 0), GuardDiff { hook: Some(false), sweep: 0 });
    }

    #[test]
    fn window_event_filter_skips_inactive_non_windows_and_duplicate_pids() {
        assert!(should_check_window(0b0001, 0, 0, 42, 0));
        assert!(should_check_window(0b0001, 0, 0, 43, 42));
        assert!(!should_check_window(0, 0, 0, 42, 0), "inactive guard must not inspect windows");
        assert!(!should_check_window(0b0001, -4, 0, 42, 0), "non-OBJID_WINDOW event");
        assert!(!should_check_window(0b0001, 0, 1, 42, 0), "child element event");
        assert!(!should_check_window(0b0001, 0, 0, 0, 0), "pid 0");
        assert!(!should_check_window(0b0001, 0, 0, 42, 42), "consecutive window of same pid");
    }

    #[test]
    fn ifeo_watch_opens_read_only_on_windows() {
        let watch = guard::IfeoWatch::open();
        assert!(watch.is_some(), "KEY_NOTIFY on HKLM IFEO should succeed for normal users");
    }
}
