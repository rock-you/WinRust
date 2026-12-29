//! Suppress the shell's visual duplicate only after we have presented an app card.
//! The notification stays in WinRT history. Never change ToastEnabled or quiet hours.
use crate::{Opt, ToastMode, opt, toast_mode_from_opt, wide};
use std::{cell::Cell, ptr::null_mut, sync::LazyLock, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

const CLASS: &str = "Windows.UI.Core.CoreWindow";

thread_local! {
    static HIDDEN: Cell<Option<(HWND, u32)>> = const { Cell::new(None) };
    static LAST_CARD: Cell<Option<Instant>> = const { Cell::new(None) };
}

// The shell reuses CoreWindow for other surfaces, including notification history.
// Match the shell's own translated name, independent of WinRust's UI language.
static TITLE: LazyLock<Option<Vec<u16>>> = LazyLock::new(|| {
    use windows::{Win32::UI::Shell::SHLoadIndirectString, core::PCWSTR};
    let root = winrust_common::launch::windows_dir();
    let source = wide(&format!(r"@{{{root}\SystemResources\Windows.UI.ShellCommon\Windows.UI.ShellCommon.pri?ms-resource://Windows.UI.ShellCommon/ActionCenter/AC_ToastCenter_Title}}"));
    let mut buf = [0; 256];
    unsafe { SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut buf, None).ok()?; }
    let n = buf.iter().position(|&c| c == 0)?;
    (n > 0).then(|| buf[..=n].to_vec())
});

fn shell_path(path: &str, root: &str) -> bool {
    path.eq_ignore_ascii_case(&format!(r"{root}\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe"))
}

unsafe fn banner() -> Option<(HWND, u32)> {
    let title = TITLE.as_ref()?;
    let hwnd = FindWindowExW(null_mut(), null_mut(), wide(CLASS).as_ptr(), title.as_ptr());
    if hwnd.is_null() { return None; }
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let path = winrust_common::proc::exe_path(pid)?;
    shell_path(&path, &winrust_common::launch::windows_dir()).then_some((hwnd, pid))
}

fn replace(mode: ToastMode, age: Option<Duration>) -> bool {
    mode == ToastMode::Always && age.is_some_and(|d| d < Duration::from_secs(1))
}

unsafe fn suppress(target: Option<HWND>) {
    if let Some((hwnd, pid)) = banner()
        && target.is_none_or(|w| w == hwnd) && IsWindowVisible(hwnd) != 0
        && ShowWindowAsync(hwnd, SW_HIDE) != 0 {
        HIDDEN.set(Some((hwnd, pid)));
    }
}

pub(super) unsafe fn presented() {
    if toast_mode_from_opt(opt(Opt::NoToasts)) == ToastMode::Always {
        LAST_CARD.set(Some(Instant::now()));
        suppress(None);
    }
}

// When WinRust renders first, catch a late shell banner via existing show/uncloak
// events without polling the desktop or installing a new hook.
pub(crate) unsafe fn on_show(w: HWND) {
    if replace(toast_mode_from_opt(opt(Opt::NoToasts)), LAST_CARD.get().map(|t| t.elapsed())) {
        let mut class = [0; 32];
        let n = GetClassNameW(w, class.as_mut_ptr(), class.len() as i32) as usize;
        if class[..n].iter().copied().eq(CLASS.encode_utf16()) { suppress(Some(w)); }
    }
}

pub(super) unsafe fn restore() {
    LAST_CARD.set(None);
    if let Some(saved) = HIDDEN.take() && banner() == Some(saved) && IsWindowVisible(saved.0) == 0 {
        ShowWindowAsync(saved.0, SW_SHOWNOACTIVATE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_always_with_a_recent_replacement() {
        for mode in [ToastMode::Auto, ToastMode::Off] {
            assert!(!replace(mode, Some(Duration::ZERO)));
        }
        assert!(!replace(ToastMode::Always, None));
        assert!(replace(ToastMode::Always, Some(Duration::from_millis(100))));
        assert!(!replace(ToastMode::Always, Some(Duration::from_secs(1))));
    }

    #[test]
    fn require_system_shell_host() {
        let path = r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe";
        assert!(shell_path(path, r"c:\windows"));
        assert!(!shell_path(path, r"D:\Windows"));
        assert!(!shell_path(r"C:\Temp\ShellExperienceHost.exe", r"C:\Windows"));
    }
}
