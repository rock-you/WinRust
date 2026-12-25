use crate::lnk::lnk_target_name;
use crate::shell::{log, wide};
use crate::{NO_WINDOW, quiet};
use std::{
    os::windows::process::CommandExt,
    ptr,
    time::{Duration, Instant},
};
use winrust_common::{reg, startup};

pub(crate) type Values = [(String, u32, Vec<u8>)];


/// The command of the rust-settings colour filter's Run entry ("WinRustNightLight"), when the filter is on and the entry is
/// not turned off in Task Manager.
pub(crate) fn night_light_cmd(run: &Values, approved: &Values) -> Option<String> {
    let off = startup::parse_disabled(approved);
    startup::parse_run_values(run).into_iter().find(|(n, _)| n.eq_ignore_ascii_case("WinRustNightLight") && !off.contains(&n.to_lowercase())).map(|(_, c)| c)
}

/// The colour filter came up some 30 s after sign-in, with the rest of the Run keys once the bar and the desktop are up (or
/// never, when Explorer crashes before it gets to them): the screen was bright until then. The overlay starts it itself, at
/// once; the helper allows one copy per session (a mutex), so the start from the Run key later quits at once.
pub(crate) fn start_night_light() {
    let Some(c) = night_light_cmd(&reg::values(&format!(r"HKCU\{}", startup::RUN_KEY)), &reg::values(&startup::Scope::HkcuRun.approved_path())) else { return };
    let Some((exe, args)) = split_exe_command(&c) else { return };
    log(&format!("night light spawn -> {:?}", quiet(exe).raw_arg(&args).creation_flags(NO_WINDOW).spawn().map(|p| p.id())));
}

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

/// Splits a Run command line into `(exe_path, raw_args)` with `%VARS%` expanded; None when it is not an .exe we can tell apart (shortcuts, scripts, URIs).
pub(crate) fn split_exe_command(cmd: &str) -> Option<(String, String)> {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        let (raw_exe, tail) = rest.split_once('"')?;
        let exe = expand_env(raw_exe.trim());
        return exe.to_ascii_lowercase().ends_with(".exe").then(|| (exe, expand_env(tail.trim())));
    }
    let expanded = expand_env(c);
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

/// The exe a Run command line points at, %VARS% expanded; None when it is not an .exe we can tell apart (scripts, URIs).
pub(crate) fn exe_path(cmd: &str) -> Option<String> {
    split_exe_command(cmd).map(|(exe, _)| exe)
}

fn exe_exists(p: &str) -> bool {
    if p.contains(['\\', '/']) {
        return std::path::Path::new(p).exists();
    }
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|d| d.join(p).exists()))
}

/// Everything the shell should start at logon (Run commands and Startup folder entries).
pub(crate) fn autostart() -> Vec<String> {
    let mut v = vec![];
    for scope in [startup::Scope::HklmRun, startup::Scope::HklmRun32, startup::Scope::HkcuRun] {
        let Some(key) = scope.run_path() else { continue };
        let disabled = startup::disabled_names(scope);
        v.extend(startup::parse_run_values(&reg::values(&key)).into_iter().filter(|(n, _)| !disabled.contains(&n.to_lowercase())).map(|(_, c)| c));
    }
    for scope in [startup::Scope::HkcuStartupFolder, startup::Scope::HklmStartupFolder] {
        let Some(d) = scope.folder_path() else { continue };
        let disabled = startup::disabled_names(scope); // Startup folder items are listed by file name
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name == "desktop.ini" || disabled.contains(&name) { continue; }
            v.push(format!("\"{}\"", e.path().display()));
        }
    }
    let mut v = startup::dedup_commands(v); // the same program in the 64- and 32-bit keys starts once
    v.retain(|c| !c.to_lowercase().contains("rs-shell")); // never start ourselves twice
    // topbar's own helper (reshell) is started from our folder below, not from the Run entry that points into Program Files
    v.retain(|c| !c.to_lowercase().contains(r"\topbar\"));
    // a Run entry whose exe is gone is skipped silently by explorer; `cmd /c start` would pop an error dialog (Rave did)
    v.retain(|c| exe_path(c).is_none_or(|p| exe_exists(&p)));
    v
}


/// How long after the overlay starts Explorer may be ended even without the markers below: newer Windows builds (26300)
/// no longer write them, and the overlay then waited forever. Explorer gets through the autostart well within this.
pub(crate) const AUTOSTART_GRACE: Duration = Duration::from_secs(90);

/// How long Explorer must have started no new program before it may go. It starts the autostart one program at a time
/// and waits up to 30 s for each GUI app to become idle (`WaitForInputIdle`), so a shorter pause does not mean the pass
/// is over: 35 s covers that wait and the gap between the Run keys and the Startup folder (#1296).
pub(crate) const AUTOSTART_QUIET: Duration = Duration::from_secs(35);

/// True once Explorer has begun this session's Run keys and Startup folder. The overlay starts at logon (a scheduled task),
/// before Explorer gets to them: ending Explorer earlier would lose the user's autostart apps. Explorer writes each marker
/// just before its pass, not after it (StartupHasBeenRun 30 ms before the first Startup folder app), so a marker alone
/// does not mean the programs are running: `may_end_explorer` also waits until Explorer stops starting new ones.
pub(crate) fn startup_run() -> bool {
    let k = format!(r"HKCU\{}", session_info());
    // read in place: this runs every 3 s during logon (it started two reg.exe processes each time)
    ["RunStuffHasBeenRun", "StartupHasBeenRun"].iter().all(|n| winrust_common::reg::exists(&format!(r"{k}\{n}"), None))
}

fn session_info() -> String {
    let mut sid = 0;
    unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut sid) };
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

fn session_value(name: &str) -> bool {
    winrust_common::reg::exists(&format!(r"HKCU\{}\{name}", session_info()), None)
}

/// Tells ShellAppRuntime this session's Run keys are done. Without the marker it runs them itself, including the entries
/// turned off in Task Manager. Volatile like Explorer's own: it must be gone at the next sign-in.
pub(crate) fn mark_autostart_done() {
    mark_session_value("RunStuffHasBeenRun");
}

/// Our own volatile marker, written after the overlay ends Explorer and starts any autostart entries it missed.
/// A later overlay start in the same session must not reopen apps the user closed (#1296).
pub(crate) fn autostart_handled() -> bool {
    session_value("WinRustAutostartDone")
}

pub(crate) fn launch(c: &str) {
    if let Some((exe, args)) = split_exe_command(c) {
        // Uses CreateProcessW -> ShellExecuteW (or as_session_user when elevated), avoiding `cmd /c start` space/metacharacter parsing
        let ok = winrust_common::launch::new_instance(&exe, &args, "");
        log(&format!("start {c} -> {ok}"));
        return;
    }
    let r = quiet("cmd").raw_arg(format!("/c start \"\" {c}")).creation_flags(NO_WINDOW).spawn();
    log(&format!("start {c} -> {:?}", r.map(|_| ())));
}


/// What Explorer's autostart should leave running: the exe names (lowercase) of the entries we can recognise
/// (including Startup folder `.lnk` shortcuts pointing at a local `.exe`), and how many we cannot (scripts, URIs, Store shortcuts).
pub(crate) fn expected_autostart(list: &[String]) -> (Vec<String>, usize) {
    // Script hosts and command shells run their script and quit at once: waiting for them to stay up would hold Explorer
    // until the grace time when Explorer writes no session markers.
    let transient = |name: &str| matches!(name, "wscript.exe" | "cscript.exe" | "mshta.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe");
    let exes: Vec<String> = list
        .iter()
        .filter_map(|c| {
            // Squirrel apps (Discord, Slack...) autostart as `Update.exe --processStart "App.exe"`: Update.exe quits at once,
            // the app is what keeps running
            let lc = c.to_lowercase();
            let name = if let Some(i) = lc.find("--processstart") {
                let app = c[i + "--processstart".len()..].trim_start().trim_start_matches('"');
                app.split(['"', ' ']).next().filter(|a| a.to_lowercase().ends_with(".exe")).map(str::to_lowercase)
            } else {
                exe_path(c)
                    .and_then(|p| std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().to_lowercase()))
                    .or_else(|| lnk_target_name(c))
            }?;
            (!transient(&name)).then_some(name)
        })
        .collect();
    let untracked = list.len() - exes.len();
    (exes, untracked)
}

/// Records every currently running process name (lowercase) so one-shot helpers and user-closed apps stay marked as started.
pub(crate) fn record_running(seen: &mut std::collections::HashSet<String>, running: &[(u32, String)]) {
    seen.extend(running.iter().map(|(_, n)| n.to_lowercase()));
}

/// The expected exes that have not been seen running yet.
pub(crate) fn missing_autostart<'a>(expected: &'a [String], seen: &std::collections::HashSet<String>) -> Vec<&'a str> {
    expected.iter().filter(|e| !seen.contains(e.as_str())).map(String::as_str).collect()
}

/// Explorer may go once every program we expect is running and Explorer had its startup delay (~10 s; 30 s when there
/// are entries we cannot watch, such as Startup folder shortcuts, which it runs in the same pass), or the grace time ran
/// out (an app that starts and quits at once). Explorer's own markers do not end the wait: it writes them before its pass,
/// and it can take 30 s per entry, so only `quiet` (35 s with no new child) shows the pass is done (#159, #1296).
pub(crate) fn may_end_explorer(since_start: Duration, all_running: bool, untracked: usize, quiet: Duration) -> bool {
    let settle = Duration::from_secs(if untracked > 0 { 30 } else { 15 });
    quiet >= AUTOSTART_QUIET && (since_start >= AUTOSTART_GRACE || (all_running && since_start >= settle))
}

/// True when ending Explorer missed autostart entries that we must start ourselves: the first handling this session,
/// and Explorer had not finished its pass before the overlay started. A later start must not reopen closed apps.
pub(crate) fn fallback_allowed(handled: bool, markers_at_start: bool, explorer_started: bool) -> bool {
    !handled && (!markers_at_start || explorer_started)
}

/// Run commands Explorer never started that we must start ourselves after ending Explorer.
pub(crate) fn fallback_commands(list: &[String], seen: &std::collections::HashSet<String>, relaunch: bool) -> Vec<String> {
    if !relaunch { return Vec::new(); }
    list.iter()
        .filter(|c| {
            let (exe, _) = expected_autostart(std::slice::from_ref(*c));
            !exe.is_empty() && !missing_autostart(&exe, seen).is_empty()
        })
        .cloned()
        .collect()
}

/// When Explorer last started a program: `kids` are its children now, `seen` the ones of the last look. Returns the
/// new `last` (now if a child is new) and keeps `kids` as the next `seen`.
pub(crate) fn last_start(seen: &mut Vec<u32>, kids: Vec<u32>, last: Instant, now: Instant) -> Instant {
    let new = kids.iter().any(|k| !seen.contains(k));
    *seen = kids;
    if new { now } else { last }
}

