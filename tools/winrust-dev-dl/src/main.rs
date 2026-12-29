#![windows_subsystem = "windows"]
//! Dedicated `asInvoker` helper for unelevated Git Credential Manager (GCM) downloads of Developer builds.
//! Launched de-elevated by standalone `WinRust Updater.exe` so GCM never executes in elevated or SYSTEM contexts.
use std::{path::Path, process::exit};
use winrust_common::{
    dev_updates::{
        Arch, AuthMode, DevError, SystemCmdRunner, WinHttpClient, current_auth_context,
        download_and_verify, find_build_by_ids, gcm_missing_spec, gcm_signin_spec, request_token,
    },
    dialog::{BTN_PRIMARY, ask},
    install::{dev_downloads_dir, write_atomic},
};

const GIT_URL: &str = "https://git-scm.com/download/win";

fn parse_args(args: &[String]) -> Option<(u64, u64)> {
    match args {
        [flag, rid, aid] if flag == "--dev-download" => {
            let r = rid.parse::<u64>().ok().filter(|&n| n > 0)?;
            let a = aid.parse::<u64>().ok().filter(|&n| n > 0)?;
            Some((r, a))
        }
        _ => None,
    }
}

fn format_status(done: bool, ok: bool, run_id: u64, artifact_id: u64, zip: Option<&Path>, sha: Option<&str>, err: Option<&str>) -> String {
    let clean = |s: &str| s.replace(['\r', '\n'], " ");
    format!(
        "done={}\nok={}\nrun_id={run_id}\nartifact_id={artifact_id}\nzip={}\ncommit={}\nerror={}\n",
        u8::from(done),
        u8::from(ok),
        zip.map(|p| clean(&p.to_string_lossy())).unwrap_or_default(),
        sha.map(clean).unwrap_or_default(),
        err.map(clean).unwrap_or_default(),
    )
}

struct StatusGuard {
    path: std::path::PathBuf,
    run_id: u64,
    artifact_id: u64,
    finished: bool,
}
impl StatusGuard {
    fn start(dir: &Path, run_id: u64, artifact_id: u64) -> Self {
        let path = dir.join("last-download-status.txt");
        let _ = write_atomic(&path, &format_status(false, false, run_id, artifact_id, None, None, None));
        Self { path, run_id, artifact_id, finished: false }
    }
    fn ok(&mut self, zip: &Path, sha: &str) {
        self.finished = true;
        let _ = write_atomic(&self.path, &format_status(true, true, self.run_id, self.artifact_id, Some(zip), Some(sha), None));
    }
    fn err(&mut self, msg: &str) {
        self.finished = true;
        let _ = write_atomic(&self.path, &format_status(true, false, self.run_id, self.artifact_id, None, None, Some(msg)));
    }
}
impl Drop for StatusGuard {
    fn drop(&mut self) {
        if !self.finished {
            let _ = write_atomic(&self.path, &format_status(true, false, self.run_id, self.artifact_id, None, None, Some("Download interrupted")));
        }
    }
}

fn main() {
    winrust_common::launch::trust_env();
    let args: Vec<String> = winrust_common::launch::args().skip(1).collect();
    let Some((run_id, artifact_id)) = parse_args(&args) else { exit(2); };
    let dir = dev_downloads_dir();
    let mut status = StatusGuard::start(&dir, run_id, artifact_id);
    if let Err(e) = current_auth_context() {
        status.err(&e.message());
        exit(1);
    }
    let Some(arch) = Arch::current() else {
        status.err(&DevError::UnsupportedArch.message());
        exit(1);
    };
    let build = match find_build_by_ids(arch, run_id, artifact_id, &WinHttpClient) {
        Ok(b) => b,
        Err(e) => { status.err(&e.message()); exit(1); }
    };
    let runner = SystemCmdRunner;
    let tok = match request_token(AuthMode::ExistingOnly, &runner) {
        Ok(t) => Ok(t),
        Err(DevError::AuthRequired) => {
            if ask(std::ptr::null_mut(), &gcm_signin_spec()) == BTN_PRIMARY {
                request_token(AuthMode::AllowInteractive, &runner)
            } else {
                Err(DevError::AuthCancelled)
            }
        }
        Err(e) => Err(e),
    };
    match tok {
        Ok(t) => match download_and_verify(&build, &dir, &WinHttpClient, &t) {
            Ok(art) => {
                let marker = dir.join("last-download.txt");
                let body = format!("{}\n{}\n{}\n{}\n", art.zip_path.display(), build.commit_sha, build.run_id, build.artifact_id);
                let _ = write_atomic(&marker, &body);
                status.ok(&art.zip_path, &build.commit_sha);
                exit(0);
            }
            Err(e) => { status.err(&e.message()); exit(1); }
        },
        Err(DevError::AuthCancelled) => {
            status.err(&DevError::AuthCancelled.message());
            exit(2);
        }
        Err(e) => {
            if matches!(e, DevError::GitMissing | DevError::GcmMissing)
                && ask(std::ptr::null_mut(), &gcm_missing_spec(matches!(e, DevError::GitMissing))) == BTN_PRIMARY
            {
                let _ = winrust_common::launch::url(GIT_URL);
            }
            status.err(&e.message());
            exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_strict_dev_download_args() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert_eq!(parse_args(&s(&["--dev-download", "42", "99"])), Some((42, 99)));
        assert_eq!(parse_args(&s(&["--dev-download", "0", "99"])), None);
        assert_eq!(parse_args(&s(&["--dev-download", "42", "0"])), None);
        assert_eq!(parse_args(&s(&["--other", "42", "99"])), None);
        assert_eq!(parse_args(&s(&["--dev-download", "42"])), None);
    }

    #[test]
    fn status_format_sanitizes_newlines() {
        let out = format_status(true, false, 10, 20, None, None, Some("line1\nline2"));
        assert!(out.contains("done=1\nok=0\nrun_id=10\nartifact_id=20\n"));
        assert!(out.contains("error=line1 line2\n"));
    }
}
