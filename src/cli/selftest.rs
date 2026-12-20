//! `plugin-launcher selftest [capture|taskmgr|...]`: runs the exe selftests the workspace ships in one
//! command — the CI-friendly proof that the shipped binaries actually work on this machine, aggregated
//! into one table and one exit code. Each exe already carries its own `--*-selftest`; this harness finds
//! them (dev tree, payload\, installed) and runs them one by one. A missing exe is a SKIP, not a failure;
//! anything non-zero is a FAIL; a hung selftest is killed at the deadline and fails.
use std::{os::windows::process::CommandExt, path::PathBuf, process::Command, time::{Duration, Instant}};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DEADLINE: Duration = Duration::from_secs(120);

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
    ExeSelftest { name: "taskmgr", exe: "Task manager.exe", args: &["--diag-selftest"], what: "the inspector data paths (token, handles, GPU) answer headless" },
];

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

/// Runs the requested selftests (no names = all), reports each row, returns 0 when none failed.
pub(crate) fn run(names: &[&str], say: &mut dyn FnMut(&str)) -> i32 {
    let want_all = names.is_empty() || names.contains(&"all");
    let mut pass = 0usize;
    let mut fail = 0usize;
    let mut skip = 0usize;
    for t in EXE_SELFTESTS {
        if !want_all && !names.contains(&t.name) {
            continue;
        }
        let Some(path) = find_exe(t.exe) else {
            skip += 1;
            say(&format!("{}: SKIP — {} not found", t.name, t.exe));
            continue;
        };
        let outcome = run_one(&path, t.args);
        match outcome {
            Ok(true) => {
                pass += 1;
                say(&format!("{}: PASS — {} ({})", t.name, t.what, path.display()));
            }
            Ok(false) => {
                fail += 1;
                say(&format!("{}: FAIL — {} ({})", t.name, t.what, path.display()));
            }
            Err(e) => {
                fail += 1;
                say(&format!("{}: FAIL ({e}) — {}", t.name, t.what));
            }
        }
    }
    if pass + fail + skip == 0 {
        let names = EXE_SELFTESTS.iter().map(|t| t.name).collect::<Vec<_>>().join(", ");
        say(&format!("no such selftest; known names: {names} (or `all`)"));
        return 2;
    }
    say(&format!("selftest: {pass} pass, {fail} fail, {skip} skip"));
    if fail == 0 {
        0
    } else {
        1
    }
}

/// Spawns the selftest and waits bounded: a wedged encoder must not wedge the harness. Ok(true) = exit 0.
fn run_one(path: &PathBuf, args: &'static [&'static str]) -> Result<bool, String> {
    let mut child = Command::new(path).args(args).creation_flags(CREATE_NO_WINDOW).spawn().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + DEADLINE;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Ok(s.success()),
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("timed out".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_covers_the_selftests_the_exes_ship() {
        assert!(EXE_SELFTESTS.iter().all(|t| !t.args.is_empty()), "every row carries its flag");
        assert!(EXE_SELFTESTS.iter().any(|t| t.args == ["--record-selftest", "monitor"]), "the monitor path is in the harness");
        let mut names: Vec<_> = EXE_SELFTESTS.iter().map(|t| t.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), EXE_SELFTESTS.len(), "selftest names are unique filters");
    }

    #[test]
    fn an_unknown_filter_answers_with_the_known_names() {
        let mut out = Vec::new();
        let mut say = |s: &str| out.push(s.to_string());
        let code = run(&["nope"], &mut say);
        assert_eq!(code, 2, "an unknown name is a usage error, not a pass");
        assert!(out.iter().any(|l| l.contains("known names:")), "the known names are listed: {out:?}");
    }
}
