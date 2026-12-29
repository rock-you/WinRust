//! Verified `Shell_TrayWnd` lookup: finds the real `explorer.exe` taskbar without being fooled by `topbar`'s own
//! `Shell_TrayWnd` host or third-party windows.
use super::explorer::{pid_of, shell_pid, w};
use crate::proc;
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::FindWindowExW};

/// Defensive cap on `FindWindowExW` enumeration so a pathological window list can never loop indefinitely.
pub(crate) const MAX_TRAY_WINDOWS: usize = 64;

/// Result of looking up the real `explorer.exe` `Shell_TrayWnd`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellTray {
    /// Verified `Shell_TrayWnd` owned by `%SystemRoot%\explorer.exe`.
    Valid(HWND),
    /// No `Shell_TrayWnd` owned by `explorer.exe` was found.
    NotFound,
    /// At least one `Shell_TrayWnd` exists whose owning process could not be queried (e.g. access denied).
    /// Callers must treat this conservatively: never hide/touch it and never trigger recovery actions.
    Unverified,
}

impl ShellTray {
    /// Returns the verified `HWND`, or null for `NotFound` / `Unverified`.
    pub fn hwnd(self) -> HWND {
        match self {
            Self::Valid(h) => h,
            Self::NotFound | Self::Unverified => std::ptr::null_mut(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CandidateOutcome {
    Valid(usize),
    NotFound,
    Unverified,
}

/// Pure check: `exe_path` points to `<windows_dir>\explorer.exe` (case-insensitive).
/// Never falls back to a bare basename check, so an `explorer.exe` outside Windows cannot match.
pub(crate) fn is_explorer_exe(exe_path: &str, windows_dir: &str) -> bool {
    let root = windows_dir.trim().trim_end_matches(['\\', '/']);
    if root.is_empty() {
        return false;
    }
    let expected = format!(r"{root}\explorer.exe");
    exe_path.trim().eq_ignore_ascii_case(&expected)
}

/// Pure selection over top-level `Shell_TrayWnd` candidates `(hwnd, pid, exe_path)`.
/// `shell_pid` (from `GetShellWindow()`) is only a preference when it matches a verified `explorer.exe` candidate,
/// never a requirement: under `rust-explorer --desktop` or ReShell, `GetShellWindow()` may belong to another process or be null.
pub(crate) fn select_shell_tray<'a>(
    candidates: impl IntoIterator<Item = (usize, u32, Option<&'a str>)>,
    shell_pid: Option<u32>,
    exclude_hwnd: usize,
    windows_dir: &str,
) -> CandidateOutcome {
    let preferred = shell_pid.filter(|&p| p != 0);
    let mut first_valid: Option<usize> = None;
    let mut saw_unverified = false;
    for (hwnd, pid, exe_path) in candidates.into_iter().take(MAX_TRAY_WINDOWS) {
        if hwnd == 0 || hwnd == exclude_hwnd {
            continue;
        }
        if pid == 0 {
            saw_unverified = true;
            continue;
        }
        match exe_path {
            Some(path) if is_explorer_exe(path, windows_dir) => {
                if preferred == Some(pid) {
                    return CandidateOutcome::Valid(hwnd);
                }
                first_valid.get_or_insert(hwnd);
            }
            Some(_) => {}
            None => saw_unverified = true,
        }
    }
    if let Some(h) = first_valid {
        CandidateOutcome::Valid(h)
    } else if saw_unverified {
        CandidateOutcome::Unverified
    } else {
        CandidateOutcome::NotFound
    }
}

/// Pure same-PID filter for `Shell_SecondaryTrayWnd` candidates `(hwnd, pid)`.
pub(crate) fn filter_secondary_trays(
    candidates: impl IntoIterator<Item = (usize, u32)>,
    primary_pid: u32,
    exclude_hwnd: usize,
) -> Vec<usize> {
    if primary_pid == 0 {
        return Vec::new();
    }
    candidates
        .into_iter()
        .take(MAX_TRAY_WINDOWS)
        .filter(|&(h, pid)| h != 0 && h != exclude_hwnd && pid == primary_pid)
        .map(|(h, _)| h)
        .collect()
}

/// Finds the real `explorer.exe` `Shell_TrayWnd` among all top-level windows.
pub fn find_shell_tray_wnd() -> ShellTray {
    find_shell_tray_wnd_excluding(std::ptr::null_mut())
}

/// Finds the real `explorer.exe` `Shell_TrayWnd`, ignoring `exclude` (e.g. `topbar`'s own `Shell_TrayWnd` host).
pub fn find_shell_tray_wnd_excluding(exclude: HWND) -> ShellTray {
    let sp = shell_pid();
    let windows_dir = crate::launch::windows_dir();
    let cls = w("Shell_TrayWnd");
    let mut entries: Vec<(usize, u32, Option<String>)> = Vec::new();
    let mut h = std::ptr::null_mut();
    for _ in 0..MAX_TRAY_WINDOWS {
        h = unsafe { FindWindowExW(std::ptr::null_mut(), h, cls.as_ptr(), std::ptr::null()) };
        if h.is_null() {
            break;
        }
        if h == exclude {
            continue;
        }
        let pid = pid_of(h);
        let exe = if pid == 0 { None } else { proc::exe_path(pid) };
        entries.push((h as usize, pid, exe));
    }
    match select_shell_tray(
        entries.iter().map(|(hwnd, pid, exe)| (*hwnd, *pid, exe.as_deref())),
        sp,
        exclude as usize,
        &windows_dir,
    ) {
        CandidateOutcome::Valid(hwnd) => ShellTray::Valid(hwnd as HWND),
        CandidateOutcome::NotFound => ShellTray::NotFound,
        CandidateOutcome::Unverified => ShellTray::Unverified,
    }
}

/// Returns `[primary, secondary...]` for the real `explorer.exe` taskbars, ignoring `exclude`.
/// Primary is null when `NotFound` or `Unverified`, in which case no secondary windows are returned.
pub fn find_shell_tray_wnds_excluding(exclude: HWND) -> Vec<HWND> {
    let primary = find_shell_tray_wnd_excluding(exclude).hwnd();
    let mut v = vec![primary];
    let target_pid = if primary.is_null() { 0 } else { pid_of(primary) };
    if target_pid == 0 {
        return v;
    }
    let (cls, mut h) = (w("Shell_SecondaryTrayWnd"), std::ptr::null_mut());
    let mut raw = Vec::new();
    for _ in 0..MAX_TRAY_WINDOWS {
        h = unsafe { FindWindowExW(std::ptr::null_mut(), h, cls.as_ptr(), std::ptr::null()) };
        if h.is_null() {
            break;
        }
        raw.push((h as usize, pid_of(h)));
    }
    v.extend(filter_secondary_trays(raw, target_pid, exclude as usize).into_iter().map(|w| w as HWND));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN_ROOT: &str = r"C:\Windows";

    #[test]
    fn shell_window_on_rust_explorer_still_finds_valid_explorer_tray() {
        let candidates = [
            (0x100, 200, Some(r"C:\Program Files\WinRust\topbar.exe")),
            (0x200, 300, Some(r"C:\Windows\explorer.exe")),
        ];
        // GetShellWindow() belongs to rust-explorer (PID 999), not explorer (PID 300).
        assert_eq!(select_shell_tray(candidates, Some(999), 0, WIN_ROOT), CandidateOutcome::Valid(0x200));
        // GetShellWindow() is null (None).
        assert_eq!(select_shell_tray(candidates, None, 0, WIN_ROOT), CandidateOutcome::Valid(0x200));
    }

    #[test]
    fn prefers_shell_window_pid_when_multiple_explorer_trays_exist() {
        let candidates = [
            (0x100, 300, Some(r"C:\Windows\explorer.exe")),
            (0x200, 400, Some(r"C:\WINDOWS\Explorer.EXE")),
        ];
        assert_eq!(select_shell_tray(candidates, Some(400), 0, WIN_ROOT), CandidateOutcome::Valid(0x200));
        assert_eq!(select_shell_tray(candidates, Some(999), 0, WIN_ROOT), CandidateOutcome::Valid(0x100));
    }

    #[test]
    fn only_topbar_or_third_party_tray_returns_not_found() {
        let candidates = [
            (0x100, 200, Some(r"C:\Program Files\WinRust\topbar.exe")),
            (0x200, 201, Some(r"C:\Users\me\fake\explorer.exe")),
            (0x300, 202, Some(r"C:\Windows\SystemApps\ShellAppRuntime.exe")),
        ];
        assert_eq!(select_shell_tray(candidates, Some(200), 0, WIN_ROOT), CandidateOutcome::NotFound);
    }

    #[test]
    fn unverified_when_exe_cannot_be_queried_and_no_valid_explorer() {
        let candidates = [
            (0x100, 200, Some(r"C:\Program Files\WinRust\topbar.exe")),
            (0x200, 300, None),
        ];
        assert_eq!(select_shell_tray(candidates, Some(300), 0, WIN_ROOT), CandidateOutcome::Unverified);
        // pid == 0 is also unverified, never Valid.
        assert_eq!(select_shell_tray([(0x200, 0, Some(r"C:\Windows\explorer.exe"))], Some(0), 0, WIN_ROOT), CandidateOutcome::Unverified);
    }

    #[test]
    fn valid_explorer_wins_over_earlier_unverified_candidate() {
        let candidates = [
            (0x100, 200, None),
            (0x200, 300, Some(r"C:\Windows\explorer.exe")),
        ];
        assert_eq!(select_shell_tray(candidates, None, 0, WIN_ROOT), CandidateOutcome::Valid(0x200));
    }

    #[test]
    fn excluded_and_null_hwnds_are_ignored() {
        let candidates = [
            (0, 300, Some(r"C:\Windows\explorer.exe")),
            (0x100, 300, None),
            (0x200, 300, Some(r"C:\Windows\explorer.exe")),
        ];
        assert_eq!(select_shell_tray(candidates, Some(300), 0x100, WIN_ROOT), CandidateOutcome::Valid(0x200));
        assert_eq!(select_shell_tray([(0x100, 300, None)], Some(300), 0x100, WIN_ROOT), CandidateOutcome::NotFound);
    }

    #[test]
    fn enumeration_respects_defensive_cap() {
        let mut candidates: Vec<(usize, u32, Option<&str>)> = (1..=MAX_TRAY_WINDOWS)
            .map(|i| (i, i as u32, Some(r"C:\Program Files\WinRust\topbar.exe")))
            .collect();
        candidates.push((0x999, 999, Some(r"C:\Windows\explorer.exe")));
        assert_eq!(select_shell_tray(candidates, Some(999), 0, WIN_ROOT), CandidateOutcome::NotFound);
    }

    #[test]
    fn explorer_exe_path_matching_requires_windows_dir_without_basename_fallback() {
        assert!(is_explorer_exe(r"C:\Windows\explorer.exe", r"C:\Windows"));
        assert!(is_explorer_exe(r"c:\windows\EXPLORER.EXE", r"C:\Windows\"));
        assert!(!is_explorer_exe(r"C:\Temp\explorer.exe", r"C:\Windows"));
        assert!(!is_explorer_exe(r"C:\Windows\explorer.exe", ""));
        assert!(!is_explorer_exe("explorer.exe", r"C:\Windows"));
        assert!(!is_explorer_exe("topbar.exe", r"C:\Windows"));
    }

    #[test]
    fn secondary_tray_filter_keeps_only_same_pid_non_excluded_windows() {
        let candidates = [(0x10, 300), (0x20, 400), (0x30, 300), (0x40, 300), (0, 300)];
        assert_eq!(filter_secondary_trays(candidates, 300, 0x30), vec![0x10, 0x40]);
        assert!(filter_secondary_trays(candidates, 0, 0).is_empty());
    }
}
