//! Elevated launch planning, `.lnk` metadata reading, and `cmd.exe` batch quoting for `rust-explorer`.

use crate::*;

const LINK_PATH_BUF: usize = 1024;
const LINK_ARGS_BUF: usize = 2048;

/// True when `path` is a Windows batch script (`.bat` or `.cmd`, ASCII case-insensitive).
pub(crate) fn is_batch_script(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

/// Quotes a literal filesystem path for `cmd.exe` with `/V:OFF`: filenames cannot contain `"`,
/// so `%` is escaped outside quotes as `"^%"` to prevent environment variable expansion.
pub(crate) fn cmd_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('%', "\"^%\""))
}

/// Strips `\\?\` / `\\?\UNC\` verbatim prefixes from drive and UNC paths before handing them to
/// `ShellExecuteExW` or `cmd.exe` (which reject verbatim paths), while preserving device/volume GUID paths.
pub(crate) fn normalize_shell_path(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    const VERBATIM: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    if !units.starts_with(&VERBATIM) {
        return path.to_path_buf();
    }
    let rest = &units[4..];
    let eq_ascii = |u: u16, b: u8| u <= 0x7F && (u as u8).eq_ignore_ascii_case(&b);
    if rest.len() >= 4
        && eq_ascii(rest[0], b'u')
        && eq_ascii(rest[1], b'n')
        && eq_ascii(rest[2], b'c')
        && rest[3] == b'\\' as u16
    {
        let mut unc = Vec::with_capacity(rest.len() - 2);
        unc.push(b'\\' as u16);
        unc.push(b'\\' as u16);
        unc.extend_from_slice(&rest[4..]);
        return PathBuf::from(std::ffi::OsString::from_wide(&unc));
    }
    if rest.len() >= 2 && rest[0] <= 0x7F && (rest[0] as u8).is_ascii_alphabetic() && rest[1] == b':' as u16 {
        return PathBuf::from(std::ffi::OsString::from_wide(rest));
    }
    path.to_path_buf()
}

/// Metadata read from a `.lnk` shortcut without resolving dead links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkLaunchInfo {
    pub(crate) target: PathBuf,
    pub(crate) working_dir: Option<PathBuf>,
    pub(crate) args: Option<String>,
}

fn expand_env_str(s: &str) -> String {
    if !s.contains('%') { return s.to_string(); }
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let src = w(s);
    let n = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), ptr::null_mut(), 0) };
    if n == 0 { return s.to_string(); }
    let mut buf = vec![0u16; n as usize];
    let used = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), n) };
    if used == 0 || used > n { return s.to_string(); }
    String::from_utf16_lossy(&buf[..(used as usize).saturating_sub(1)])
}

/// Reads target path, working directory, and arguments from a `.lnk` shortcut via `IShellLinkW`.
/// Returns `None` for non-`.lnk` files or unreadable/empty targets; drops silently truncated fields.
pub(crate) fn read_link_info(lnk: &Path) -> Option<LinkLaunchInfo> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
            UI::Shell::{IShellLinkW, ShellLink},
        },
    };
    if !super::is_lnk(lnk) { return None; }
    let norm = normalize_shell_path(lnk);
    let lnk_wide: Vec<u16> = norm.as_os_str().encode_wide().chain(Some(0)).collect();
    let read_wide = |buf: &[u16]| -> Option<String> {
        let n = buf.iter().position(|&c| c == 0)?;
        if n + 1 >= buf.len() { return None; } // reject silent buffer truncation
        Some(String::from_utf16_lossy(&buf[..n]))
    };
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(PCWSTR(lnk_wide.as_ptr()), STGM_READ).ok()?;

        let mut target_buf = [0u16; LINK_PATH_BUF];
        link.GetPath(&mut target_buf, ptr::null_mut(), 0).ok()?;
        let target_str = read_wide(&target_buf)?;
        if target_str.is_empty() { return None; }
        let target = PathBuf::from(target_str);

        let mut dir_buf = [0u16; LINK_PATH_BUF];
        let working_dir = link.GetWorkingDirectory(&mut dir_buf).ok()
            .and_then(|_| read_wide(&dir_buf))
            .map(|s| expand_env_str(s.trim()))
            .filter(|s| !s.is_empty())
            .map(|s| resolve_link_working_dir(&target, Path::new(&s)));

        let mut args_buf = [0u16; LINK_ARGS_BUF];
        let args = link.GetArguments(&mut args_buf).ok()
            .and_then(|_| read_wide(&args_buf))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        Some(LinkLaunchInfo { target, working_dir, args })
    }
}

fn resolve_link_working_dir(target: &Path, working_dir: &Path) -> PathBuf {
    if working_dir.is_absolute() {
        working_dir.to_path_buf()
    } else if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        parent.join(working_dir)
    } else {
        working_dir.to_path_buf()
    }
}

/// Resolved elevated `ShellExecuteExW(lpVerb = "runas")` launch parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdminLaunchPlan {
    pub(crate) file: PathBuf,
    pub(crate) params: Option<String>,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) invoke_id_list: bool,
}

fn has_unsafe_cmd_path_chars(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '"' | '\r' | '\n' | '\0'))
}

fn has_unsafe_cmd_param_chars(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '\r' | '\n' | '\0'))
}

fn is_unc_path(path: &Path) -> bool {
    path.to_string_lossy().starts_with(r"\\")
}

/// Builds `cmd.exe /V:OFF /S /C` arguments that `pushd` into `cwd` (handling UAC's forced
/// `System32` directory and UNC shares) before running `script` with optional `params`.
/// Returns `None` if any path or parameter contains unsafe control characters or embedded quotes.
pub(crate) fn batch_cmd_args(script: &Path, cwd: Option<&Path>, params: Option<&str>) -> Option<String> {
    let script_s = script.to_string_lossy();
    if has_unsafe_cmd_path_chars(&script_s) { return None; }
    let trimmed_params = params.map(str::trim).filter(|s| !s.is_empty());
    if trimmed_params.is_some_and(has_unsafe_cmd_param_chars) { return None; }

    let mut run = cmd_quote(&script_s);
    if let Some(p) = trimmed_params {
        run.push(' ');
        run.push_str(p);
    }

    match cwd.filter(|d| !d.as_os_str().is_empty()) {
        Some(dir) => {
            let dir_s = dir.to_string_lossy();
            if has_unsafe_cmd_path_chars(&dir_s) { return None; }
            if is_unc_path(dir) {
                // UNC shares map a temporary drive letter via pushd: release it with popd after call returns.
                Some(format!("/V:OFF /S /C \"pushd {} && (call {run} & popd)\"", cmd_quote(&dir_s)))
            } else {
                // Local/mapped drives: avoid `call` double-expansion of `%` and still run if pushd fails under UAC.
                Some(format!("/V:OFF /S /C \"pushd {} & {run}\"", cmd_quote(&dir_s)))
            }
        }
        None => Some(format!("/V:OFF /S /C \"{run}\"")),
    }
}

fn non_empty_path(path: Option<&Path>) -> Option<PathBuf> {
    path.filter(|d| !d.as_os_str().is_empty()).map(normalize_shell_path)
}

fn join_params(first: Option<&str>, second: Option<&str>) -> Option<String> {
    let a = first.map(str::trim).filter(|s| !s.is_empty());
    let b = second.map(str::trim).filter(|s| !s.is_empty());
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (Some(a), None) => Some(a.to_string()),
        (None, Some(b)) => Some(b.to_string()),
        (None, None) => None,
    }
}

/// Pure launch planner for elevated execution (`run_admin` / `run_admin_in`).
/// Elevated `System32\cmd.exe` ignores `lpDirectory` under UAC and starts in `System32`,
/// so `.bat`/`.cmd` scripts (directly or via `.lnk`) go through `cmd.exe` with explicit `pushd`.
pub(crate) fn plan_admin_launch(
    path: &Path,
    params: Option<&str>,
    cwd: Option<&Path>,
    link_info: Option<&LinkLaunchInfo>,
    cmd_exe: &Path,
) -> AdminLaunchPlan {
    let norm_path = normalize_shell_path(path);
    let norm_cwd = non_empty_path(cwd);

    if super::is_lnk(&norm_path) {
        if let Some(info) = link_info {
            let norm_target = normalize_shell_path(&info.target);
            if is_batch_script(&norm_target) {
                let effective_cwd = non_empty_path(info.working_dir.as_deref())
                    .or_else(|| non_empty_path(norm_target.parent()))
                    .or_else(|| norm_cwd.clone());
                let effective_params = join_params(info.args.as_deref(), params);
                if let Some(cmd_args) = batch_cmd_args(&norm_target, effective_cwd.as_deref(), effective_params.as_deref()) {
                    return AdminLaunchPlan {
                        file: cmd_exe.to_path_buf(),
                        params: Some(cmd_args),
                        cwd: effective_cwd,
                        invoke_id_list: false,
                    };
                }
            }
        }
        let direct_params = join_params(params, None);
        return AdminLaunchPlan {
            file: norm_path,
            // SEE_MASK_INVOKEIDLIST resolves shell-link context verbs, but only when no explicit params are passed.
            invoke_id_list: direct_params.is_none(),
            params: direct_params,
            cwd: norm_cwd,
        };
    }

    if is_batch_script(&norm_path) {
        let effective_cwd = norm_cwd.clone().or_else(|| non_empty_path(norm_path.parent()));
        if let Some(cmd_args) = batch_cmd_args(&norm_path, effective_cwd.as_deref(), params) {
            return AdminLaunchPlan {
                file: cmd_exe.to_path_buf(),
                params: Some(cmd_args),
                cwd: effective_cwd,
                invoke_id_list: false,
            };
        }
    }

    AdminLaunchPlan {
        file: norm_path,
        params: join_params(params, None),
        cwd: norm_cwd,
        invoke_id_list: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_shell_path_strips_drive_and_unc_verbatim_prefixes_only() {
        assert_eq!(normalize_shell_path(Path::new(r"\\?\C:\Tools\run.bat")), PathBuf::from(r"C:\Tools\run.bat"));
        assert_eq!(normalize_shell_path(Path::new(r"\\?\UNC\nas\share\run.cmd")), PathBuf::from(r"\\nas\share\run.cmd"));
        assert_eq!(normalize_shell_path(Path::new(r"\\?\unc\nas\share")), PathBuf::from(r"\\nas\share"));
        assert_eq!(normalize_shell_path(Path::new(r"\\?\Volume{1234}\")), PathBuf::from(r"\\?\Volume{1234}\"));
        assert_eq!(normalize_shell_path(Path::new(r"\\?\usb#vid_1234")), PathBuf::from(r"\\?\usb#vid_1234"));
        assert_eq!(normalize_shell_path(Path::new(r"D:\Normal\script.bat")), PathBuf::from(r"D:\Normal\script.bat"));
    }

    #[test]
    fn batch_cmd_args_handles_local_unc_percent_and_rejects_unsafe_chars() {
        let script = Path::new(r"C:\100% Tools & More\run (1).bat");
        let dir = Path::new(r"C:\100% Tools & More");
        assert_eq!(
            batch_cmd_args(script, Some(dir), None).as_deref(),
            Some(r#"/V:OFF /S /C "pushd "C:\100"^%" Tools & More" & "C:\100"^%" Tools & More\run (1).bat"""#),
        );
        assert_eq!(
            batch_cmd_args(script, Some(dir), Some(r#""D:\a.txt" "D:\b.txt""#)).as_deref(),
            Some(r#"/V:OFF /S /C "pushd "C:\100"^%" Tools & More" & "C:\100"^%" Tools & More\run (1).bat" "D:\a.txt" "D:\b.txt"""#),
        );
        assert_eq!(
            batch_cmd_args(Path::new(r"\\nas\share\install.cmd"), Some(Path::new(r"\\nas\share")), None).as_deref(),
            Some(r#"/V:OFF /S /C "pushd "\\nas\share" && (call "\\nas\share\install.cmd" & popd)""#),
        );
        assert_eq!(
            batch_cmd_args(Path::new("run.bat"), None, Some("--fast")).as_deref(),
            Some(r#"/V:OFF /S /C ""run.bat" --fast""#),
        );
        assert_eq!(batch_cmd_args(Path::new("bad\"quote.bat"), Some(dir), None), None);
        assert_eq!(batch_cmd_args(script, Some(Path::new("C:\\bad\ndir")), None), None);
        assert_eq!(batch_cmd_args(script, Some(dir), Some("ok\r\necho pwned")), None);
    }

    #[test]
    fn resolve_link_working_dir_handles_relative_and_absolute_paths() {
        let target = Path::new(r"D:\Scripts\run.bat");
        assert_eq!(resolve_link_working_dir(target, Path::new(r"C:\Custom")), PathBuf::from(r"C:\Custom"));
        assert_eq!(resolve_link_working_dir(target, Path::new("sub")), PathBuf::from(r"D:\Scripts\sub"));
    }

    #[test]
    fn plan_admin_launch_routes_batch_and_batch_shortcuts_through_cmd_with_pushd() {
        let cmd_exe = Path::new(r"C:\Windows\System32\cmd.exe");

        let bat = plan_admin_launch(
            Path::new(r"\\?\D:\Apps\setup.BAT"),
            Some("--silent"),
            Some(Path::new(r"\\?\D:\Apps")),
            None,
            cmd_exe,
        );
        assert_eq!(bat.file, cmd_exe);
        assert_eq!(bat.cwd, Some(PathBuf::from(r"D:\Apps")));
        assert!(!bat.invoke_id_list);
        assert_eq!(
            bat.params.as_deref(),
            Some(r#"/V:OFF /S /C "pushd "D:\Apps" & "D:\Apps\setup.BAT" --silent""#),
        );

        let lnk_info = LinkLaunchInfo {
            target: PathBuf::from(r"D:\Scripts\deploy.cmd"),
            working_dir: Some(PathBuf::from(r"D:\WorkDir")),
            args: Some("/v".into()),
        };
        let bat_lnk = plan_admin_launch(
            Path::new(r"C:\Users\me\Desktop\Deploy.lnk"),
            Some(r#""D:\pkg.zip""#),
            Some(Path::new(r"C:\Users\me\Desktop")),
            Some(&lnk_info),
            cmd_exe,
        );
        assert_eq!(bat_lnk.file, cmd_exe);
        assert_eq!(bat_lnk.cwd, Some(PathBuf::from(r"D:\WorkDir")));
        assert!(!bat_lnk.invoke_id_list);
        assert_eq!(
            bat_lnk.params.as_deref(),
            Some(r#"/V:OFF /S /C "pushd "D:\WorkDir" & "D:\Scripts\deploy.cmd" /v "D:\pkg.zip"""#),
        );

        // .lnk targeting .exe stays direct with SEE_MASK_INVOKEIDLIST only when no params are passed
        let exe_info = LinkLaunchInfo {
            target: PathBuf::from(r"C:\Program Files\App\app.exe"),
            working_dir: None,
            args: None,
        };
        let exe_lnk = plan_admin_launch(
            Path::new(r"C:\Users\me\Desktop\App.lnk"),
            None,
            Some(Path::new(r"C:\Users\me\Desktop")),
            Some(&exe_info),
            cmd_exe,
        );
        assert_eq!(exe_lnk.file, PathBuf::from(r"C:\Users\me\Desktop\App.lnk"));
        assert!(exe_lnk.invoke_id_list);
        assert_eq!(exe_lnk.params, None);

        let exe_lnk_with_args = plan_admin_launch(
            Path::new(r"C:\Users\me\Desktop\App.lnk"),
            Some(r#""D:\file.txt""#),
            Some(Path::new(r"C:\Users\me\Desktop")),
            Some(&exe_info),
            cmd_exe,
        );
        assert!(!exe_lnk_with_args.invoke_id_list);
        assert_eq!(exe_lnk_with_args.params.as_deref(), Some(r#""D:\file.txt""#));

        let exe = plan_admin_launch(
            Path::new(r"C:\Tools\tool.exe"),
            Some("-a"),
            Some(Path::new(r"C:\Tools")),
            None,
            cmd_exe,
        );
        assert_eq!(exe.file, PathBuf::from(r"C:\Tools\tool.exe"));
        assert_eq!(exe.params.as_deref(), Some("-a"));
        assert_eq!(exe.cwd, Some(PathBuf::from(r"C:\Tools")));
        assert!(!exe.invoke_id_list);
    }
}
