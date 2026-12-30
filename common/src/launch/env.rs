//! The environment of a program that runs with administrator rights.
use super::paths::{known_folder, program_data_dir, program_files_dir, system32_dir, windows_dir};

/// Variables that make .NET (and so PowerShell) load somebody's DLL into every process.
fn loads_code(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["COR_", "CORECLR_", "COMPLUS_"].iter().any(|p| n.starts_with(p)) || matches!(n.as_str(), "DOTNET_STARTUP_HOOKS" | "DOTNET_ADDITIONAL_DEPS")
}

/// `PSModulePath` for a PowerShell that an elevated program runs for itself: without the user's own modules, which come first by
/// default and may be named like Windows' (`Appx`). Not for a shell that is opened for the user.
/// System32 goes first, not last as in Windows' own value: PowerShell takes that value for "not set" and puts the user's folder back.
pub fn system_modules() -> String {
    format!(r"{}\WindowsPowerShell\v1.0\Modules;{}\WindowsPowerShell\Modules", system32_dir(), program_files_dir())
}

/// Call it first in `main` of every program that runs elevated. The user's own variables (`HKCU\Environment`, writable without
/// any rights) take the place of the system's in the bar and the task manager too, which a task starts elevated without a UAC
/// prompt: `%SystemRoot%\System32\x.exe` would then be anybody's. This puts back what Windows says, for this process and for those
/// it starts itself. Without administrator rights nothing changes. `launch::program` gives apps the
/// user's own environment, so they lose nothing.
pub fn trust_env() {
    if super::elevated() {
        reset();
    }
}

fn reset() {
    let (win, sys, pf) = (windows_dir(), system32_dir(), program_files_dir());
    let common = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramFilesCommon, &format!(r"{pf}\Common Files"));
    let data = program_data_dir();
    let bad: Vec<_> = std::env::vars_os().map(|(k, _)| k).filter(|k| loads_code(&k.to_string_lossy())).collect();
    // SAFETY: called before the program starts any thread
    unsafe {
        bad.iter().for_each(|k| std::env::remove_var(k));
        std::env::remove_var("WINRUST_SID"); // prevent an inherited unelevated SID from steering elevated HKCU/task writes
        for (k, v) in [
            ("SystemDrive", win.get(..2).unwrap_or("C:")), ("SystemRoot", &win), ("windir", &win), ("ComSpec", &format!(r"{sys}\cmd.exe")),
            ("ProgramFiles", &pf), ("ProgramW6432", &pf), ("CommonProgramFiles", &common), ("CommonProgramW6432", &common),
            ("ProgramData", &data), ("ALLUSERSPROFILE", &data),
        ] {
            std::env::set_var(k, v);
        }
    }
}

/// For the window procedure of a program that starts others: Windows says with `WM_SETTINGCHANGE` that somebody changed the
/// variables (`PATH`), and Explorer takes them for what it starts from then on. So does this (#4495).
/// Not with administrator rights: `trust_env` keeps the user's variables out there, and apps get a fresh environment anyway.
///
/// # Safety
/// `lp` is the one the message came with.
pub unsafe fn refresh_env(msg: u32, lp: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE;
    if msg == WM_SETTINGCHANGE && lp != 0 && unsafe { is_text(lp as *const u16, "Environment") } && !super::elevated() {
        take_fresh();
    }
}

/// Reads no further than the first difference, so never past the end of `s`.
unsafe fn is_text(s: *const u16, text: &str) -> bool {
    text.encode_utf16().chain([0]).enumerate().all(|(i, c)| unsafe { *s.add(i) } == c)
}

// shortcut: a variable that was deleted stays until the program restarts, keep the last block to compare if that matters
fn take_fresh() {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{TOKEN_DUPLICATE, TOKEN_QUERY},
        System::{
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut token) == 0 {
            return;
        }
        let mut block = std::ptr::null_mut();
        if CreateEnvironmentBlock(&mut block, token, 0) != 0 {
            let mut at = block as *const u16;
            while *at != 0 {
                let line = std::slice::from_raw_parts(at, (0..).take_while(|&i| *at.add(i) != 0).count());
                if let Some((name, value)) = variable(line) {
                    std::env::set_var(name, value);
                }
                at = at.add(line.len() + 1);
            }
            DestroyEnvironmentBlock(block);
        }
        CloseHandle(token);
    }
}

/// `NAME=value`. The hidden `=C:=C:\folder` of a console is not a variable.
fn variable(line: &[u16]) -> Option<(std::ffi::OsString, std::ffi::OsString)> {
    use std::os::windows::ffi::OsStringExt;
    let eq = line.iter().position(|&c| c == b'=' as u16).filter(|&i| i > 0)?;
    Some((OsStringExt::from_wide(&line[..eq]), OsStringExt::from_wide(&line[eq + 1..])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_variables_that_load_code_go() {
        for bad in ["COR_PROFILER", "cor_enable_profiling", "CORECLR_PROFILER_PATH", "COMPlus_Version", "DOTNET_STARTUP_HOOKS"] {
            assert!(loads_code(bad), "{bad}");
        }
        for fine in ["CORPUS", "DOTNET_ROOT", "PATH", "HTTPS_PROXY"] {
            assert!(!loads_code(fine), "{fine}");
        }
    }

    #[test]
    fn a_line_of_the_block_is_split_at_the_first_equals_sign() {
        let split = |s: &str| variable(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(split("A=b=c"), Some(("A".into(), "b=c".into())));
        assert_eq!(split("EMPTY="), Some(("EMPTY".into(), "".into())));
        assert_eq!(split(r"=C:=C:\x"), None);
        assert_eq!(split("nothing"), None);
    }

    #[test]
    fn only_the_whole_word_means_the_variables() {
        let is = |s: &str| unsafe { is_text(s.encode_utf16().chain([0]).collect::<Vec<_>>().as_ptr(), "Environment") };
        assert!(is("Environment"));
        for other in ["", "Env", "EnvironmentX", "Policy"] {
            assert!(!is(other), "{other}");
        }
    }

    #[test]
    fn a_changed_path_is_taken_and_our_own_variables_stay() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "launch::env::tests::take_fresh_child"])
            .env("PATH", r"C:\old")
            .env("WINRUST_TEST_OWN", "1")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "run by a_changed_path_is_taken_and_our_own_variables_stay"]
    fn take_fresh_child() {
        take_fresh();
        let path = std::env::var("PATH").unwrap().to_lowercase();
        assert!(path != r"c:\old" && path.contains("system32"), "{path}");
        assert_eq!(std::env::var("WINRUST_TEST_OWN").unwrap(), "1");
    }

    #[test]
    fn a_users_variables_do_not_move_the_system_folders() {
        // in a child: other tests read the environment at the same time
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "launch::env::tests::trust_env_child"])
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "run by a_users_variables_do_not_move_the_system_folders"]
    fn trust_env_child() {
        const MOVED: [&str; 6] = ["SystemRoot", "windir", "ComSpec", "ProgramFiles", "CommonProgramFiles", "ProgramData"];
        unsafe {
            MOVED.iter().for_each(|k| std::env::set_var(k, r"C:\Users\Public\evil"));
            std::env::set_var("COR_PROFILER_PATH", r"C:\Users\Public\evil.dll");
        }
        reset();
        for k in MOVED {
            let v = std::env::var(k).unwrap();
            assert!(!v.to_lowercase().contains("evil"), "{k}={v}");
            assert!(std::path::Path::new(&v).exists(), "{k}={v}");
        }
        assert!(std::env::var_os("COR_PROFILER_PATH").is_none());
        let out = std::process::Command::new(super::super::system_program("powershell"))
            .args(["-NoProfile", "-NonInteractive", "-Command", "$env:PSModulePath"])
            .env("PSModulePath", system_modules())
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&out.stdout).to_lowercase().contains(r"\users\"), "PowerShell must not look for modules in the profile");
    }
}
