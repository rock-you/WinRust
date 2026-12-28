//! Shut down, restart, sleep, sign out. Used by the topbar (sleep) and the desktop's Alt+F4 box (rust-explorer).
use std::{
    io,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES},
    System::{Power::SetSuspendState, Threading::{GetCurrentProcess, OpenProcessToken}},
};

const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    ShutDown,
    Restart,
    Sleep,
    SignOut,
}

impl Action {
    /// What `shutdown.exe` is given; None: not its job (sleep).
    pub fn shutdown_args(self) -> Option<&'static [&'static str]> {
        self.shutdown_args_for(self == Action::ShutDown && fast_startup())
    }

    fn shutdown_args_for(self, hybrid: bool) -> Option<&'static [&'static str]> {
        match self {
            Action::ShutDown if hybrid => Some(&["/s", "/hybrid", "/t", "0"]),
            Action::ShutDown => Some(&["/s", "/t", "0"]),
            Action::Restart => Some(&["/r", "/t", "0"]),
            Action::SignOut => Some(&["/l"]),
            Action::Sleep => None,
        }
    }

    /// Does it. Sleep returns only after wake-up: call from a thread that may block.
    pub fn run(self) -> io::Result<()> {
        match self.shutdown_args() {
            Some(args) => shutdown_exe(args),
            None => {
                sleep_now();
                Ok(())
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ElevatedOutcome {
    Succeeded,
    Cancelled,
    Failed(i32),
}

fn should_retry_elevated(code: i32, is_elevated: bool) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_NOT_ALL_ASSIGNED, ERROR_PRIVILEGE_NOT_HELD};
    !is_elevated && matches!(code as u32, ERROR_ACCESS_DENIED | ERROR_NOT_ALL_ASSIGNED | ERROR_PRIVILEGE_NOT_HELD)
}

fn resolve_shutdown_error(initial_code: i32, is_elevated: bool, retry_elevated: impl FnOnce() -> ElevatedOutcome) -> Option<i32> {
    if !should_retry_elevated(initial_code, is_elevated) {
        return Some(initial_code);
    }
    match retry_elevated() {
        ElevatedOutcome::Succeeded | ElevatedOutcome::Cancelled => None,
        ElevatedOutcome::Failed(code) => Some(if code != 0 { code } else { initial_code }),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn format_args(args: &[&str]) -> String {
    args.iter()
        .map(|a| if a.is_empty() || a.chars().any(|c| c.is_whitespace() || c == '"') { crate::launch::quoted_arg(a) } else { (*a).to_string() })
        .collect::<Vec<_>>()
        .join(" ")
}

fn run_elevated(exe: &str, params: &str) -> ElevatedOutcome {
    use windows_sys::Win32::{
        Foundation::{ERROR_CANCELLED, GetLastError, WAIT_OBJECT_0},
        System::{
            Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
            Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        },
        UI::{
            Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_HIDE,
        },
    };
    let verb = wide("runas");
    let file = wide(exe);
    let params_w = (!params.is_empty()).then(|| wide(params));
    unsafe {
        let com_hr = CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.lpParameters = params_w.as_ref().map_or(null(), |p| p.as_ptr());
        sei.nShow = SW_HIDE;
        let outcome = if ShellExecuteExW(&mut sei) == 0 {
            let err = GetLastError();
            if err == ERROR_CANCELLED { ElevatedOutcome::Cancelled } else { ElevatedOutcome::Failed(err as i32) }
        } else if !sei.hProcess.is_null() {
            let waited = WaitForSingleObject(sei.hProcess, INFINITE) == WAIT_OBJECT_0;
            let mut exit_code: u32 = 0;
            let got = waited && GetExitCodeProcess(sei.hProcess, &mut exit_code) != 0;
            let err = (!got).then(|| GetLastError());
            CloseHandle(sei.hProcess);
            if let Some(err) = err {
                ElevatedOutcome::Failed(err as i32)
            } else if exit_code != 0 {
                ElevatedOutcome::Failed(exit_code as i32)
            } else {
                ElevatedOutcome::Succeeded
            }
        } else {
            ElevatedOutcome::Succeeded
        };
        if com_hr >= 0 {
            CoUninitialize();
        }
        outcome
    }
}

/// Runs `shutdown.exe` from System32. If an unelevated process is refused for missing shutdown rights, retries elevated
/// via `ShellExecuteExW("runas")` (UAC cancellation is intentionally silent). When Windows still refuses (another user
/// signed in, policy), shows the reason (#3656).
pub fn shutdown_exe(args: &[&str]) -> io::Result<()> {
    let exe = crate::launch::system_program("shutdown.exe");
    let params = format_args(args);
    let mut child = Command::new(&exe).args(args).creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW};
        // its exit code is the Win32 error, so Windows words it in the user's language
        let Some(code) = child.wait().ok().and_then(|s| s.code()).filter(|&c| c != 0) else { return };
        let Some(final_code) = resolve_shutdown_error(code, crate::launch::elevated(), || run_elevated(&exe, &params)) else { return };
        let text = wide(&io::Error::from_raw_os_error(final_code).to_string());
        unsafe { MessageBoxW(null_mut(), text.as_ptr(), wide("WinRust").as_ptr(), MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND) };
    });
    Ok(())
}

/// The kind of hibernation file there is; None = hibernation is off or the PC cannot do it.
fn hiber_file() -> Option<u8> {
    use windows_sys::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};
    let mut c: SYSTEM_POWER_CAPABILITIES = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetPwrCapabilities(&mut c) };
    (ok && c.SystemS4 && c.HiberFilePresent).then_some(c.HiberFileType)
}

/// Hibernation is switched on (`powercfg /h on`) and the PC can do it. Windows' own menus leave Hibernate out otherwise:
/// `shutdown /h` then fails without a word, and the menu item looked dead (#458). The same with a reduced file
/// (HIBERFILE_TYPE_REDUCED), which only holds the kernel session of Fast Startup.
pub fn can_hibernate() -> bool {
    hiber_file().is_some_and(|kind| kind != 1)
}

/// Fast Startup (hybrid shut down) is on in Windows: `HiberbootEnabled` is 1 and hibernation is available.
/// Windows' own Shut down keeps the kernel session then, and so does ours (#1038).
pub fn fast_startup() -> bool {
    hiber_file().is_some() && crate::reg::get_dword(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled") == Some(1)
}

/// Sleep (S3 / modern standby), never hibernate. SetSuspendState needs the shutdown privilege switched on in our token.
/// Not `rundll32 powrprof.dll,SetSuspendState`: rundll32 passes garbage arguments and the PC hibernates instead.
/// On a Modern Standby (S0 low power idle) PC SetSuspendState() itself hibernates when hibernation is on (Windows 8+
/// behaviour), so there the display is turned off instead: the system then enters Modern Standby, as Windows' Sleep does.
pub fn sleep_now() {
    use windows_sys::Win32::{
        System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES},
        UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND},
    };
    let mut caps: SYSTEM_POWER_CAPABILITIES = unsafe { std::mem::zeroed() };
    if unsafe { GetPwrCapabilities(&mut caps) } && caps.AoAc {
        unsafe { PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER as usize, 2) };
        return;
    }
    unsafe {
        let mut tok = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut tok) != 0 {
            let mut tp: TOKEN_PRIVILEGES = std::mem::zeroed();
            tp.PrivilegeCount = 1;
            tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            let name: Vec<u16> = "SeShutdownPrivilege".encode_utf16().chain([0]).collect();
            if LookupPrivilegeValueW(null(), name.as_ptr(), &mut tp.Privileges[0].Luid) != 0 {
                AdjustTokenPrivileges(tok, 0, &tp, 0, null_mut(), null_mut());
            }
            CloseHandle(tok);
        }
        SetSuspendState(false, false, false);
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, ElevatedOutcome, format_args, resolve_shutdown_error, should_retry_elevated};
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_NOT_ALL_ASSIGNED, ERROR_PRIVILEGE_NOT_HELD};

    #[test]
    fn each_action_asks_for_the_right_thing() {
        assert_eq!(Action::ShutDown.shutdown_args_for(false), Some(&["/s", "/t", "0"][..]));
        assert_eq!(Action::ShutDown.shutdown_args_for(true), Some(&["/s", "/hybrid", "/t", "0"][..]));
        assert_eq!(Action::Restart.shutdown_args_for(true), Some(&["/r", "/t", "0"][..]));
        assert_eq!(Action::Restart.shutdown_args_for(false), Some(&["/r", "/t", "0"][..]));
        assert_eq!(Action::SignOut.shutdown_args_for(false), Some(&["/l"][..]));
        assert_eq!(Action::Sleep.shutdown_args_for(false), None);
    }

    #[test]
    fn elevated_retry_only_runs_for_unelevated_privilege_failures() {
        const ERROR_SHUTDOWN_USERS_LOGGED_ON: i32 = 1191;
        for code in [ERROR_ACCESS_DENIED, ERROR_NOT_ALL_ASSIGNED, ERROR_PRIVILEGE_NOT_HELD] {
            assert!(should_retry_elevated(code as i32, false));
            assert!(!should_retry_elevated(code as i32, true));
        }
        assert!(!should_retry_elevated(ERROR_SHUTDOWN_USERS_LOGGED_ON, false));
        assert!(!should_retry_elevated(ERROR_SHUTDOWN_USERS_LOGGED_ON, true));
    }

    #[test]
    fn resolve_shutdown_error_handles_retry_outcomes() {
        const ERROR_SHUTDOWN_USERS_LOGGED_ON: i32 = 1191;
        let access_denied = ERROR_ACCESS_DENIED as i32;
        assert_eq!(resolve_shutdown_error(access_denied, false, || ElevatedOutcome::Succeeded), None);
        assert_eq!(resolve_shutdown_error(access_denied, false, || ElevatedOutcome::Cancelled), None);
        assert_eq!(resolve_shutdown_error(access_denied, false, || ElevatedOutcome::Failed(ERROR_SHUTDOWN_USERS_LOGGED_ON)), Some(ERROR_SHUTDOWN_USERS_LOGGED_ON));
        assert_eq!(resolve_shutdown_error(access_denied, false, || ElevatedOutcome::Failed(0)), Some(access_denied));
        assert_eq!(resolve_shutdown_error(access_denied, true, || panic!("already elevated")), Some(access_denied));
        assert_eq!(resolve_shutdown_error(ERROR_SHUTDOWN_USERS_LOGGED_ON, false, || panic!("non-privilege error")), Some(ERROR_SHUTDOWN_USERS_LOGGED_ON));
    }

    #[test]
    fn format_args_preserves_plain_switches_and_quotes_whitespace() {
        assert_eq!(format_args(&["/s", "/hybrid", "/t", "0"]), "/s /hybrid /t 0");
        assert_eq!(format_args(&["/r", "/t", "0"]), "/r /t 0");
        assert_eq!(format_args(&["/c", "two words", ""]), r#"/c "two words" """#);
        assert_eq!(format_args(&["/c", "line1\r\nline2"]), "/c \"line1\r\nline2\"");
    }
}
