use super::gcm::{detect_gcm_with_context, is_gcm_helper, request_token_with_context};
use super::winhttp::{DownloadStep, classify_download_response};
use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::sync::Mutex;

struct MockRunner {
    replies: HashMap<String, Result<CmdOutput, std::io::ErrorKind>>,
    seen_calls: Mutex<Vec<(String, Option<String>)>>,
}

impl MockRunner {
    fn with_working_gcm() -> Self {
        let mut r = HashMap::new();
        r.insert("git --version".into(), Ok(CmdOutput { success: true, code: Some(0), stdout: b"git version 2.54.0.windows.1\n".to_vec(), stderr: String::new() }));
        r.insert("git credential-manager --version".into(), Ok(CmdOutput { success: true, code: Some(0), stdout: b"2.7.3\n".to_vec(), stderr: String::new() }));
        r.insert("git config --get-all credential.helper".into(), Ok(CmdOutput { success: true, code: Some(0), stdout: b"manager\n".to_vec(), stderr: String::new() }));
        Self { replies: r, seen_calls: Mutex::new(Vec::new()) }
    }
}

impl CmdRunner for MockRunner {
    fn run(&self, program: &str, args: &[&str], _stdin_data: Option<&[u8]>, gcm_interactive: Option<&str>) -> Result<CmdOutput, std::io::Error> {
        let key = format!("{program} {}", args.join(" "));
        self.seen_calls.lock().unwrap().push((key.clone(), gcm_interactive.map(str::to_string)));
        match self.replies.get(&key) {
            Some(Ok(o)) => Ok(o.clone()),
            Some(Err(k)) => Err(std::io::Error::from(*k)),
            None => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
        }
    }
}

#[test]
fn context_evaluation_fails_closed_on_unknown_system_or_elevated() {
    assert_eq!(eval_auth_context(Some(false), Some(false)), Ok(AuthContext { is_elevated: false, is_system: false }));
    assert_eq!(eval_auth_context(Some(true), Some(false)), Err(DevError::ElevatedContextBlocked));
    assert_eq!(eval_auth_context(Some(false), Some(true)), Err(DevError::SystemContextBlocked));
    assert!(matches!(eval_auth_context(None, Some(false)), Err(DevError::AuthContextUnknown(_))));
    assert!(matches!(eval_auth_context(Some(false), None), Err(DevError::AuthContextUnknown(_))));
    assert!(matches!(eval_auth_context(None, None), Err(DevError::AuthContextUnknown(_))));
}

#[test]
fn helper_restriction_blocks_unrelated_helpers_and_allows_reset_to_gcm() {
    let user_ok = Ok(AuthContext { is_elevated: false, is_system: false });
    assert_eq!(active_credential_helpers("manager\n"), vec!["manager"]);
    assert_eq!(active_credential_helpers("store\n\nmanager\n"), vec!["manager"]);
    assert_eq!(active_credential_helpers("store\nmanager\n"), vec!["store", "manager"]);
    for ok in ["manager", "manager-core", "git-credential-manager", "\"C:/Program Files/Git/mingw64/bin/git-credential-manager.exe\" --no-ui", "!/usr/bin/git-credential-manager-core"] {
        assert!(is_gcm_helper(ok), "should allow: {ok}");
    }
    for bad in ["store", "manager-fake", "!/path/git-credential-manager-fake", "!/evil.exe git-credential-manager.exe", "\"/tmp/not-gcm.exe\" git-credential-manager"] {
        assert!(!is_gcm_helper(bad), "should reject: {bad}");
    }

    let mut mixed = MockRunner::with_working_gcm();
    mixed.replies.insert("git config --get-all credential.helper".into(), Ok(CmdOutput { success: true, code: Some(0), stdout: b"store\nmanager\n".to_vec(), stderr: String::new() }));
    assert_eq!(detect_gcm_with_context(user_ok.clone(), &mixed), Err(DevError::GcmMissing));

    let mut fake = MockRunner::with_working_gcm();
    fake.replies.insert("git config --get-all credential.helper".into(), Ok(CmdOutput { success: true, code: Some(0), stdout: b"!/path/git-credential-manager-fake\n".to_vec(), stderr: String::new() }));
    assert_eq!(detect_gcm_with_context(user_ok.clone(), &fake), Err(DevError::GcmMissing));

    let mut url_override = MockRunner::with_working_gcm();
    url_override.replies.insert("git config --get-all credential.https://github.com.helper".into(), Ok(CmdOutput { success: true, code: Some(0), stdout: b"store\n".to_vec(), stderr: String::new() }));
    assert_eq!(detect_gcm_with_context(user_ok.clone(), &url_override), Err(DevError::GcmMissing));

    let mut reset_to_gcm = MockRunner::with_working_gcm();
    reset_to_gcm.replies.insert("git config --get-all credential.helper".into(), Ok(CmdOutput { success: true, code: Some(0), stdout: b"store\n\nmanager\n".to_vec(), stderr: String::new() }));
    assert!(detect_gcm_with_context(user_ok, &reset_to_gcm).is_ok());
}

#[test]
fn gcm_uses_direct_subcommand_redacts_debug_and_maps_cancel() {
    let user_ok = Ok(AuthContext { is_elevated: false, is_system: false });
    for blocked in [Err(DevError::AuthContextUnknown("fail".into())), Err(DevError::ElevatedContextBlocked), Err(DevError::SystemContextBlocked)] {
        let runner = MockRunner::with_working_gcm();
        assert_eq!(detect_gcm_with_context(blocked.clone(), &runner).err(), blocked.clone().err());
        assert_eq!(request_token_with_context(AuthMode::AllowInteractive, blocked.clone(), &runner).err(), blocked.err());
        assert!(runner.seen_calls.lock().unwrap().is_empty());
    }

    let missing_git = MockRunner { replies: HashMap::new(), seen_calls: Mutex::new(Vec::new()) };
    assert_eq!(detect_gcm_with_context(user_ok.clone(), &missing_git), Err(DevError::GitMissing));

    let mut fail_auth = MockRunner::with_working_gcm();
    fail_auth.replies.insert("git credential-manager get".into(), Ok(CmdOutput { success: false, code: Some(1), stdout: Vec::new(), stderr: "cancelled".into() }));
    assert_eq!(request_token_with_context(AuthMode::ExistingOnly, user_ok.clone(), &fail_auth).err(), Some(DevError::AuthRequired));
    assert_eq!(request_token_with_context(AuthMode::AllowInteractive, user_ok.clone(), &fail_auth).err(), Some(DevError::AuthCancelled));
    let calls = fail_auth.seen_calls.lock().unwrap();
    assert!(calls.contains(&("git credential-manager get".into(), Some("never".into()))));
    assert!(calls.contains(&("git credential-manager get".into(), Some("always".into()))));
    assert!(!calls.iter().any(|(c, _)| c == "git credential fill"));
    drop(calls);

    let out = CmdOutput { success: true, code: Some(0), stdout: b"password=gho_top_secret\n".to_vec(), stderr: "stderr_secret".into() };
    let out_dbg = format!("{out:?}");
    assert!(!out_dbg.contains("top_secret") && !out_dbg.contains("stderr_secret") && out_dbg.contains("[redacted]"));

    let mut ok_auth = MockRunner::with_working_gcm();
    ok_auth.replies.insert("git credential-manager get".into(), Ok(out));
    let tok = request_token_with_context(AuthMode::ExistingOnly, user_ok, &ok_auth).unwrap();
    assert_eq!(format!("{tok:?}"), "Token([redacted])");
}

#[test]
fn replacement_failure_preserves_existing_file_content() {
    let dir = std::env::temp_dir().join(format!("winrust-devdl-keep-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let existing = dir.join("WinRust-x64-aaaaaaa-run4306.zip");
    fs::write(&existing, b"previous-verified-bytes").unwrap();
    // Lock existing file without FILE_SHARE_DELETE so rename fails on Windows.
    use std::os::windows::fs::OpenOptionsExt;
    let lock = fs::OpenOptions::new().read(true).share_mode(1).open(&existing).unwrap();
    let mut cur = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cur);
        zw.start_file("plugin-launcher.exe", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zw, b"new-installer").unwrap();
        zw.finish().unwrap();
    }
    let bytes = cur.into_inner();
    struct FixedHttp(Vec<u8>);
    impl HttpClient for FixedHttp {
        fn get_json(&self, _: &str) -> Result<HttpResponse, DevError> { Err(DevError::NotFound) }
        fn download_artifact(&self, _: &str, _: &Token, _: u64, dst: &mut dyn std::io::Write) -> Result<u64, DevError> {
            dst.write_all(&self.0).unwrap();
            Ok(self.0.len() as u64)
        }
    }
    let build = DevBuild {
        run_id: 1,
        run_number: 4306,
        commit_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        arch: Arch::X64,
        artifact_id: 10,
        artifact_name: "WinRust".into(),
        size_bytes: bytes.len() as u64,
        sha256: hex_lower(&Sha256::digest(&bytes)),
        download_url: "https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/10/zip".into(),
        expires_at: None,
    };
    let tok = Token::new(b"gho_dummy".to_vec()).unwrap();
    assert!(matches!(download_and_verify(&build, &dir, &FixedHttp(bytes), &tok), Err(DevError::Io(_))));
    drop(lock);
    assert_eq!(fs::read(&existing).unwrap(), b"previous-verified-bytes");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn winhttp_redirect_classification_and_auth_stripping() {
    let loc = |u: &str| vec![("Location".to_string(), u.to_string())];
    let blob = "https://productionresultssa3.blob.core.windows.net/a/b.zip?sig=1";
    assert!(should_send_auth(0, "api.github.com"));
    match classify_download_response(0, 302, &loc(blob), "") {
        DownloadStep::Redirect(next) => {
            assert_eq!(next.host, "productionresultssa3.blob.core.windows.net");
            assert!(!should_send_auth(1, &next.host));
        }
        other => panic!("expected redirect, got {other:?}"),
    }
    for st in [301u16, 303, 307, 308] {
        assert!(matches!(classify_download_response(1, st, &loc("https://objects.githubusercontent.com/x"), ""), DownloadStep::Redirect(_)));
    }
    assert!(!should_send_auth(1, "api.github.com"));
    assert_eq!(classify_download_response(2, 200, &[], ""), DownloadStep::Done);
    assert!(matches!(classify_download_response(MAX_REDIRECTS, 302, &loc(blob), ""), DownloadStep::Error(DevError::InvalidRedirect(_))));
    assert!(matches!(classify_download_response(0, 302, &[], ""), DownloadStep::Error(DevError::InvalidRedirect(_))));
    assert!(matches!(classify_download_response(0, 302, &loc("http://objects.githubusercontent.com/x"), ""), DownloadStep::Error(DevError::InvalidRedirect(_))));
    assert!(matches!(classify_download_response(0, 302, &loc("https://example.com/x.zip"), ""), DownloadStep::Error(DevError::InvalidRedirect(_))));
    assert_eq!(classify_download_response(0, 403, &[], "forbidden"), DownloadStep::Error(DevError::Forbidden("forbidden".into())));
    assert_eq!(classify_download_response(0, 410, &[], ""), DownloadStep::Error(DevError::Expired));
}

#[test]
#[ignore]
fn live_winhttp_download() {
    let arch = Arch::current().unwrap();
    let http = WinHttpClient;
    let build = discover_latest(arch, &http).unwrap();
    println!("DISCOVERED run_number={} run_id={} commit={} artifact={} id={} size={}",
        build.run_number, build.run_id, build.short_sha(), build.artifact_name, build.artifact_id, build.size_bytes);
    let token = request_token(AuthMode::ExistingOnly, &SystemCmdRunner).unwrap();
    let dir = std::env::temp_dir().join(format!("winrust-live-winhttp-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    struct Clean(std::path::PathBuf);
    impl Drop for Clean { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    let _clean = Clean(dir.clone());
    let art = download_and_verify(&build, &dir, &http, &token).unwrap();
    println!("VERIFIED zip={} installer={} bytes={} installer_sha256={}",
        art.zip_path.file_name().unwrap().to_string_lossy(), art.installer_name, art.installer_bytes, art.installer_sha256);
    assert!(art.zip_path.is_file());
    assert_eq!(art.installer_name, INSTALLER_ENTRY);
    drop(_clean);
    assert!(!dir.exists());
    println!("CLEANED=true");
}
