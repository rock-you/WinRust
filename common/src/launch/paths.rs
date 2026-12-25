use std::path::Path;

/// The extensions Explorer, not being the shell, opens as a folder instead of starting the program.
pub(super) const PROGRAM_EXTS: [&str; 7] = ["exe", "com", "scr", "bat", "cmd", "msc", "cpl"];

pub(super) fn ext_of(target: &str) -> String {
    match target.trim().trim_matches('"').rsplit_once('.') {
        Some((_, ext)) => ext.trim().to_ascii_lowercase(),
        None => String::new(),
    }
}

/// True for the targets [`program`] has to start itself: `wt.exe`, `taskmgr.exe`, `devmgmt.msc`, `powercfg.cpl`, a `.bat`.
pub fn is_program(target: &str) -> bool {
    let t = target.trim().trim_matches('"');
    if t.is_empty() || is_uri(t) {
        return false;
    }
    PROGRAM_EXTS.contains(&ext_of(t).as_str())
}

/// A protocol URI or a shell address: the shell's, even when its host name ends in `.com` like an exe would.
fn is_uri(t: &str) -> bool {
    if t.contains("://") || t.starts_with("::") {
        return true;
    }
    match t.find(':') {
        Some(i) if (1..8).contains(&i) && !(i == 1 && (t[i + 1..].starts_with('\\') || t[i + 1..].starts_with('/'))) => {
            t[..i].chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        }
        _ => false,
    }
}

/// The applet path given to `control.exe`: a full path stays as it is, a bare name gets System32.
pub(super) fn cpl_target(target: &str) -> String {
    if target.contains(['\\', '/', ':']) {
        target.to_string()
    } else {
        format!("{}\\{}", system32_dir(), target)
    }
}

/// A bare program name resolves to System32 when it exists there (`taskmgr.exe` from the Win+X menu):
/// CreateProcessWithTokenW and runas need a real file path (#1000).
pub(super) fn exe_target(target: &str) -> String {
    if target.contains(['\\', '/', ':']) {
        return target.to_string();
    }
    let full = system_program(target);
    if Path::new(&full).is_file() { full } else { target.to_string() }
}

/// The Windows folder as Windows itself reports it: the environment of an elevated process comes from whoever
/// started it, so %SystemRoot% / %ProgramFiles% cannot be trusted to name the system folders.
pub(super) fn windows_dir() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() { return r"C:\Windows".into(); }
    String::from_utf16_lossy(&buf[..n])
}

pub(super) fn system32_dir() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() { return format!(r"{}\System32", windows_dir()); }
    String::from_utf16_lossy(&buf[..n])
}

pub fn program_files_dir() -> String {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath}};
    let mut p: *mut u16 = std::ptr::null_mut();
    if unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, std::ptr::null_mut(), &mut p) } != 0 || p.is_null() {
        return r"C:\Program Files".into();
    }
    let n = unsafe { (0..).take_while(|&i| *p.add(i) != 0).count() };
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) });
    unsafe { CoTaskMemFree(p as *mut _) };
    s
}

/// `%ProgramData%` as Windows reports it, not as the launcher environment says.
pub fn program_data_dir() -> String {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath}};
    let mut p: *mut u16 = std::ptr::null_mut();
    if unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, 0, std::ptr::null_mut(), &mut p) } != 0 || p.is_null() {
        return r"C:\ProgramData".into();
    }
    let n = unsafe { (0..).take_while(|&i| *p.add(i) != 0).count() };
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) });
    unsafe { CoTaskMemFree(p as *mut _) };
    s
}

/// The full path of a Windows tool for a caller that may run elevated: CreateProcess searches the caller's own
/// folder first, so a `reg.exe` dropped next to the installer or the bar would run instead of the real one.
/// A name that already carries a path is left alone.
pub fn system_program(prog: &str) -> String {
    system_program_with(prog, windows_dir, system32_dir, program_files_dir)
}

/// The folders are passed in (and only asked for when a name needs them) so the rule can be tested without Windows.
pub(super) fn system_program_with(prog: &str, windows: impl FnOnce() -> String, system32: impl FnOnce() -> String, programs: impl FnOnce() -> String) -> String {
    if prog.contains(['\\', '/', ':']) {
        return prog.to_string();
    }
    let name = if Path::new(prog).extension().is_some() { prog.to_string() } else { format!("{prog}.exe") };
    if name.eq_ignore_ascii_case("explorer.exe") {
        // the shell itself sits in the Windows folder, not in System32
        format!(r"{}\explorer.exe", windows())
    } else if name.eq_ignore_ascii_case("powershell.exe") {
        format!(r"{}\WindowsPowerShell\v1.0\powershell.exe", system32())
    } else if name.eq_ignore_ascii_case("pwsh.exe") {
        // PowerShell 7 has its own folder; there is no System32 copy
        format!(r"{}\PowerShell\7\pwsh.exe", programs())
    } else {
        format!(r"{}\{name}", system32())
    }
}

/// cmd.exe runs a batch file; a console file goes through `start`, the shell, which asks UAC for mmc as usual.
pub(super) fn script_line(cmd: &str, file: &str, console_file: bool) -> String {
    if console_file { format!("\"{cmd}\" /d /c start \"\" \"{file}\"") } else { format!("\"{cmd}\" /d /s /c \"\"{file}\"\"") }
}

/// The longest command line CreateProcess takes is 32767 UTF-16 units with its closing NUL; this leaves room.
const MAX_CMDLINE: usize = 32_000;

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Keep the shortcut's arguments intact, including profiles and quoted paths.
pub(super) fn shortcut_line(exe: &str, args: &str) -> String {
    let mut line = quoted_arg(exe);
    if !args.trim().is_empty() {
        line.push(' ');
        line.push_str(args.trim());
    }
    line
}

/// The command lines that start `exe` with `args` (what its shortcut passes, as the shortcut has it) on each of `files`,
/// the way Windows opens what is dropped on a program's button. A long drop is split into several lines so none goes over
/// the limit; one file is never split. No files, no line.
pub fn file_command_lines(exe: &str, args: &str, files: &[String]) -> Vec<String> {
    let head = shortcut_line(exe, args);
    let mut lines = Vec::new();
    let (mut line, mut n) = (head.clone(), 0);
    for file in files {
        let q = quoted_arg(file);
        if n > 0 && units(&line) + 1 + units(&q) > MAX_CMDLINE {
            lines.push(std::mem::replace(&mut line, head.clone()));
            n = 0;
        }
        line.push(' ');
        line.push_str(&q);
        n += 1;
    }
    if n > 0 {
        lines.push(line);
    }
    lines
}

/// What follows the program in a command line made by `file_command_lines`.
pub(super) fn line_params(line: &str) -> String {
    // the head is `"exe"` plus the shortcut's arguments; the parameters for ShellExecute are everything after the exe
    line.strip_prefix('"').and_then(|r| r.find('"').map(|i| r[i + 1..].trim().to_string())).unwrap_or_default()
}

/// Windows doubles backslashes before a literal quote or the closing quote of an argument.
pub(super) fn quoted_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        out.extend(std::iter::repeat_n('\\', if c == '"' { 2 * slashes + 1 } else { slashes }));
        out.push(c);
        slashes = 0;
    }
    out.extend(std::iter::repeat_n('\\', 2 * slashes));
    out.push('"');
    out
}
