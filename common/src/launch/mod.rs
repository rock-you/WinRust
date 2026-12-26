//! Starting things the way the shell does, without relying on Explorer being the shell.
//!
//! `explorer.exe <target>` is how WinRust hands most targets over: it starts paths, shortcuts, shell addresses and protocol
//! URIs (`ms-settings:`) with the desktop user's normal, unelevated token. A program is the exception — Explorer treats it
//! as a path to show, and when Explorer is not the shell (WinRust replaces it: see `rust-explorer`) the command only opens
//! a folder window and Windows never starts the program. That is why "Terminal" in the Win+X menu opened the file manager,
//! and why the installer's own "start it now" steps started nothing at all.
//!
//! [`program`] starts those the way Explorer would. From an elevated caller (the bar runs as admin, so does the installer)
//! the program gets the session's own token, borrowed from sihost.exe (or Explorer), so it can still ask UAC for more.
//! `runas /trustlevel:0x20000` made a "basic user" token out of the caller's admin one instead, and UAC cannot raise that:
//! an app opened from the bar that asked for admin rights got a copy without them, quietly (WinRust Disk relaunched
//! itself that way forever). Other callers keep `runas /trustlevel`; ShellExecuteW is the last resort.

mod as_user;
mod env;
mod job;
mod paths;
mod session;

pub use as_user::{as_user, user_profile};
pub use env::{system_modules, trust_env};
pub use paths::{downloads_dir, file_command_lines, is_program, program_data_dir, program_files_dir, program_files_x86_dir, system_program, system32_dir, syswow64_dir, windows_dir};

use paths::{PROGRAM_EXTS, cpl_target, exe_target, ext_of, line_params, quoted_arg, script_line, shortcut_line};
use std::{path::Path, process::Command};

/// CreateProcessW flag: no console window for the helper.
const NO_WINDOW: u32 = 0x0800_0000;

/// `std::env::args`, but a name with half a surrogate pair (NTFS allows it) does not end the program: that half becomes U+FFFD.
pub fn args() -> impl Iterator<Item = String> {
    std::env::args_os().map(|a| a.to_string_lossy().into_owned())
}

/// Splits a command string into `(exe, args)`, preserving unquoted paths containing spaces.
fn split_command(target: &str) -> (&str, &str) {
    let t = target.trim();
    if let Some(rest) = t.strip_prefix('"')
        && let Some(end) = rest.find('"')
    {
        return (&rest[..end], rest[end + 1..].trim());
    }
    if is_program(t) {
        return (t, "");
    }
    let low = t.to_ascii_lowercase();
    for ext in PROGRAM_EXTS {
        let pat = format!(".{ext}");
        let mut search_from = 0;
        while let Some(pos) = low[search_from..].find(&pat) {
            let idx = search_from + pos + pat.len();
            if idx == low.len() {
                return (t, "");
            }
            if t.as_bytes()[idx].is_ascii_whitespace() {
                return (t[..idx].trim(), t[idx..].trim());
            }
            search_from = idx;
        }
    }
    (t, "")
}

/// Starts a program (optionally with arguments) with the desktop user's normal token, without a UAC prompt: true when
/// something was started. `control.exe appwiz.cpl` finds the applet in System32 and hosts it the way the Run box does; a
/// bare `.cpl` file handed to ShellExecuteW has no "open" verb on Windows 11 (SE_ERR_NOASSOC, returns 31), so it is mapped
/// to `control.exe`.
pub fn program(target: &str) -> bool {
    let (exe, args) = split_command(target);
    program_args(exe, args)
}

/// Starts `exe` with optional `args` using the desktop user's normal token, without a UAC prompt.
/// Returns `true` when something was started.
pub fn program_args(exe: &str, args: &str) -> bool {
    use std::os::windows::process::{CommandExt};
    use std::process::Stdio;
    let exe = exe.trim().trim_matches('"');
    let args = args.trim();
    if exe.is_empty() {
        return false;
    }
    if ext_of(exe) == "cpl" {
        // keep the applet path as the argument: `control.exe "C:\\Windows\\System32\\appwiz.cpl"` works for a full path too
        let cpl = cpl_target(exe);
        let control = system_program("control.exe");
        if elevated() && as_session_user(&format!("\"{control}\" \"{cpl}\"")) {
            return true;
        }
        if shell_execute_args(&control, &cpl) {
            return true;
        }
    }
    // a bare program name is looked up in the Windows folders first: CreateProcessWithTokenW and runas need a real
    // file path (#1000)
    let exe = exe_target(exe);
    let cmdline = if args.is_empty() {
        format!("\"{exe}\"")
    } else {
        format!("\"{exe}\" {args}")
    };
    let ext = ext_of(&exe);
    if matches!(ext.as_str(), "exe" | "com" | "scr") {
        if elevated() && as_session_user(&cmdline) {
            return true;
        }
        // Task Manager asks an admin for elevation ("highestAvailable"): a limited token cannot start it, and runas
        // fails after it has started, so nothing happened without rtaskmgr-win32 (#1000)
        if args.is_empty() && Path::new(&exe).file_name().is_some_and(|n| n.eq_ignore_ascii_case("taskmgr.exe")) {
            return shell_execute_args(&exe, "");
        }
        if args.is_empty()
            && Command::new(system_program("runas"))
                .args(["/trustlevel:0x20000", exe.as_str()])
                .creation_flags(NO_WINDOW)
                .spawn()
                .is_ok()
        {
            return true;
        }
    }
    if matches!(ext.as_str(), "bat" | "cmd" | "msc") && elevated() {
        // never with the caller's admin rights: no ShellExecute fallback here
        let line = script_line(&exe_target("cmd.exe"), &exe, ext == "msc");
        return as_session_user(&line) || Command::new(system_program("runas")).args(["/trustlevel:0x20000", &line]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    if shell_execute_args(&exe, args) {
        return true;
    }
    if matches!(ext.as_str(), "exe" | "com" | "scr") {
        let mut cmd = Command::new(&exe);
        if !args.is_empty() {
            cmd.args(args.split_whitespace());
        }
        return cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok();
    }
    false
}

/// Starts an executable with arguments using the desktop user's normal token.
pub fn executable_args(exe: &Path, args: &[&str]) -> bool {
    use std::{os::windows::process::CommandExt, process::Stdio};
    if elevated() {
        let mut cmdline = quoted_arg(&exe.to_string_lossy());
        for arg in args {
            cmdline.push(' ');
            cmdline.push_str(&quoted_arg(arg));
        }
        return as_session_user(&cmdline)
            || Command::new(system_program("runas")).args(["/trustlevel:0x20000", &cmdline]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

/// Shift+click starts one instance, even with no files. A non-program shortcut goes to the shell as a shortcut,
/// never as the executable its icon may have come from. Neither path falls back to the elevated bar's own token.
pub fn new_instance(exe: &str, args: &str, shortcut: &str) -> bool {
    if !exe.is_empty() && start_line(&shortcut_line(exe, args), exe, args) {
        return true;
    }
    let explorer = system_program("explorer.exe");
    !shortcut.is_empty() && executable_args(Path::new(explorer.as_str()), &[shortcut])
}

/// Opens `files` with the program `exe` (and the `args` its shortcut passes), as a drop on its taskbar button does, using the
/// desktop user's normal token: from an elevated bar the app must not come up elevated with a file that was dragged in from
/// a normal window. True when something was started.
pub fn open_files_with(exe: &str, args: &str, files: &[String]) -> bool {
    let mut started = false;
    for line in file_command_lines(exe, args, files) {
        started |= start_line(&line, exe, &line_params(&line));
    }
    started
}

fn start_line(line: &str, exe: &str, params: &str) -> bool {
    use std::os::windows::process::CommandExt;
    if elevated() {
        // never the bar's own rights, and no ShellExecute fallback (it would start an app that wants admin silently elevated)
        return as_session_user(line) || Command::new(system_program("runas")).args(["/trustlevel:0x20000", line]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    // an app that asks for admin rights cannot be created with CreateProcessW; the shell starts it (and asks UAC)
    create_process(line) || shell_execute_args(exe, params)
}

/// CreateProcessW on a complete command line, with the caller's own token.
fn create_process(line: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW},
    };
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut cmd: Vec<u16> = line.encode_utf16().chain([0]).collect();
        let ok = CreateProcessW(std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), std::ptr::null(), &si, &mut pi) != 0;
        if ok {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        ok
    }
}

/// [`executable_args`] with the arguments as one command line, kept as written (a jump list task's own, such as
/// `--incognito` or `--profile-directory="Profile 1"`), again with the desktop user's normal token.
pub fn executable_cmdline(exe: &Path, args: &str) -> bool {
    use std::{os::windows::process::CommandExt, process::Stdio};
    if args.trim().is_empty() {
        return executable_args(exe, &[]);
    }
    if elevated() {
        let cmdline = format!("{} {args}", quoted_arg(&exe.to_string_lossy()));
        return as_session_user(&cmdline)
            || Command::new(system_program("runas")).args(["/trustlevel:0x20000", &cmdline]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    Command::new(exe).raw_arg(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

/// This process really has admin rights: the Administrators group is on. The "basic user" token says it is elevated too
/// (High integrity), but there the group is deny-only.
fn elevated() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// Starts `cmdline` with the token of the session's own shell host (sihost.exe, always there and never elevated; Explorer
/// when it is missing): the token a program started from the desktop gets. Needs an elevated caller (CreateProcessWithTokenW
/// wants SeImpersonatePrivilege). False when nothing was started.
fn as_session_user(cmdline: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{DuplicateTokenEx, SecurityImpersonation, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary},
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{CREATE_UNICODE_ENVIRONMENT, CreateProcessWithTokenW, OpenProcess, OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW},
        },
    };
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let mut mine = 0u32;
        ProcessIdToSessionId(std::process::id(), &mut mine);
        // the donors in this session, sihost first
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == -1 {
            return false;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut donors: Vec<(u8, u32)> = vec![];
        let mut more = Process32FirstW(snap, &mut pe) != 0;
        while more {
            let name = String::from_utf16_lossy(&pe.szExeFile[..pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
            let rank = match name.as_str() {
                "sihost.exe" => Some(0),
                "explorer.exe" => Some(1),
                _ => None,
            };
            let mut s = u32::MAX;
            if let Some(r) = rank
                && ProcessIdToSessionId(pe.th32ProcessID, &mut s) != 0
                && s == mine
            {
                donors.push((r, pe.th32ProcessID));
            }
            more = Process32NextW(snap, &mut pe) != 0;
        }
        CloseHandle(snap);
        donors.sort();
        let dir = std::env::var("USERPROFILE").map(|d| wide(&d)).unwrap_or_else(|_| vec![0]);
        for (_, pid) in donors {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                continue;
            }
            let (mut tok, mut prim): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
            let got = OpenProcessToken(p, TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &mut tok) != 0;
            CloseHandle(p);
            if !got {
                continue;
            }
            let dup = DuplicateTokenEx(tok, MAXIMUM_ALLOWED, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut prim) != 0;
            CloseHandle(tok);
            if !dup {
                continue;
            }
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut cmd = wide(cmdline);
            let ok = CreateProcessWithTokenW(prim, 0, std::ptr::null(), cmd.as_mut_ptr(), CREATE_UNICODE_ENVIRONMENT, std::ptr::null(), dir.as_ptr(), &si, &mut pi) != 0;
            CloseHandle(prim);
            if ok {
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
                return true;
            }
        }
        false
    }
}

/// The shell's own "open" association: the last resort, and the normal way for `.msc` / `.bat`.
fn shell_execute(target: &str) -> bool {
    shell_execute_args(target, "")
}

/// Open a URL with the shell's default handler, without cmd.exe parsing it.
/// Only `http`/`https` and `mailto` targets are accepted.
pub fn url(target: &str) -> bool {
    let t = target.trim();
    let ok = ["https://", "http://", "mailto:"].iter().any(|p| t.len() > p.len() && t.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)));
    ok && shell_execute(t)
}

/// `ShellExecuteW("open", file, args)`: true when the shell started it.
fn shell_execute_args(file: &str, args: &str) -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{UI::Shell::ShellExecuteW, UI::WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file_w, args_w) = (wide("open"), wide(file), wide(args));
    unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), file_w.as_ptr(), if args.is_empty() { null() } else { args_w.as_ptr() }, null(), SW_SHOWNORMAL) as isize > 32 }
}

#[cfg(test)]
mod tests {
    use super::{
        file_command_lines, is_program,
        paths::{cpl_target, exe_target, line_params, script_line, shortcut_line, system32_dir, system_program_with, windows_dir},
        split_command, system_program, url,
    };

    #[test]
    fn split_command_preserves_spaces_and_arguments() {
        assert_eq!(
            split_command(r#""C:\Program Files\rust-settings\rust-settings.exe" --productivity"#),
            (r"C:\Program Files\rust-settings\rust-settings.exe", "--productivity")
        );
        assert_eq!(
            split_command(r"C:\Program Files\topbar\topbar.exe"),
            (r"C:\Program Files\topbar\topbar.exe", "")
        );
        assert_eq!(
            split_command("topbar.exe --restore-workspace Work"),
            ("topbar.exe", "--restore-workspace Work")
        );
    }

    #[test]
    fn url_accepts_only_web_and_mail_targets() {
        assert!(!url("file:///C:/Windows/System32/cmd.exe"));
        assert!(!url("cmd.exe"));
        assert!(!url("https://"));
        assert!(!url(""));
        // a non-ASCII target must be refused, not panic on a byte slice
        assert!(!url("https\u{e9}x"));
    }

    #[test]
    fn new_instance_keeps_shortcut_arguments_without_an_empty_file() {
        let exe = r"C:\Program Files\App\App.exe";
        assert_eq!(shortcut_line(exe, ""), r#""C:\Program Files\App\App.exe""#);
        let args = r#"--profile-directory="Profile 1" --new-window"#;
        assert_eq!(shortcut_line(exe, args), r#""C:\Program Files\App\App.exe" --profile-directory="Profile 1" --new-window"#);
    }

    #[test]
    fn scripts_are_quoted_for_cmd() {
        assert_eq!(script_line("c.exe", r"C:\a b\x.bat", false), r#""c.exe" /d /s /c ""C:\a b\x.bat"""#);
        assert_eq!(script_line("c.exe", "x.msc", true), r#""c.exe" /d /c start "" "x.msc""#);
    }

    #[test]
    fn system_programs_come_from_windows_folders() {
        let f = |prog: &str| system_program_with(prog, || r"C:\Windows".into(), || r"C:\Windows\System32".into(), || r"C:\Program Files".into());
        assert_eq!(f("reg"), r"C:\Windows\System32\reg.exe");
        assert_eq!(f("sc.exe"), r"C:\Windows\System32\sc.exe");
        assert_eq!(f("taskkill"), r"C:\Windows\System32\taskkill.exe");
        // the shell is in the Windows folder, PowerShell 5.1 and 7 in their own ones
        assert_eq!(f("explorer.exe"), r"C:\Windows\explorer.exe");
        assert_eq!(f("powershell"), r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        assert_eq!(f("pwsh"), r"C:\Program Files\PowerShell\7\pwsh.exe");
        // a folder is only asked for when the name needs it
        let never = || -> String { panic!("not asked") };
        assert_eq!(system_program_with("reg", never, || r"C:\Win\Sys32".into(), never), r"C:\Win\Sys32\reg.exe");
        // anything that already carries a path is not rewritten
        for p in [r"C:\Tools\reg.exe", r"sub\reg.exe", "/usr/bin/reg"] {
            assert_eq!(f(p), p);
        }
        // the real folders come from Windows: the tools are found where it says
        assert!(std::path::Path::new(&system_program("reg")).is_file(), "{}", system_program("reg"));
        assert!(std::path::Path::new(&system_program("explorer.exe")).is_file());
        assert!(std::path::Path::new(&super::program_files_dir()).is_dir(), "{}", super::program_files_dir());
        assert!(std::path::Path::new(&super::program_data_dir()).is_dir(), "{}", super::program_data_dir());
    }

    #[test]
    fn programs_are_told_from_shell_targets() {
        for p in ["wt.exe", "taskmgr.exe", r"C:\Windows\System32\taskmgr.exe", "devmgmt.msc", "powercfg.cpl"] {
            assert!(is_program(p), "{p} is a program");
        }
        // these go through explorer.exe like before: it hands them to the shell without needing to be the shell
        for p in ["shell:MyComputerFolder", "ms-settings:", "https://example.com", r"C:\Users", "app.lnk", "regedit"] {
            assert!(!is_program(p), "{p} is not a program");
        }
    }

    #[test]
    fn bare_program_names_resolve_to_windows_folders() {
        let p = exe_target("taskmgr.exe");
        assert!(p.to_lowercase().ends_with(r"\system32\taskmgr.exe"), "{p}");
        let e = exe_target("explorer.exe");
        assert!(std::path::Path::new(&e).is_file(), "{e}");
        assert_eq!(std::path::Path::new(&e).parent().and_then(|p| p.to_str()).map(str::to_lowercase), Some(windows_dir().to_lowercase()), "{e}");
        assert_eq!(exe_target(r"C:\Windows\System32\taskmgr.exe"), r"C:\Windows\System32\taskmgr.exe");
        assert_eq!(exe_target("no-such-winrust-tool.exe"), "no-such-winrust-tool.exe");
    }

    #[test]
    fn cpl_targets_become_control_args() {
        // the Start list holds C:\Windows\System32\appwiz.cpl; the shell has no "open" verb for a raw .cpl, so it
        // must go to control.exe (see program()): a full path stays as it is, a bare name gets System32
        assert_eq!(cpl_target("appwiz.cpl").to_lowercase(), format!("{}\\appwiz.cpl", system32_dir()).to_lowercase());
        assert_eq!(cpl_target(r"C:\Windows\System32\appwiz.cpl"), r"C:\Windows\System32\appwiz.cpl");
        assert_eq!(cpl_target(r"D:\tools\test.cpl"), r"D:\tools\test.cpl");
    }

    #[test]
    fn dropped_files_follow_the_program_and_its_arguments() {
        let files = vec![r"C:\Users\me\a b.txt".to_string(), r"D:\x\".to_string()];
        let lines = file_command_lines(r"c:\app\app.exe", r#"--profile-directory="Profile 1""#, &files);
        assert_eq!(lines, vec![r#""c:\app\app.exe" --profile-directory="Profile 1" "C:\Users\me\a b.txt" "D:\x\\""#.to_string()]);
        assert_eq!(line_params(&lines[0]), r#"--profile-directory="Profile 1" "C:\Users\me\a b.txt" "D:\x\\""#);
    }

    #[test]
    fn no_files_no_command_line() {
        assert!(file_command_lines(r"c:\app\app.exe", "", &[]).is_empty());
    }

    #[test]
    fn a_long_drop_is_split_below_the_limit_and_loses_no_file() {
        let files: Vec<String> = (0..2000).map(|i| format!(r"C:\some\folder\with\a\long\path\file number {i}.txt")).collect();
        let lines = file_command_lines(r"c:\app\app.exe", "", &files);
        assert!(lines.len() > 1, "2000 files cannot fit one command line");
        assert!(lines.iter().all(|l| l.encode_utf16().count() <= 32_000));
        let count: usize = lines.iter().map(|l| l.matches("file number").count()).sum();
        assert_eq!(count, files.len());
    }

    #[test]
    fn one_huge_file_name_is_not_split() {
        let file = format!(r"C:\{}.txt", "x".repeat(33_000));
        let lines = file_command_lines(r"c:\app\app.exe", "", &[file, "second.txt".to_string()]);
        assert_eq!(lines.len(), 2, "each of the two goes on its own line");
    }
}
