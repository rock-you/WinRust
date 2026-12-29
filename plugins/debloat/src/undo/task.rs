use super::task_is_missing;
use crate::probe::{output, ps_with, summary, task_enabled_with};
use std::{io::{self, Write}, process::Output};

pub(super) fn enable(name: &str) -> bool {
    enable_with(name, output, &mut io::stderr())
}

// A failed /change is harmless if either of the two existing probes confirms success.
// Keep errors local until both have run. Never log the XML or the PowerShell command.
fn enable_with(name: &str, mut execute: impl FnMut(&str, &[&str]) -> io::Result<Output>, errors: &mut impl Write) -> bool {
    let mut failures = Vec::new();
    let mut run = |prog: &str, args: &[&str]| {
        let result = execute(prog, args);
        let (ok, stdout) = summary(&result);
        if !ok {
            let stage = if prog == "schtasks.exe" { args[0] } else { "GetTask" };
            let detail = match result {
                Ok(o) => {
                    let stderr = String::from_utf8(o.stderr).unwrap_or_else(|e| winrust_common::oem_to_utf8(e.as_bytes()));
                    let code = o.status.code().map_or_else(|| "?".into(), |n| n.to_string());
                    format!("exit={code} stderr={}", stderr.trim())
                }
                Err(e) => format!("spawn={e}"),
            };
            failures.push(format!("{prog} {stage} {}", one_line(&detail)));
        }
        (ok, stdout)
    };
    if run("schtasks.exe", &["/change", "/tn", name, "/enable"]).0
        || task_enabled_with(name, &mut run) == Some(true)
        || task_is_missing(name, |script| ps_with(script, run))
    {
        return true;
    }
    // A closed stderr must not interrupt the rest of the journal.
    let _ = writeln!(errors, "task|{} | {}", one_line(name), failures.join(" | "));
    false
}

fn one_line(text: &str) -> String {
    let mut line = text.replace(char::is_control, " ");
    if line.len() > 1024 {
        line.truncate(line.floor_char_boundary(1024));
        line.push('…');
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::ExitStatusExt, process::ExitStatus};

    const TASK: &str = r"\Vendor\Appraiser Exp";

    fn child(code: u32, stdout: &str, stderr: &str) -> io::Result<Output> {
        Ok(Output { status: ExitStatus::from_raw(code), stdout: stdout.into(), stderr: stderr.into() })
    }

    fn simulate(results: Vec<io::Result<Output>>) -> (bool, String) {
        let mut calls = results.into_iter();
        let mut errors = Vec::new();
        let ok = enable_with(TASK, |_, _| calls.next().expect("unexpected command"), &mut errors);
        assert!(calls.next().is_none());
        (ok, String::from_utf8(errors).unwrap())
    }

    #[test]
    fn successful_enable_or_confirmed_recovery_is_silent() {
        let denied = || child(5, "", "denied");
        for results in [
            vec![child(0, "", "")],
            vec![denied(), child(0, "<Settings><Enabled>true</Enabled></Settings>", "")],
            vec![denied(), child(1, "", "missing"), child(0, "absent\r\n", "")],
        ] {
            assert_eq!(simulate(results), (true, String::new()));
        }
    }

    #[test]
    fn failed_enable_reports_each_failed_command_without_its_stdout() {
        let (ok, error) = simulate(vec![
            child(5, "", "拒绝访问\r\n"),
            child(1722, "private XML", "RPC unavailable"),
            child(1, "absent", "0x80070005"),
        ]);
        assert!(!ok);
        assert!(error.contains(TASK));
        assert!(error.contains("schtasks.exe /change exit=5 stderr=拒绝访问"));
        assert!(error.contains("schtasks.exe /query exit=1722 stderr=RPC unavailable"));
        assert!(error.contains("powershell.exe GetTask exit=1 stderr=0x80070005"));
        assert!(!error.contains("private XML"));
    }

    #[test]
    fn non_utf8_stderr_uses_the_windows_oem_decoder() {
        let bytes = b"ERROR: \xbe\xdc\xbe\xf8\xb7\xc3\xce\xca";
        let mut denied = child(5, "", "").unwrap();
        denied.stderr = bytes.to_vec();
        let (ok, error) = simulate(vec![Ok(denied), child(1, "", ""), child(0, "", "")]);
        assert!(!ok);
        assert!(error.contains(&format!("exit=5 stderr={}", winrust_common::oem_to_utf8(bytes))));
    }

    #[test]
    fn disabled_task_keeps_the_original_error_and_bounds_multiline_text() {
        let (ok, error) = simulate(vec![
            child(7, "", &format!("first\nsecond {}", "错".repeat(1024))),
            child(0, "<Settings><Enabled>false</Enabled></Settings>", ""),
            child(0, "", ""),
        ]);
        assert!(!ok);
        assert!(error.contains("exit=7 stderr=first second"));
        assert_eq!(error.lines().count(), 1);
        assert!(error.trim_end().ends_with('…') && error.len() < 1100);
    }

    #[test]
    fn launch_failure_is_distinct_from_a_child_exit_with_empty_stderr() {
        let (ok, error) = simulate(vec![Err(io::Error::from_raw_os_error(2)), child(1, "", ""), child(0, "", "")]);
        assert!(!ok);
        assert!(error.contains(&format!("spawn={}", io::Error::from_raw_os_error(2))));
        assert!(error.contains("/query exit=1 stderr="));
    }
}
