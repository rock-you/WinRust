use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Mutex;
use zip::{ZipWriter, write::SimpleFileOptions};

struct MockHttp {
    json_routes: HashMap<String, HttpResponse>,
    download_resp: Result<Vec<u8>, DevError>,
    download_calls: Mutex<Vec<String>>,
}

impl MockHttp {
    fn new() -> Self {
        Self { json_routes: HashMap::new(), download_resp: Err(DevError::NotFound), download_calls: Mutex::new(Vec::new()) }
    }
}

impl HttpClient for MockHttp {
    fn get_json(&self, url: &str) -> Result<HttpResponse, DevError> {
        self.json_routes.get(url).cloned().ok_or(DevError::NotFound)
    }

    fn download_artifact(&self, url: &str, _token: &Token, max_bytes: u64, dst: &mut dyn Write) -> Result<u64, DevError> {
        self.download_calls.lock().unwrap().push(url.to_string());
        let bytes = self.download_resp.clone()?;
        if bytes.len() as u64 > max_bytes {
            return Err(DevError::SizeMismatch { expected: max_bytes, actual: bytes.len() as u64 });
        }
        dst.write_all(&bytes).map_err(|e| DevError::Io(e.to_string()))?;
        Ok(bytes.len() as u64)
    }
}

fn sha_digest(bytes: &[u8]) -> (String, String) {
    let hex = hex_lower(&Sha256::digest(bytes));
    (hex.clone(), format!("sha256:{hex}"))
}

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cur = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cur);
        for &(name, data) in entries {
            zw.start_file(name, SimpleFileOptions::default()).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    cur.into_inner()
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("winrust-devdl-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn ok_json(body: String) -> HttpResponse {
    HttpResponse { status: 200, headers: Vec::new(), body: body.into_bytes() }
}

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";

#[test]
fn discovery_requires_repo_workflow_and_matching_artifact_id() {
    let zip_x64 = make_zip(&[("plugin-launcher.exe", b"mz-x64")]);
    let zip_arm = make_zip(&[("plugin-launcher.exe", b"mz-arm64")]);
    let (_, dig_x64) = sha_digest(&zip_x64);
    let (_, dig_arm) = sha_digest(&zip_arm);

    let runs_json = format!(r#"{{
        "workflow_runs": [
            {{"id": 90, "run_number": 510, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "success", "head_sha": "{SHA_C}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/90/artifacts"}},
            {{"id": 91, "run_number": 509, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "success", "path": ".github/workflows/build.yml", "head_sha": "{SHA_C}", "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/91/artifacts"}},
            {{"id": 100, "run_number": 500, "event": "pull_request", "head_branch": "main", "status": "completed", "conclusion": "success", "path": ".github/workflows/build.yml", "head_sha": "{SHA_C}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/100/artifacts"}},
            {{"id": 101, "run_number": 499, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "success", "path": ".github/workflows/build.yml", "head_sha": "{SHA_C}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "someone/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/101/artifacts"}},
            {{"id": 102, "run_number": 498, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "failure", "path": ".github/workflows/build.yml", "head_sha": "{SHA_C}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/102/artifacts"}},
            {{"id": 103, "run_number": 497, "event": "push", "head_branch": "main", "status": "in_progress", "conclusion": null, "path": ".github/workflows/build.yml", "head_sha": "{SHA_C}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/103/artifacts"}},
            {{"id": 104, "run_number": 496, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "success", "path": ".github/workflows/other.yml", "head_sha": "{SHA_C}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/104/artifacts"}},
            {{"id": 198, "run_number": 497, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "success", "path": ".github/workflows/build.yml", "head_sha": "{SHA_C}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/198/artifacts"}},
            {{"id": 199, "run_number": 496, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "success", "path": ".github/workflows/build.yml", "head_sha": "{SHA_C}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/199/artifacts"}},
            {{"id": 200, "run_number": 495, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "success", "path": ".github/workflows/build.yml", "head_sha": "{SHA_B}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/200/artifacts"}},
            {{"id": 201, "run_number": 494, "event": "push", "head_branch": "main", "status": "completed", "conclusion": "success", "path": ".github/workflows/build.yml", "head_sha": "{SHA_A}", "repository": {{"full_name": "HuhDept/WinRust"}}, "head_repository": {{"full_name": "HuhDept/WinRust"}}, "artifacts_url": "https://api.github.com/repos/HuhDept/WinRust/actions/runs/201/artifacts"}}
        ]
    }}"#);

    let arts_200 = format!(r#"{{
        "artifacts": [
            {{"id": 9001, "name": "WinRust", "expired": false, "size_in_bytes": {}, "digest": "{dig_x64}", "archive_download_url": "https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/9999/zip"}},
            {{"id": 9002, "name": "WinRust-arm64", "expired": false, "size_in_bytes": {}, "digest": "{dig_arm}", "archive_download_url": "https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/9002/zip"}}
        ]
    }}"#, zip_x64.len(), zip_arm.len());

    let arts_201 = format!(r#"{{
        "artifacts": [
            {{"id": 9010, "name": "WinRust", "expired": true, "size_in_bytes": {}, "digest": "{dig_x64}", "archive_download_url": "https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/9010/zip"}},
            {{"id": 9011, "name": "WinRust", "expired": false, "size_in_bytes": {}, "archive_download_url": "https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/9011/zip"}},
            {{"id": 9012, "name": "WinRust", "expired": false, "size_in_bytes": {}, "digest": "{dig_x64}", "archive_download_url": "https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/9012/zip"}},
            {{"id": 9003, "name": "WinRust", "expired": false, "size_in_bytes": {}, "digest": "{dig_x64}", "archive_download_url": "https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/9003/zip"}}
        ]
    }}"#, zip_x64.len(), zip_x64.len(), MAX_ARCHIVE_BYTES + 1, zip_x64.len());

    let mut http = MockHttp::new();
    http.json_routes.insert(runs_api_url(), ok_json(runs_json));
    http.json_routes.insert("https://api.github.com/repos/HuhDept/WinRust/actions/runs/198/artifacts".into(), HttpResponse { status: 410, headers: Vec::new(), body: Vec::new() });
    http.json_routes.insert("https://api.github.com/repos/HuhDept/WinRust/actions/runs/199/artifacts".into(), HttpResponse { status: 404, headers: Vec::new(), body: Vec::new() });
    http.json_routes.insert("https://api.github.com/repos/HuhDept/WinRust/actions/runs/200/artifacts".into(), ok_json(arts_200));
    http.json_routes.insert("https://api.github.com/repos/HuhDept/WinRust/actions/runs/201/artifacts".into(), ok_json(arts_201));

    let x64 = discover_latest(Arch::X64, &http).unwrap();
    assert_eq!((x64.run_number, x64.artifact_id, x64.commit_sha.as_str()), (494, 9003, SHA_A));
    let arm = discover_latest(Arch::Arm64, &http).unwrap();
    assert_eq!((arm.run_number, arm.artifact_id, arm.commit_sha.as_str()), (495, 9002, SHA_B));
    assert!(http.download_calls.lock().unwrap().is_empty());
}

#[test]
fn http_status_mapping_covers_rate_limit_auth_and_expiry() {
    assert_eq!(map_http_status(401, &[], ""), DevError::Unauthorized);
    assert_eq!(map_http_status(404, &[], ""), DevError::NotFound);
    assert_eq!(map_http_status(410, &[], ""), DevError::Expired);
    assert!(matches!(map_http_status(429, &[("Retry-After".into(), "60".into())], ""), DevError::RateLimited(Some(_))));
    assert!(matches!(map_http_status(403, &[("X-RateLimit-Remaining".into(), "0".into()), ("X-RateLimit-Reset".into(), "999".into())], ""), DevError::RateLimited(Some(_))));
    assert!(matches!(map_http_status(403, &[("X-RateLimit-Remaining".into(), "50".into())], "missing scope"), DevError::Forbidden(_)));
}

#[test]
fn http_403_truncates_multibyte_utf8_at_char_boundaries() {
    let hdrs = [("X-RateLimit-Remaining".into(), "50".into())];
    // 159 ASCII bytes + multibyte char crossing byte offset 160 (2-, 3-, and 4-byte UTF-8).
    for ch in ['é', '中', '😀'] {
        let expected = format!("{}{ch}", "a".repeat(159));
        let body = format!("{expected}tail");
        assert!(body.len() > 160 && !body.is_char_boundary(160));
        assert_eq!(map_http_status(403, &hdrs, &body), DevError::Forbidden(expected));
    }
    // Long Chinese and emoji-containing responses truncate cleanly to 160 Unicode scalar values.
    let long_zh_emoji = "權限不足😀".repeat(60);
    assert!(long_zh_emoji.chars().count() > 160);
    let expected: String = long_zh_emoji.chars().take(160).collect();
    assert_eq!(map_http_status(403, &hdrs, &long_zh_emoji), DevError::Forbidden(expected));
    // Short and exactly 160-character responses remain intact (ASCII and multibyte).
    assert_eq!(map_http_status(403, &hdrs, "denied"), DevError::Forbidden("denied".into()));
    let exact_ascii = "x".repeat(160);
    assert_eq!(map_http_status(403, &hdrs, &exact_ascii), DevError::Forbidden(exact_ascii));
    let exact_utf8 = "中".repeat(160);
    assert!(exact_utf8.len() > 160 && exact_utf8.chars().count() == 160);
    assert_eq!(map_http_status(403, &hdrs, &exact_utf8), DevError::Forbidden(exact_utf8));
    // Rate-limit detection remains unaffected even with multibyte content.
    assert_eq!(map_http_status(403, &hdrs, &format!("{} rate limit exceeded", "中".repeat(60))), DevError::RateLimited(None));
    assert_eq!(
        map_http_status(403, &[("X-RateLimit-Remaining".into(), "0".into()), ("X-RateLimit-Reset".into(), "999".into())], &long_zh_emoji),
        DevError::RateLimited(Some("999".into()))
    );
}

#[test]
fn redirect_and_url_guards_block_unsafe_hosts_and_strip_auth() {
    assert!(parse_https_url("http://api.github.com/repos").is_err());
    assert!(parse_https_url("https://user:pass@api.github.com/repos").is_err());
    assert!(parse_https_url("https://api.github.com/a\r\nb").is_err());
    assert!(is_allowed_redirect_host("productionresultssa3.blob.core.windows.net"));
    assert!(is_allowed_redirect_host("objects.githubusercontent.com"));
    assert!(!is_allowed_redirect_host("evilblob.core.windows.net"));
    assert!(!is_allowed_redirect_host("example.com"));
    assert!(!is_allowed_redirect_host("blob.core.windows.net"));
    assert!(should_send_auth(0, "api.github.com"));
    assert!(!should_send_auth(1, "api.github.com"));
    assert!(!should_send_auth(0, "productionresultssa3.blob.core.windows.net"));
    assert!(validate_artifact_url_for_id("https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/17892189523/zip", 17892189523));
    assert!(!validate_artifact_url_for_id("https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/17892189523/zip", 42));
    assert!(!validate_artifact_url("https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/001/zip"));
}

#[test]
fn download_verifies_digest_sha_and_archive_and_preserves_existing_on_failure() {
    let dir = temp_dir("verify");
    let tok = Token::new(b"gho_dummy".to_vec()).unwrap();
    let good_zip = make_zip(&[("plugin-launcher.exe", b"MZ-installer-bytes")]);
    let (good_hex, _) = sha_digest(&good_zip);
    let build = DevBuild {
        run_id: 51897143622,
        run_number: 4306,
        commit_sha: SHA_A.into(),
        arch: Arch::X64,
        artifact_id: 17892189523,
        artifact_name: "WinRust".into(),
        size_bytes: good_zip.len() as u64,
        sha256: good_hex,
        download_url: "https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/17892189523/zip".into(),
        expires_at: None,
    };

    let mut http = MockHttp::new();
    http.download_resp = Ok(good_zip.clone());

    // Invalid pre-download metadata is rejected before touching disk.
    let mut bad_sha_id = build.clone();
    bad_sha_id.commit_sha = "../bad".into();
    assert!(matches!(download_and_verify(&bad_sha_id, &dir, &http, &tok), Err(DevError::InvalidResponse(_))));
    let mut bad_url_id = build.clone();
    bad_url_id.artifact_id = 1;
    assert!(matches!(download_and_verify(&bad_url_id, &dir, &http, &tok), Err(DevError::InvalidRedirect(_))));
    let mut bad_run = build.clone();
    bad_run.run_number = 0;
    assert!(matches!(download_and_verify(&bad_run, &dir, &http, &tok), Err(DevError::InvalidResponse(_))));
    let mut bad_hex = build.clone();
    bad_hex.sha256 = "z".repeat(64);
    assert!(matches!(download_and_verify(&bad_hex, &dir, &http, &tok), Err(DevError::InvalidResponse(_))));
    let mut short_hex = build.clone();
    short_hex.sha256 = "a".repeat(63);
    assert!(matches!(download_and_verify(&short_hex, &dir, &http, &tok), Err(DevError::InvalidResponse(_))));
    let mut zero_sz = build.clone();
    zero_sz.size_bytes = 0;
    assert!(matches!(download_and_verify(&zero_sz, &dir, &http, &tok), Err(DevError::SizeMismatch { .. })));
    let mut huge_sz = build.clone();
    huge_sz.size_bytes = MAX_ARCHIVE_BYTES + 1;
    assert!(matches!(download_and_verify(&huge_sz, &dir, &http, &tok), Err(DevError::SizeMismatch { .. })));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

    // Failed replacement (target locked / directory collision) leaves existing destination untouched and cleans `.part`.
    let dst = dir.join("WinRust-x64-aaaaaaa-run4306.zip");
    fs::create_dir(&dst).unwrap(); // forces fs::rename to fail on Windows
    assert!(matches!(download_and_verify(&build, &dir, &http, &tok), Err(DevError::Io(_))));
    assert!(dst.is_dir());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir(&dst).unwrap();

    // Valid download succeeds cleanly.
    let art = download_and_verify(&build, &dir, &http, &tok).unwrap();
    assert_eq!(art.zip_path, dst);
    let _ = fs::remove_file(&art.zip_path);

    // Digest & size mismatch clean up `.part`.
    let mut bad_dig = build.clone();
    bad_dig.sha256 = "0".repeat(64);
    assert_eq!(download_and_verify(&bad_dig, &dir, &http, &tok), Err(DevError::DigestMismatch));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let mut bad_sz = build.clone();
    bad_sz.size_bytes += 5;
    assert!(matches!(download_and_verify(&bad_sz, &dir, &http, &tok), Err(DevError::SizeMismatch { .. })));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

    // Malformed / unsafe archives are rejected and cleaned up.
    let mut symlink_zip = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut symlink_zip);
        zw.add_symlink("plugin-launcher.exe", "C:\\Windows\\System32\\cmd.exe", SimpleFileOptions::default()).unwrap();
        zw.finish().unwrap();
    }
    for (label, bad) in [
        ("corrupt", b"not a zip at all".to_vec()),
        ("empty-archive", make_zip(&[])),
        ("two-entries", make_zip(&[("plugin-launcher.exe", b"a"), ("extra.exe", b"b")])),
        ("traversal", make_zip(&[("../plugin-launcher.exe", b"a")])),
        ("subdir", make_zip(&[("sub/plugin-launcher.exe", b"a")])),
        ("wrong-name", make_zip(&[("wrong.exe", b"a")])),
        ("symlink", symlink_zip.into_inner()),
    ] {
        let (h, _) = sha_digest(&bad);
        let mut b = build.clone();
        b.size_bytes = bad.len() as u64;
        b.sha256 = h;
        http.download_resp = Ok(bad);
        let res = download_and_verify(&b, &dir, &http, &tok);
        assert!(matches!(res, Err(DevError::InvalidArchive(_))), "{label}: {res:?}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "{label}: temp leaked");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn inspect_rejects_empty_entry_and_missing_file() {
    let dir = temp_dir("inspect");
    let p = dir.join("empty.zip");
    fs::write(&p, make_zip(&[("plugin-launcher.exe", b"")])).unwrap();
    assert!(matches!(inspect_installer_archive(&p), Err(DevError::InvalidArchive(_))));
    assert!(inspect_installer_archive(Path::new(&dir.join("missing.zip"))).is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn extract_verified_installer_checks_single_handle_sha_size_and_cleans_up() {
    let dir = temp_dir("extract-verified");
    let good = make_zip(&[("plugin-launcher.exe", b"MZ-dev-installer")]);
    let (good_hex, _) = sha_digest(&good);
    let zp = dir.join("good.zip");
    let out = dir.join("stage").join("WinRust.exe");
    fs::write(&zp, &good).unwrap();
    let (sz, exe_sha) = extract_verified_installer_to(&zp, &good_hex, good.len() as u64, &out).unwrap();
    assert_eq!(sz, b"MZ-dev-installer".len() as u64);
    assert_eq!(exe_sha, sha_digest(b"MZ-dev-installer").0);
    assert_eq!(fs::read(&out).unwrap(), b"MZ-dev-installer");
    let _ = fs::remove_file(&out);

    assert_eq!(extract_verified_installer_to(&zp, &"0".repeat(64), good.len() as u64, &out), Err(DevError::DigestMismatch));
    assert!(!out.exists());
    assert!(matches!(extract_verified_installer_to(&zp, &good_hex, good.len() as u64 + 1, &out), Err(DevError::SizeMismatch { .. })));
    assert!(!out.exists());

    for (name, raw) in [
        ("extra.zip", make_zip(&[("plugin-launcher.exe", b"a"), ("other.exe", b"b")])),
        ("trav.zip", make_zip(&[("../plugin-launcher.exe", b"a")])),
    ] {
        let p = dir.join(name);
        let (h, _) = sha_digest(&raw);
        fs::write(&p, &raw).unwrap();
        assert!(matches!(extract_verified_installer_to(&p, &h, raw.len() as u64, &out), Err(DevError::InvalidArchive(_))), "{name}");
        assert!(!out.exists(), "{name}: output leaked");
    }
    let _ = fs::remove_dir_all(&dir);
}
