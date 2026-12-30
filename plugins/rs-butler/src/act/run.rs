//! Starting other programs: hidden, with a time limit, and with their last output kept. One place for every child the butler
//! runs, so none of them gets a console window or outlives its welcome.
use std::{
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_NEW_PROCESS_GROUP};

/// What a child did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ran {
    pub ok: bool,
    /// Its exit code; None when it was ended by the time limit or never started.
    pub code: Option<i32>,
    /// The last of what it printed, stdout then stderr.
    pub out: String,
}

const KEPT: usize = 2000;

/// Runs `exe` with `args`, hidden, and waits no longer than `timeout`: then the child is killed and `code` is None.
pub fn wait(exe: &Path, args: &[&str], timeout: Duration) -> Result<Ran, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
    let (tx, rx) = mpsc::channel();
    let mut text = String::new();
    // Each pipe has its own reader: a child writing to one while the other fills would otherwise wait forever.
    let out = child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>);
    let err = child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>);
    for pipe in [out, err].into_iter().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || tx.send(read_all(pipe)));
    }
    drop(tx);
    for _ in 0..2 {
        if let Ok(part) = rx.recv_timeout(Duration::from_secs(2)) {
            text.push_str(&part);
        }
    }
    let mut ended: Option<Option<i32>> = None;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                ended = Some(status.code());
                break;
            }
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("{}: {e}", exe.display())),
        }
    }
    let tail: String = text.chars().rev().take(KEPT).collect::<Vec<_>>().into_iter().rev().collect();
    Ok(Ran { ok: ended.is_some_and(|c| c == Some(0)), code: ended.flatten(), out: tail.trim().to_string() })
}

/// Up to a megabyte of what a pipe gives, as text.
fn read_all(mut pipe: Box<dyn Read + Send>) -> String {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n) = pipe.read(&mut buf) {
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        if bytes.len() > 1 << 20 {
            break; // a chatty child: enough
        }
    }
    winrust_common::oem_to_utf8(&bytes)
}

/// Starts a program and does not wait for it. `raw_args` is passed to it exactly as typed (the quoting is the owner's).
pub fn spawn(exe: &Path, raw_args: &str) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    if !raw_args.is_empty() {
        cmd.raw_arg(raw_args);
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("{}: {e}", exe.display()))
}

/// A command line as typed in a rule: `"C:\Program Files\x.exe" -a b` or `robocopy C:\D D:\D`. A bare name is looked up in
/// System32 first (Windows' own tools), then left to the PATH. Paths with spaces need the quotes.
pub fn command_line(line: &str) -> (PathBuf, String) {
    let line = line.trim();
    let (exe, args) = if let Some(rest) = line.strip_prefix('"') {
        match rest.find('"') {
            Some(i) => (rest[..i].to_string(), rest[i + 1..].trim_start().to_string()),
            None => (rest.to_string(), String::new()),
        }
    } else {
        match line.find(' ') {
            Some(i) => (line[..i].to_string(), line[i + 1..].to_string()),
            None => (line.to_string(), String::new()),
        }
    };
    let path = if exe.contains(['\\', '/']) || exe.contains('.') {
        PathBuf::from(&exe)
    } else {
        let system = winrust_common::sys_exe(&format!("{exe}.exe"));
        if system.is_file() {
            system
        } else {
            PathBuf::from(&exe)
        }
    };
    (path, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_split_at_the_quotes_or_the_first_space() {
        let (exe, args) = command_line(r#""C:\Program Files\x.exe" -a "b c""#);
        assert_eq!((exe, args.as_str()), (PathBuf::from(r"C:\Program Files\x.exe"), r#"-a "b c""#));
        assert_eq!(command_line("robocopy C:\\D D:\\D"), (winrust_common::sys_exe("robocopy.exe"), "C:\\D D:\\D".to_string()));
        assert!(command_line("robocopy C:\\D D:\\D").0.is_file(), "System32's robocopy");
        assert_eq!(command_line("no-such-tool-xyz /x"), (PathBuf::from("no-such-tool-xyz"), "/x".to_string()));
        assert_eq!(command_line(" C:\\a.exe "), (PathBuf::from("C:\\a.exe"), String::new()));
        assert_eq!(command_line("C:\\a b.exe"), (PathBuf::from("C:\\a"), "b.exe".to_string()), "unquoted: the first space wins");
    }

    #[test]
    fn a_child_is_waited_for_and_its_output_kept() {
        let cmd = winrust_common::sys_exe("cmd.exe");
        let r = wait(&cmd, &["/c", "echo hello & echo err 1>&2 & exit 3"], Duration::from_secs(10)).unwrap();
        assert_eq!((r.ok, r.code), (false, Some(3)));
        assert!(r.out.contains("hello") && r.out.contains("err"), "{}", r.out);
        let r = wait(&cmd, &["/c", "exit 0"], Duration::from_secs(10)).unwrap();
        assert!(r.ok);
        let r = wait(&cmd, &["/c", "ping -n 6 127.0.0.1"], Duration::from_millis(500)).unwrap();
        assert_eq!((r.ok, r.code), (false, None), "ended by the time limit");
        assert!(wait(Path::new(r"C:\no\such\x.exe"), &[], Duration::from_secs(1)).is_err());
    }
}
