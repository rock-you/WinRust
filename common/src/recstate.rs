//! Screen-recording state shared by the recorder (`rust-capture --record`) and the bar (its red dot and the
//! Ctrl+Alt+R stop), through two small files in the data dir: `record.state` ("pid / started / path") and
//! `record.stop` (the stop request). Files, not a pipe: the recorder runs standalone (no pipe server) and the
//! bar reads once a second. `activate()` creates the state file exclusively, so two recorders cannot both run;
//! a recorder that dies without cleanup leaves the file behind, and the next reader notices the dead pid,
//! sweeps it and reports no recording. The stop request is honored by the recorder at the next frame boundary,
//! so the MP4 is still finalized.

use std::path::{Path, PathBuf};

/// A recording the reader can see: who records it, when it started, where the MP4 lands.
pub struct RecInfo {
    pub pid: u32,
    /// Seconds since the Unix epoch when the recording started.
    pub started: u64,
    /// The MP4 the recorder is writing.
    pub out: String,
}

#[cfg(test)]
static TEST_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
#[cfg(test)]
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(()); // tests would otherwise fight over TEST_DIR

#[cfg(not(test))]
fn dir() -> PathBuf {
    crate::config::data_dir()
}

#[cfg(test)]
fn dir() -> PathBuf {
    TEST_DIR.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(crate::config::data_dir)
}

fn state_path() -> PathBuf {
    dir().join("record.state")
}

fn stop_path() -> PathBuf {
    dir().join("record.stop")
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Marks a recording as running. `Err` when one already is (the state file is created exclusively).
pub fn activate(pid: u32, out: &Path) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir());
    let text = format!("{pid}\n{}\n{}", now(), out.display());
    match std::fs::OpenOptions::new().write(true).create_new(true).open(state_path()) {
        Ok(mut f) => {
            use std::io::Write;
            f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(stop_path()); // a leftover request must not stop the new recording
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err("a recording is already running".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Clears the state and any stop request. The recorder calls this on every exit path, panics included.
pub fn deactivate() {
    let _ = std::fs::remove_file(state_path());
    let _ = std::fs::remove_file(stop_path());
}

/// The running recording, or None. A state file whose pid is gone is stale: cleaned up here.
pub fn status() -> Option<RecInfo> {
    let text = std::fs::read_to_string(state_path()).ok()?;
    let mut lines = text.lines();
    let pid: u32 = lines.next()?.parse().ok()?;
    let started: u64 = lines.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let out = lines.next().unwrap_or("").to_string();
    if !pid_alive(pid) {
        deactivate();
        return None;
    }
    Some(RecInfo { pid, started, out })
}

/// Asks the recorder to stop: writes `record.stop`, which it checks every frame. true = one was running.
pub fn stop_request() -> bool {
    let was = status().is_some();
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(stop_path(), b""); // written even without a state file: a starting recorder honours it
    was
}

/// Whether a stop has been requested (the recorder checks this every frame).
pub fn stop_pending() -> bool {
    stop_path().exists()
}

/// false only when the process is gone: an unopenable pid means access denied (it is there, just protected —
/// a gone process gives ERROR_INVALID_PARAMETER), and an exit code of STILL_ACTIVE means it has not exited.
/// (GetExitCodeProcess, not WaitForSingleObject: QUERY_LIMITED_INFORMATION carries no SYNCHRONIZE right.)
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, STILL_ACTIVE},
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    if pid == 0 {
        return false;
    }
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return std::io::Error::last_os_error().raw_os_error() != Some(87);
    }
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(h, &mut code) } != 0;
    unsafe { CloseHandle(h) };
    ok && code == STILL_ACTIVE as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points the state files at a fresh temp dir for the duration of `f` (tests are serialized on LOCK; a
    /// poisoned lock from an earlier failure must not cascade into misleading secondary failures).
    fn with_dir(f: impl FnOnce(&Path)) {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("winrust-recstate-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        *TEST_DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(d.clone());
        f(&d);
        *TEST_DIR.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A pid whose process has already exited and been reaped.
    fn dead_pid() -> u32 {
        let mut child = std::process::Command::new("cmd").args(["/C", "exit 0"]).spawn().expect("spawn cmd");
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    #[test]
    fn activate_status_deactivate_round_trip() {
        with_dir(|_| {
            let me = std::process::id(); // live, or status() would sweep the state right back
            activate(me, Path::new(r"D:\v\a.mp4")).unwrap();
            let s = status().unwrap();
            assert_eq!(s.pid, me);
            assert_eq!(s.out, r"D:\v\a.mp4");
            assert!(s.started > 0);
            assert!(stop_request(), "a recording was running");
            assert!(stop_pending());
            deactivate();
            assert!(status().is_none());
            assert!(!stop_pending(), "deactivate clears the stop request too");
        });
    }

    #[test]
    fn a_second_recorder_is_refused_until_the_first_deactivates() {
        with_dir(|_| {
            activate(std::process::id(), Path::new("a.mp4")).unwrap();
            assert!(activate(1, Path::new("b.mp4")).is_err(), "the state file is created exclusively");
            assert!(!stop_pending(), "activate leaves no stop request behind");
            deactivate();
            assert!(activate(std::process::id(), Path::new("b.mp4")).is_ok());
            deactivate();
        });
    }

    #[test]
    fn a_dead_pid_cleans_up_and_reports_none() {
        with_dir(|_| {
            let pid = dead_pid();
            activate(pid, Path::new("x.mp4")).unwrap();
            assert!(status().is_none(), "the recorder is gone: the stale state is swept");
            assert!(!state_path().exists());
        });
    }

    #[test]
    fn stop_request_reports_whether_something_was_running() {
        with_dir(|_| {
            assert!(!stop_request(), "nothing was running");
            assert!(stop_pending(), "the request is written anyway: a starting recorder honours it");
            deactivate();
            assert!(!stop_pending());
        });
    }
}
