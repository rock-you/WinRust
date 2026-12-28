use std::path::Path;
use winrust_common::launch::system_program;

/// Expands `%VAR%` references present in the environment; unknown names are left untouched.
pub(crate) fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        let after = &rest[a + 1..];
        let Some(b) = after.find('%') else { break; };
        let name = &after[..b];
        if let Some(val) = (!name.is_empty()).then(|| std::env::var(name).ok()).flatten() {
            out.push_str(&rest[..a]);
            out.push_str(&val);
        } else {
            out.push_str(&rest[..a + b + 2]);
        }
        rest = &after[b + 1..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn find_in_path(exe_name: &str) -> Option<String> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join(exe_name))
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    })
}

pub(crate) fn exe_exists(p: &str) -> bool {
    if p.contains(['\\', '/', ':']) { Path::new(p).is_file() } else { find_in_path(p).is_some() }
}

pub(crate) fn first_arg(line: &str) -> (&str, &str) {
    if let Some(rest) = line.strip_prefix('"') {
        return rest.split_once('"').map_or(("", ""), |(a, b)| (a.trim(), b.trim()));
    }
    line.split_once(char::is_whitespace).map_or((line, ""), |(a, b)| (a, b.trim()))
}

fn file_command(path: &str) -> bool {
    !path.contains(':') || (!path.contains("://") && matches!(Path::new(path).components().next(), Some(std::path::Component::Prefix(_))))
}

fn extension(path: &str) -> String {
    Path::new(path).extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase()
}

fn script(path: &str) -> bool {
    matches!(extension(path).as_str(), "bat" | "cmd" | "vbs" | "vbe" | "js" | "jse" | "wsf" | "hta")
}

fn shell_target(path: &str) -> bool {
    matches!(extension(path).as_str(), "ps1" | "msc" | "msi" | "lnk" | "reg" | "inf")
}

pub(super) fn host(path: &str) -> bool {
    let Some(name) = Path::new(path).file_name() else { return false };
    let name = name.to_string_lossy().to_ascii_lowercase();
    matches!(name.strip_suffix(".exe").unwrap_or(&name), "cmd" | "powershell" | "pwsh" | "wscript" | "cscript" | "mshta")
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Exe(String, String),
    Script(String),
    Other,
}

/// How a batch file's cmd.exe arguments begin.
pub(super) const BATCH: &str = "/d /s /c ";

pub(crate) fn start_args(line: &str) -> String {
    format!(r#"/d /c start "" {line}"#)
}

fn script_command(path: &str, raw: &str, args: &str) -> Target {
    // Let cmd expand the original variables once. START uses /K for batch files, leaving a prompt open.
    let line = format!(r#""{raw}" {args}"#);
    let line = line.trim_end();
    let low = path.to_ascii_lowercase();
    if low.ends_with(".cmd") || low.ends_with(".bat") {
        Target::Script(format!(r#"{BATCH}"{line}""#))
    } else {
        Target::Script(start_args(line))
    }
}

/// Hosts and scripts can name executables in their arguments. Only the command itself counts.
pub(crate) fn parse(cmd: &str) -> Target {
    parse_with(cmd, system_program, find_in_path)
}

fn parse_with(cmd: &str, system: impl FnOnce(&str) -> String, lookup: impl FnOnce(&str) -> Option<String>) -> Target {
    let cmd = cmd.trim();
    let (raw, args) = first_arg(cmd);
    let first = expand_env(raw); // %ProgramFiles% can introduce spaces inside the host path
    if !file_command(&first) { return Target::Other; }
    let exe = split_explicit_exe(cmd);
    // An existing file wins: its folder can look like a host or a script ("C:\PowerShell Tools\Agent.exe").
    if let Some((exe, args)) = exe.as_ref().filter(|(exe, _)| Path::new(exe).is_file()) {
        return Target::Exe(exe.clone(), args.clone());
    }
    if script(&first) { return script_command(&first, raw, args); }
    if host(&first) {
        let name = if first.to_ascii_lowercase().ends_with(".exe") { first.clone() } else { format!("{first}.exe") };
        let path = if first.contains(['\\', '/', ':']) {
            name
        } else {
            let path = system(&name);
            if Path::new(&path).is_file() { path } else { lookup(&name).unwrap_or(path) }
        };
        return Target::Exe(path, expand_env(args));
    }
    if shell_target(&first) { return Target::Other; }
    exe.map_or(Target::Other, |(exe, args)| Target::Exe(exe, args))
}

pub(crate) fn split_exe_command(cmd: &str) -> Option<(String, String)> {
    match parse(cmd) {
        Target::Exe(exe, args) => Some((exe, args)),
        _ => None,
    }
}

fn split_explicit_exe(cmd: &str) -> Option<(String, String)> {
    if cmd.starts_with('"') {
        let (raw, args) = first_arg(cmd);
        let exe = expand_env(raw);
        return exe.to_ascii_lowercase().ends_with(".exe").then(|| (exe, expand_env(args)));
    }
    let expanded = expand_env(cmd);
    let low = expanded.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = low[from..].find(".exe") {
        let end = from + rel + 4;
        let exe = &expanded[..end];
        let tail = &expanded[end..];
        let valid_tail = tail.is_empty() || tail.starts_with(|ch: char| ch.is_ascii_whitespace());
        let valid_exe = !exe.contains('"') && (exe.contains(['\\', '/']) || !exe.chars().any(char::is_whitespace));
        if valid_tail && valid_exe {
            return Some((exe.to_string(), tail.trim().to_string()));
        }
        from = end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_keep_executable_arguments_and_expand_the_environment() {
        let (exe, args) = split_exe_command(r#"cmd /c mkdir "%TEMP%\wr-ran""#).unwrap();
        assert_eq!(exe, system_program("cmd"));
        assert!(exe_exists(&exe));
        assert_eq!(args, format!(r#"/c mkdir "{}\wr-ran""#, std::env::var("TEMP").unwrap()));
        for name in ["cmd", "PoWeRsHeLl", "pwsh", "wscript", "CSCRIPT", "mshta"] {
            for token in [name.to_owned(), format!(r#""{name}.EXE""#)] {
                let (exe, args) = split_exe_command(&format!(r"{token} /c C:\tools\sync.exe")).unwrap();
                assert!(exe.to_ascii_lowercase().ends_with(&format!("{}.exe", name.to_ascii_lowercase())));
                assert_eq!(args, r"/c C:\tools\sync.exe");
            }
        }
        assert_eq!(split_exe_command(r#""C:\My Tools\PwSh" -File "a b.ps1""#),
            Some((r"C:\My Tools\PwSh.exe".into(), r#"-File "a b.ps1""#.into())));
        assert_eq!(split_exe_command(r"%ProgramFiles%\PowerShell\7\pwsh -Command app.exe"),
            Some((format!(r"{}\PowerShell\7\pwsh.exe", std::env::var("ProgramFiles").unwrap()), "-Command app.exe".into())));
        assert_eq!(split_exe_command(r"%SystemRoot%\System32\cmd /c sync.exe"),
            Some((format!(r"{}\System32\cmd.exe", std::env::var("SystemRoot").unwrap()), "/c sync.exe".into())));
    }

    #[test]
    fn drive_relative_commands_are_files_but_urls_are_not() {
        assert_eq!(parse(r"C:tools\Agent.exe -bg"), Target::Exe(r"C:tools\Agent.exe".into(), "-bg".into()));
        assert_eq!(parse(r"C:cmd /c sync.exe"), Target::Exe("C:cmd.exe".into(), "/c sync.exe".into()));
        assert!(matches!(parse(r"C:tools\sync.cmd"), Target::Script(_)));
        assert_eq!(parse("x://example.org/test.js"), Target::Other);
    }

    #[test]
    fn keeps_verbatim_and_unquoted_executable_paths() {
        assert_eq!(split_exe_command(r#""\\?\C:\Tools\Agent.exe" -bg"#),
            Some((r"\\?\C:\Tools\Agent.exe".into(), "-bg".into())));
        let dir = std::env::temp_dir().join(format!("rs-shell-2985-{}", std::process::id()));
        let home = dir.join("PowerShell Tools");
        std::fs::create_dir_all(&home).unwrap();
        let agent = home.join("Agent.exe").to_string_lossy().into_owned();
        std::fs::write(&agent, []).unwrap();
        let found = parse(&format!("{agent} -bg"));
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(found, Target::Exe(agent.clone(), "-bg".into()));
        // A missing executable stays one, so RunOnce can keep a deferred entry for later.
        let missing = r"C:\Gone\License - Manager.exe";
        assert_eq!(parse(&format!("{missing} -s")), Target::Exe(missing.into(), "-s".into()));
    }

    #[test]
    fn batch_files_exit_and_other_scripts_use_the_file_association() {
        assert_eq!(parse(r#""C:\My Scripts\go.BAT" "C:\My Tools\sync.exe""#),
            Target::Script(r#"/d /s /c ""C:\My Scripts\go.BAT" "C:\My Tools\sync.exe"""#.into()));
        assert_eq!(parse(r#""%TEMP%\go.vbs" a.exe"#),
            Target::Script(r#"/d /c start "" "%TEMP%\go.vbs" a.exe"#.into()));
    }

    #[test]
    fn portable_pwsh_uses_path_only_for_bare_names() {
        let portable = r"D:\portable\pwsh.exe";
        let target = parse_with("pwsh -File sync.ps1", |_| r"Z:\missing\pwsh.exe".into(), |name| {
            assert_eq!(name, "pwsh.exe");
            Some(portable.into())
        });
        assert_eq!(target, Target::Exe(portable.into(), "-File sync.ps1".into()));
    }
}
