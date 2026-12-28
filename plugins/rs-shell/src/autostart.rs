pub(crate) mod command;
pub(crate) mod store;

pub(crate) use command::split_exe_command;
use command::{Target, exe_exists, host};
use crate::lnk::lnk_target;
use crate::shell::{log, wide};
use crate::{NO_WINDOW, quiet};
use std::{collections::HashSet, os::windows::process::CommandExt, ptr};
use winrust_common::{reg, startup};

pub(crate) type Values = [(String, u32, Vec<u8>)];

/// The command of the rust-settings colour filter's Run entry ("WinRustNightLight"), when the filter is on and the entry is
/// not turned off in Task Manager.
pub(crate) fn night_light_cmd(run: &Values, approved: &Values) -> Option<(String, String)> {
    let off = startup::parse_disabled(approved);
    let (_, cmd) = startup::parse_run_values(run).into_iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("WinRustNightLight") && !off.contains(&n.to_lowercase()))?;
    // Only the colour filter may run ahead of the session markers.
    split_exe_command(&cmd).filter(|(_, args)| args == "--nightlight")
}

/// The colour filter came up some 30 s after sign-in, with the rest of the Run keys once the bar and the desktop are up (or
/// never, when Explorer crashes before it gets to them): the screen was bright until then. The overlay starts it itself, at
/// once; the helper allows one copy per session (a mutex), so the start from the Run key later quits at once.
pub(crate) fn start_night_light() {
    let Some((exe, args)) = night_light_cmd(&reg::values(&format!(r"HKCU\{}", startup::RUN_KEY)), &reg::values(&startup::Scope::HkcuRun.approved_path())) else { return };
    log(&format!("night light spawn -> {}", winrust_common::launch::new_instance(&exe, &args, "")));
}

pub(crate) struct Entry {
    pub(crate) cmd: String,
    target: Target,
    folder: bool,
}

/// Run commands in order, then the Startup folder.
pub(crate) fn entries(run: Vec<String>, folder: Vec<String>) -> Vec<Entry> {
    // the same program in the 64- and 32-bit keys starts once
    let run = startup::dedup_commands(run).into_iter().map(|c| (c, false));
    // topbar's own helper (reshell) is started from our folder, not from its Run entry.
    run.chain(folder.into_iter().map(|c| (c, true))).filter(|(cmd, _)| {
        let low = cmd.to_lowercase();
        !low.contains("rs-shell") && !low.contains(r"\topbar\")
    }).map(|(cmd, folder)| Entry { target: command::parse(&cmd), cmd, folder }).collect()
}

/// Everything the shell should start at logon (Run commands and Startup folder entries).
pub(crate) fn autostart() -> Vec<Entry> {
    let (mut run, mut folder) = (vec![], vec![]);
    for scope in [startup::Scope::HklmRun, startup::Scope::HklmRun32, startup::Scope::HkcuRun] {
        let Some(key) = scope.run_path() else { continue };
        let disabled = startup::disabled_names(scope);
        run.extend(startup::parse_run_values(&reg::values(&key)).into_iter().filter(|(n, _)| !disabled.contains(&n.to_lowercase())).map(|(_, c)| c));
    }
    for scope in [startup::Scope::HkcuStartupFolder, startup::Scope::HklmStartupFolder] {
        let Some(d) = scope.folder_path() else { continue };
        let disabled = startup::disabled_names(scope); // Startup folder items are listed by file name
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name == "desktop.ini" || disabled.contains(&name) || e.path().is_dir() { continue; }
            folder.push(format!("\"{}\"", e.path().display()));
        }
    }
    let mut v = entries(run, folder);
    // a Run entry whose exe is gone is skipped silently by explorer; `cmd /c start` would pop an error dialog (Rave did)
    v.retain(|entry| !matches!(&entry.target, Target::Exe(path, _) if !exe_exists(path)));
    v
}

/// True once Explorer has begun this session's Run keys and Startup folder (`RunStuffHasBeenRun` and `StartupHasBeenRun`).
pub(crate) fn startup_run() -> bool {
    let markers = session_markers();
    markers.run && markers.folder
}

fn session_id(pid: u32) -> Option<u32> {
    let mut sid = 0;
    let ok = unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(pid, &mut sid) };
    (ok != 0).then_some(sid)
}

pub(crate) fn same_session(pid: u32) -> bool {
    session_id(pid).is_some_and(|id| Some(id) == session_id(std::process::id()))
}

fn session_info() -> String {
    let sid = session_id(std::process::id()).unwrap_or_default();
    format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{sid}")
}

/// Writes a volatile value in this session's Explorer key: it must be gone at the next sign-in.
pub(crate) fn mark_session_value(name: &str) {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_VOLATILE, RegCloseKey, RegCreateKeyExW};
    let key = wide(&format!(r"{}\{name}", session_info()));
    let mut h = ptr::null_mut();
    let rc = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, ptr::null(), REG_OPTION_VOLATILE, KEY_WRITE, ptr::null(), &mut h, ptr::null_mut()) };
    if rc == 0 { unsafe { RegCloseKey(h) }; } else { log(&format!("session marker {name} not written: {rc}")); }
}

pub(crate) fn session_value(name: &str) -> bool {
    reg::exists(&format!(r"HKCU\{}\{name}", session_info()), None)
}

/// Our own marker: a later shell or overlay start in this session must not reopen apps the user closed (#1296).
pub(crate) const AUTOSTART_DONE: &str = "WinRustAutostartDone";

/// Reads what Explorer ran before suppressing it, then marks the session as handled.
pub(crate) fn claim_autostart() -> Markers {
    let markers = session_markers();
    mark_session_value(AUTOSTART_DONE);
    winrust_common::settings::mark_autostart_done();
    markers
}

#[derive(Debug, Default)]
pub(crate) struct Markers {
    run: bool,
    folder: bool,
    pub(crate) handled: bool,
}

fn session_markers() -> Markers {
    let info = session_info();
    read_markers(|name, value| reg::exists(&format!(r"HKCU\{info}\{name}"), value))
}

fn read_markers(exists: impl Fn(&str, Option<&str>) -> bool) -> Markers {
    let ran = |name: &str| exists(name, None) && !exists(name, Some(winrust_common::settings::AUTOSTART_SUPPRESSED));
    Markers { run: ran("RunStuffHasBeenRun"), folder: ran("StartupHasBeenRun"), handled: exists(AUTOSTART_DONE, None) }
}

// Report dispatch immediately. Only the Store replay needs a shortcut's target afterwards.
// A batch file needs a visible console of its own (prompts, `timeout`): the launcher gives it one, a hidden child cannot.
pub(crate) fn dispatch_shell(args: &str) -> Option<String> {
    dispatch_shell_with(args, winrust_common::proc::elevated(), |cmd, args| {
        let ok = winrust_common::launch::new_instance(cmd, args, "");
        log(&format!("start {cmd} -> {ok}"));
        ok
    }, |cmd, args| {
        let r = quiet(cmd).raw_arg(args).creation_flags(NO_WINDOW).spawn();
        log(&format!("start shell command -> {:?}", r.as_ref().map(|_| ())));
        r.is_ok()
    })
}

fn dispatch_shell_with(args: &str, elevated: bool, as_user: impl FnOnce(&str, &str) -> bool,
    direct: impl FnOnce(&str, &str) -> bool) -> Option<String> {
    let cmd = winrust_common::launch::system_program("cmd");
    // Never pass user-controlled commands to an elevated child.
    let ok = if elevated || args.starts_with(command::BATCH) { as_user(&cmd, args) } else { direct(&cmd, args) };
    ok.then_some(cmd)
}

/// Return the dispatched program for Store deduplication, including a shortcut's target when known.
pub(crate) fn launch(entry: Entry) -> Option<(String, String)> {
    let target = entry.target;
    if let Target::Exe(exe, args) = target {
        let is_we = std::path::Path::new(&exe).file_name().map(|n| {
            let n = n.to_string_lossy().to_lowercase();
            n == "wallpaper32.exe" || n == "wallpaper64.exe"
        }).unwrap_or(false);
        if is_we {
            // WE must run 64-bit with its own install dir as working directory (bare wallpaper32 from System32 cwd stalled
            // at "Detected monitors (Init)"); executable_args sets current_dir = exe dir and drops elevation to session user.
            if let Some(dir) = std::path::Path::new(&exe).parent() {
                let we64 = dir.join("wallpaper64.exe");
                if we64.exists() {
                    let ok = winrust_common::launch::executable_args(&we64, &["-silent"]);
                    log(&format!("start WE wallpaper64 -silent (cwd {}) -> {ok}", dir.display()));
                    return ok.then(|| (we64.to_string_lossy().into_owned(), "-silent".into()));
                }
            }
        }
        // Uses CreateProcessW -> ShellExecuteW (or as_session_user when elevated), avoiding `cmd /c start` space/metacharacter parsing
        let ok = winrust_common::launch::new_instance(&exe, &args, "");
        log(&format!("start {exe} -> {ok}"));
        return ok.then_some((exe, args));
    }
    if matches!(&target, Target::Other) && entry.cmd.trim().trim_matches('"').to_ascii_lowercase().ends_with(".lnk") {
        return crate::lnk::launch_shortcut(&entry.cmd);
    }
    let args = if let Target::Script(args) = target { args } else { command::start_args(&entry.cmd) };
    let cmd = dispatch_shell(&args)?;
    Some(lnk_target(&entry.cmd).unwrap_or((cmd, args)))
}

enum Watch {
    Process(String),
    HostOrScript,
    Other,
}

fn watch(entry: &Entry) -> Watch {
    let path = match &entry.target {
        Target::Exe(path, args) if !host(path) => {
            // Squirrel's Update.exe exits immediately. Track the app it starts.
            if let Some((_, after)) = args.to_lowercase().split_once("--processstart") {
                let (app, _) = command::first_arg(after.trim_start());
                if !app.ends_with(".exe") { return Watch::Other; }
                app.to_owned()
            } else {
                path.clone()
            }
        }
        Target::Exe(..) | Target::Script(_) => return Watch::HostOrScript,
        Target::Other => {
            let Some((path, _)) = lnk_target(&entry.cmd) else { return Watch::Other };
            path
        }
    };
    let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_lowercase());
    match name {
        Some(n) if n == "wallpaper32.exe" => Watch::Process("wallpaper64.exe".into()),
        Some(n) if !host(&n) => Watch::Process(n),
        _ => Watch::Other,
    }
}

pub(crate) fn expected_autostart(list: &[Entry]) -> (Vec<String>, usize) {
    let mut exes = Vec::new();
    for entry in list {
        if let Watch::Process(name) = watch(entry) { exes.push(name); }
    }
    let untracked = list.len() - exes.len();
    exes.sort();
    exes.dedup();
    (exes, untracked)
}

/// Records every currently running process name (lowercase) so one-shot helpers and user-closed apps stay marked as started.
pub(crate) fn record_running(seen: &mut HashSet<String>, running: &[(u32, String)]) {
    for (_, n) in running {
        let low = n.to_lowercase();
        if low == "wallpaper32.exe" { seen.insert("wallpaper64.exe".to_string()); }
        seen.insert(low);
    }
}

/// The expected exes that have not been seen running yet.
pub(crate) fn missing_autostart<'a>(expected: &'a [String], seen: &HashSet<String>) -> Vec<&'a str> {
    expected.iter().filter(|e| !seen.contains(e.as_str())).map(String::as_str).collect()
}

/// A later overlay start must not reopen apps the user closed (#1296).
pub(crate) fn fallback_commands(mut list: Vec<Entry>, seen: &HashSet<String>, markers: Markers) -> Vec<Entry> {
    if markers.handled { return Vec::new(); }
    list.retain(|e| match watch(e) {
        Watch::Process(name) => !seen.contains(&name),
        Watch::Other if !e.folder => false,
        Watch::HostOrScript | Watch::Other => !(if e.folder { markers.folder } else { markers.run }),
    });
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(list: Vec<Entry>) -> Vec<String> {
        list.into_iter().map(|e| e.cmd).collect()
    }

    #[test]
    fn run_commands_keep_first_spelling_and_order_case_insensitively() {
        let cmds = ["App.exe --a", "APP.EXE --a", "Other.exe", "other.exe"].map(String::from);
        assert_eq!(commands(entries(cmds.into(), vec![])), ["App.exe --a", "Other.exe"]);
    }

    #[test]
    fn borrowing_explorer_preserves_only_the_passes_explorer_started() {
        let run = "cmd /c echo ready";
        let folder = r#""C:\Startup\sync.cmd""#;
        let list = || entries(vec![run.into()], vec![folder.into()]);
        for (ran, started, expected) in [
            (false, false, vec![run, folder]), (true, false, vec![folder]),
            (false, true, vec![run]), (true, true, vec![]),
        ] {
            let markers = read_markers(|name, value| match name {
                "RunStuffHasBeenRun" => value.is_none() || !ran,
                "StartupHasBeenRun" => value.is_none() || !started,
                _ => false,
            });
            assert_eq!(commands(fallback_commands(list(), &HashSet::new(), markers)), expected);
        }
        assert!(fallback_commands(list(), &HashSet::new(), read_markers(|_, _| true)).is_empty());
    }

    #[test]
    fn a_handled_session_replays_nothing() {
        let list = entries(vec!["cmd /c echo ready".into(), r"C:\a.exe".into()], vec![r#""C:\Startup\sync.cmd""#.into()]);
        let markers = read_markers(|name, value| name == "RunStuffHasBeenRun" || (name == AUTOSTART_DONE && value.is_none()));
        assert!(!markers.run); // our own suppression marker
        assert!(markers.handled);
        assert!(fallback_commands(list, &HashSet::new(), markers).is_empty());
    }

    #[test]
    fn batch_files_and_elevated_scripts_use_the_session_user_launcher() {
        let cmd = winrust_common::launch::system_program("cmd");
        let batch = r#"/d /s /c ""C:\My Scripts\sync.cmd" a.exe""#;
        let link = r#"/d /c start "" "\\server\share\start.lnk""#;
        for success in [true, false] {
            for (args, elevated) in [(batch, true), (batch, false), (link, true)] {
                let result = dispatch_shell_with(args, elevated, |exe, line| {
                    assert_eq!((exe, line), (cmd.as_str(), args));
                    success
                }, |_, _| unreachable!());
                assert_eq!(result.as_deref(), success.then_some(cmd.as_str()));
            }
            let result = dispatch_shell_with(link, false, |_, _| unreachable!(), |_, _| success);
            assert_eq!(result.as_deref(), success.then_some(cmd.as_str()));
        }
    }

    #[test]
    fn replay_uses_each_pass_and_never_reopens_a_handled_session() {
        let cmd = r#"cmd /c mkdir "%TEMP%\wr-ran""#;
        let script = r#""C:\My Scripts\start.VBS" C:\tools\sync.exe"#;
        let both = r#""D:\Autostart\Shared.cmd""#;
        let shortcut = r#""D:\Autostart\missing.lnk""#;
        let shared = r#""D:\Autostart\shared.cmd""#;
        let unseen = r"C:\b\y.exe /bg";
        let list = || entries(
            [cmd, r"C:\a\x.exe", script, shared, unseen, r#"CMD /C MKDIR "%TEMP%\WR-RAN""#].map(String::from).into(),
            vec![both.into(), shortcut.into()],
        );
        let seen = HashSet::from(["x.exe".into(), "cmd.exe".into(), "sync.exe".into()]);
        for (run, folder, expected) in [
            (false, false, vec![cmd, script, shared, unseen, both, shortcut]),
            (false, true, vec![cmd, script, shared, unseen]),
            (true, false, vec![unseen, both, shortcut]),
            (true, true, vec![unseen]),
        ] {
            assert_eq!(commands(fallback_commands(list(), &seen, Markers { run, folder, ..Markers::default() })), expected);
            assert!(fallback_commands(list(), &seen, Markers { run, folder, handled: true }).is_empty());
        }
    }

    #[test]
    fn only_hosts_and_script_files_get_run_fallback() {
        let scripts = ["bat", "CMD", "vbs", "vbe", "js", "JSE", "wsf", "hta"].map(|ext| format!(r"C:\a.{ext} C:\b.exe"));
        let hosts = [r"cmd /c C:\tools\sync.exe", r"pwsh -File a.ps1", r#""C:\My Tools\WScript.EXE" a.vbs"#,
            r"C:\tools\mshta app.hta", "cscript //nologo a.js", "powershell -Command echo --processStart help.exe"];
        let expected: Vec<_> = scripts.into_iter().chain(hosts.map(String::from)).collect();
        let mut run = expected.clone();
        run.extend([r#"thing:open "C:\Startup\a.cmd""#, r"C:\Startup\not-a-folder-entry.lnk", "test.txt",
            "https://example.org/app.js", r#""https://example.org/app.cmd""#, "custom:foo.vbs", "file:///C:/cmd.exe",
            r#""C:\Notes.txt" test.cmd"#, "script.ps1"].map(String::from));
        let list = entries(run, vec![]);
        assert_eq!(expected_autostart(&list), (vec![], list.len()));
        assert_eq!(commands(fallback_commands(list, &HashSet::new(), Markers::default())), expected);
    }

    #[test]
    fn squirrel_process_start_handles_unicode_case_expansion() {
        // U+0130 ('İ') is 2 UTF-8 bytes but lowercases to 3 bytes ("i\u{0307}"), shifting byte offsets in `to_lowercase()`.
        let cases = [
            // Multiple 'İ's before --processStart: shifted offset would skip characters in the original string.
            r"C:\Users\İİ\AppData\Local\Discord\Update.exe --processStart Discord.exe".to_string(),
            // Quoted entry with 'İ' in path and trailing arguments.
            r#""C:\Users\İsmail\AppData\Local\Slack\Update.exe" --processStart "Slack.exe" --process-start-args "--startup""#.to_string(),
            // Quoted app name with spaces and enough 'İ's that a shifted offset would pass the end of the original string.
            r#""C:\Users\İİİİİİİİİİİİİİİİ\Update.exe" --processStart "My App.exe""#.to_string(),
            // Shifted offset lands mid-char inside a multi-byte UTF-8 character ('İ') in the original string.
            r"C:\Users\İİ\Update.exe --processStart İletişim.exe".to_string(),
            // Unquoted entry with enough 'İ's that the shifted offset would exceed `c.len()`.
            r"C:\İİİİİİİİİİİİİİİ\Update.exe --processStart a.exe".to_string(),
        ];
        let (exes, untracked) = expected_autostart(&entries(cases.into(), vec![]));
        let mut expected = vec![
            "a.exe".to_string(),
            "discord.exe".to_string(),
            "İletişim.exe".to_lowercase(),
            "my app.exe".to_string(),
            "slack.exe".to_string(),
        ];
        expected.sort();
        assert_eq!((exes, untracked), (expected, 0));
    }
}

