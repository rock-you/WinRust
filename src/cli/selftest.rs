//! `plugin-launcher selftest [capture|taskmgr|...] [--json]`: runs the exe selftests the workspace ships in one
//! command — the CI-friendly proof that the shipped binaries actually work on this machine, aggregated
//! into one table (or JSON document) and one exit code. Each exe already carries its own `--*-selftest`; this
//! harness finds them (dev tree, payload\, installed) and runs them one by one. A missing exe is a SKIP, not
//! a failure; anything non-zero is a FAIL; a hung selftest is killed at the deadline and fails.
use std::{
    fmt::Write,
    fs,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DEADLINE: Duration = Duration::from_secs(120);
const DETAIL_MAX: usize = 300;

struct ExeSelftest {
    name: &'static str,
    exe: &'static str,
    args: &'static [&'static str],
    what: &'static str,
}

const EXE_SELFTESTS: &[ExeSelftest] = &[
    ExeSelftest { name: "capture", exe: "rust-capture.exe", args: &["--record-selftest"], what: "the MP4 encoder writes a playable file" },
    ExeSelftest { name: "capture-gif", exe: "rust-capture.exe", args: &["--record-selftest", "gif"], what: "the GIF path writes a real GIF" },
    ExeSelftest { name: "capture-stop", exe: "rust-capture.exe", args: &["--record-selftest", "stop"], what: "the Ctrl+Alt+R stop path ends early and stays playable" },
    ExeSelftest { name: "capture-monitor", exe: "rust-capture.exe", args: &["--record-selftest", "monitor"], what: "one-monitor recording keeps the monitor's own frame size" },
    ExeSelftest { name: "capture-window", exe: "rust-capture.exe", args: &["--record-selftest", "window"], what: "recording a single window captures its own bounds" },
    ExeSelftest { name: "taskmgr", exe: "Task manager.exe", args: &["--diag-selftest"], what: "the inspector data paths (token, handles, GPU) answer headless" },
    ExeSelftest { name: "taskmgr-snapshot", exe: "Task manager.exe", args: &["--snapshot", "--json", "--top", "5"], what: "system and top-process snapshot exports headless JSON" },
    ExeSelftest { name: "shortcuts", exe: "rust-shortcuts.exe", args: &["--list", "--json"], what: "shortcut registry exports headless JSON" },
    ExeSelftest { name: "photoview", exe: "photoview.exe", args: &["--selftest"], what: "WIC decode and scaled pixel cache work headless" },
    ExeSelftest { name: "rs-shell", exe: "rs-shell.exe", args: &["--selftest"], what: "command splitting, desktop policy and autostart enumeration work headless" },
];

fn json_escape(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Where an exe might live: next to plugin-launcher (installed together, or target\release in the dev
/// tree), payload\ and target\release from the working directory, Program Files (installed flat or under
/// WinRust). First hit wins.
fn find_exe(exe: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(self_exe) = std::env::current_exe() {
        if let Some(dir) = self_exe.parent() {
            candidates.push(dir.join(exe));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("payload").join(exe));
        candidates.push(cwd.join("target").join("release").join(exe));
    }
    let pf = winrust_common::program_files();
    candidates.push(pf.join(exe));
    candidates.push(pf.join("WinRust").join(exe));
    candidates.into_iter().find(|p| p.is_file())
}

struct Row {
    name: &'static str,
    exe: &'static str,
    status: &'static str,
    duration_ms: u64,
    what: &'static str,
    detail: String,
}

fn format_json(pass: usize, fail: usize, skip: usize, rows: &[Row]) -> String {
    let mut out = String::new();
    let _ = write!(out, "{{\"ok\":{},\"pass\":{pass},\"fail\":{fail},\"skip\":{skip},\"results\":[", fail == 0);
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"name\":");
        json_escape(&mut out, r.name);
        out.push_str(",\"exe\":");
        json_escape(&mut out, r.exe);
        out.push_str(",\"status\":");
        json_escape(&mut out, r.status);
        let _ = write!(out, ",\"duration_ms\":{},\"what\":", r.duration_ms);
        json_escape(&mut out, r.what);
        out.push_str(",\"detail\":");
        json_escape(&mut out, &r.detail);
        out.push('}');
    }
    out.push_str("]}");
    out
}

/// Runs the requested selftests (no names = all), reports each row (or JSON with `--json`), returns 0 when none failed.
pub(crate) fn run(names: &[&str], say: &mut dyn FnMut(&str)) -> i32 {
    let json_mode = names.contains(&"--json");
    let filters: Vec<&str> = names.iter().copied().filter(|&a| a != "--json").collect();
    let want_all = filters.is_empty() || filters.contains(&"all");
    let mut pass = 0usize;
    let mut fail = 0usize;
    let mut skip = 0usize;
    let mut rows: Vec<Row> = Vec::new();
    for t in EXE_SELFTESTS {
        if !want_all && !filters.contains(&t.name) {
            continue;
        }
        let Some(path) = find_exe(t.exe) else {
            skip += 1;
            let detail = format!("{} not found", t.exe);
            if !json_mode {
                say(&format!("{}: SKIP — {detail}", t.name));
            }
            rows.push(Row { name: t.name, exe: t.exe, status: "skip", duration_ms: 0, what: t.what, detail });
            continue;
        };
        let (outcome, duration_ms, stderr_tail) = run_one(&path, t.args);
        match outcome {
            Ok(true) => {
                pass += 1;
                let detail = path.display().to_string();
                if !json_mode {
                    say(&format!("{}: PASS — {} ({detail})", t.name, t.what));
                }
                rows.push(Row { name: t.name, exe: t.exe, status: "pass", duration_ms, what: t.what, detail });
            }
            Ok(false) => {
                fail += 1;
                let detail = if stderr_tail.is_empty() {
                    path.display().to_string()
                } else {
                    format!("{}: {stderr_tail}", path.display())
                };
                if !json_mode {
                    say(&format!("{}: FAIL — {} ({detail})", t.name, t.what));
                }
                rows.push(Row { name: t.name, exe: t.exe, status: "fail", duration_ms, what: t.what, detail });
            }
            Err(e) => {
                fail += 1;
                let detail = if stderr_tail.is_empty() { e } else { format!("{e}: {stderr_tail}") };
                if !json_mode {
                    say(&format!("{}: FAIL ({detail}) — {}", t.name, t.what));
                }
                rows.push(Row { name: t.name, exe: t.exe, status: "fail", duration_ms, what: t.what, detail });
            }
        }
    }
    if pass + fail + skip == 0 {
        if json_mode {
            let mut out = String::from("{\"ok\":false,\"error\":\"no such selftest\",\"known\":[");
            for (i, t) in EXE_SELFTESTS.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_escape(&mut out, t.name);
            }
            out.push_str("]}");
            say(&out);
        } else {
            let known = EXE_SELFTESTS.iter().map(|t| t.name).collect::<Vec<_>>().join(", ");
            say(&format!("no such selftest; known names: {known} (or `all`)"));
        }
        return 2;
    }
    if json_mode {
        say(&format_json(pass, fail, skip, &rows));
    } else {
        say(&format!("selftest: {pass} pass, {fail} fail, {skip} skip"));
    }
    if fail == 0 {
        0
    } else {
        1
    }
}

fn read_tail(path: &PathBuf) -> String {
    let raw = fs::read_to_string(path).unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.chars().count() <= DETAIL_MAX {
        return trimmed.to_string();
    }
    trimmed.chars().rev().take(DETAIL_MAX).collect::<String>().chars().rev().collect()
}

/// Spawns the selftest and waits bounded: a wedged encoder must not wedge the harness. Ok(true) = exit 0.
fn run_one(path: &PathBuf, args: &'static [&'static str]) -> (Result<bool, String>, u64, String) {
    let started = Instant::now();
    let err_path = std::env::temp_dir().join(format!("winrust-selftest-err-{}-{}.txt", std::process::id(), started.elapsed().as_nanos()));
    let stderr = fs::File::create(&err_path).map(Stdio::from).unwrap_or_else(|_| Stdio::null());
    let mut child = match Command::new(path).args(args).stdout(Stdio::null()).stderr(stderr).creation_flags(CREATE_NO_WINDOW).spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = fs::remove_file(&err_path);
            return (Err(e.to_string()), started.elapsed().as_millis() as u64, String::new());
        }
    };
    let deadline = started + DEADLINE;
    let res = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s.success()),
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("timed out".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => break Err(e.to_string()),
        }
    };
    let tail = if matches!(res, Ok(true)) { String::new() } else { read_tail(&err_path) };
    let _ = fs::remove_file(&err_path);
    (res, started.elapsed().as_millis() as u64, tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_covers_the_selftests_the_exes_ship() {
        assert!(EXE_SELFTESTS.iter().all(|t| !t.args.is_empty()), "every row carries its flag");
        assert!(EXE_SELFTESTS.iter().any(|t| t.args == ["--record-selftest", "monitor"]), "the monitor path is in the harness");
        assert!(EXE_SELFTESTS.iter().any(|t| t.args == ["--record-selftest", "window"]), "the window path is in the harness");
        assert!(EXE_SELFTESTS.iter().any(|t| t.name == "photoview"), "photoview is in the harness");
        assert!(EXE_SELFTESTS.iter().any(|t| t.name == "rs-shell"), "rs-shell is in the harness");
        assert!(EXE_SELFTESTS.iter().any(|t| t.name == "shortcuts"), "shortcuts is in the harness");
        assert!(EXE_SELFTESTS.iter().any(|t| t.name == "taskmgr-snapshot"), "taskmgr-snapshot is in the harness");
        let mut names: Vec<_> = EXE_SELFTESTS.iter().map(|t| t.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), EXE_SELFTESTS.len(), "selftest names are unique filters");
    }

    #[test]
    fn json_escape_handles_special_chars() {
        let mut out = String::new();
        json_escape(&mut out, "a\"b\\c\nd\te\x07");
        assert_eq!(out, "\"a\\\"b\\\\c\\nd\\te\\u0007\"");
    }

    #[test]
    fn an_unknown_filter_answers_with_the_known_names() {
        let mut out = Vec::new();
        let mut say = |s: &str| out.push(s.to_string());
        let code = run(&["nope"], &mut say);
        assert_eq!(code, 2, "an unknown name is a usage error, not a pass");
        assert!(out.iter().any(|l| l.contains("known names:")), "the known names are listed: {out:?}");
    }

    #[test]
    fn an_unknown_filter_in_json_mode_emits_valid_error_object() {
        let mut out = Vec::new();
        let mut say = |s: &str| out.push(s.to_string());
        let code = run(&["nope", "--json"], &mut say);
        assert_eq!(code, 2);
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("\"ok\":false"), "missing ok:false in {}", out[0]);
        assert!(out[0].contains("\"known\":["), "missing known list in {}", out[0]);
    }
}
