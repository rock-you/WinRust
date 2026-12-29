//! Anonymous discovery of official `HuhDept/WinRust` `build.yml` `main` push builds.
use super::{
    Arch, DevBuild, DevError, HttpClient, MAIN_BRANCH, MAX_ARCHIVE_BYTES, OFFICIAL_REPO,
    PUSH_EVENT, WORKFLOW_FILE, WORKFLOW_PATH, is_valid_commit_sha, map_http_status, parse_sha256_digest,
};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateRun {
    pub run_id: u64,
    pub run_number: u64,
    pub commit_sha: String,
    pub artifacts_url: String,
}

/// Official anonymous GitHub Actions runs endpoint for successful `main` pushes.
pub fn runs_api_url() -> String {
    format!("https://api.github.com/repos/{OFFICIAL_REPO}/actions/workflows/{WORKFLOW_FILE}/runs?branch={MAIN_BRANCH}&event={PUSH_EVENT}&status=success&per_page=15")
}

/// Accepts only official `HuhDept/WinRust` Actions artifact archive URLs for the exact `artifact_id`.
pub fn validate_artifact_url_for_id(url: &str, artifact_id: u64) -> bool {
    artifact_id > 0 && url == format!("https://api.github.com/repos/{OFFICIAL_REPO}/actions/artifacts/{artifact_id}/zip")
}

/// Accepts only official `HuhDept/WinRust` Actions artifact archive URLs.
pub fn validate_artifact_url(url: &str) -> bool {
    let prefix = format!("https://api.github.com/repos/{OFFICIAL_REPO}/actions/artifacts/");
    let Some(rest) = url.strip_prefix(&prefix) else { return false };
    let Some(id) = rest.strip_suffix("/zip") else { return false };
    id.parse::<u64>().is_ok_and(|n| n > 0 && n.to_string() == id)
}

fn validate_artifacts_list_url(url: &str, run_id: u64) -> bool {
    url == format!("https://api.github.com/repos/{OFFICIAL_REPO}/actions/runs/{run_id}/artifacts")
}

/// Filters GitHub Actions workflow runs strictly to completed, successful `main` pushes on `HuhDept/WinRust`.
pub fn parse_eligible_runs(json_bytes: &[u8]) -> Result<Vec<CandidateRun>, DevError> {
    let root: Value = serde_json::from_slice(json_bytes).map_err(|e| DevError::InvalidResponse(e.to_string()))?;
    let runs = root.get("workflow_runs").and_then(Value::as_array).ok_or_else(|| DevError::InvalidResponse("missing workflow_runs".into()))?;
    let mut out = Vec::new();
    for r in runs {
        if r.get("event").and_then(Value::as_str) != Some(PUSH_EVENT) { continue; }
        if r.get("head_branch").and_then(Value::as_str) != Some(MAIN_BRANCH) { continue; }
        if r.get("status").and_then(Value::as_str) != Some("completed") { continue; }
        if r.get("conclusion").and_then(Value::as_str) != Some("success") { continue; }
        if r.get("path").and_then(Value::as_str) != Some(WORKFLOW_PATH) { continue; }
        let repo = r.get("repository").and_then(|v| v.get("full_name")).and_then(Value::as_str);
        if !repo.is_some_and(|n| n.eq_ignore_ascii_case(OFFICIAL_REPO)) { continue; }
        let head_repo = r.get("head_repository").and_then(|v| v.get("full_name")).and_then(Value::as_str);
        if !head_repo.is_some_and(|n| n.eq_ignore_ascii_case(OFFICIAL_REPO)) { continue; }
        let Some(run_id) = r.get("id").and_then(Value::as_u64).filter(|&id| id > 0) else { continue };
        let Some(run_number) = r.get("run_number").and_then(Value::as_u64).filter(|&n| n > 0) else { continue };
        let Some(sha) = r.get("head_sha").and_then(Value::as_str).filter(|s| is_valid_commit_sha(s)) else { continue };
        let Some(artifacts_url) = r.get("artifacts_url").and_then(Value::as_str).filter(|u| validate_artifacts_list_url(u, run_id)) else { continue };
        out.push(CandidateRun {
            run_id,
            run_number,
            commit_sha: sha.to_ascii_lowercase(),
            artifacts_url: artifacts_url.to_string(),
        });
    }
    // Highest run_number first (never compare commit SHAs lexicographically).
    out.sort_by(|a, b| b.run_number.cmp(&a.run_number).then_with(|| b.run_id.cmp(&a.run_id)));
    Ok(out)
}

/// Picks the matching non-expired artifact for `arch`, requiring valid GitHub SHA-256 digest and safe size/URL.
pub fn pick_artifact_for_arch(run: &CandidateRun, json_bytes: &[u8], arch: Arch) -> Result<Option<DevBuild>, DevError> {
    let root: Value = serde_json::from_slice(json_bytes).map_err(|e| DevError::InvalidResponse(e.to_string()))?;
    let arts = root.get("artifacts").and_then(Value::as_array).ok_or_else(|| DevError::InvalidResponse("missing artifacts".into()))?;
    let want = arch.artifact_name();
    for a in arts {
        if a.get("name").and_then(Value::as_str) != Some(want) { continue; }
        if a.get("expired").and_then(Value::as_bool).unwrap_or(true) { continue; }
        let Some(artifact_id) = a.get("id").and_then(Value::as_u64).filter(|&id| id > 0) else { continue };
        let Some(size_bytes) = a.get("size_in_bytes").and_then(Value::as_u64).filter(|&n| n > 0 && n <= MAX_ARCHIVE_BYTES) else { continue };
        let Some(sha256) = a.get("digest").and_then(Value::as_str).and_then(parse_sha256_digest) else { continue };
        let Some(download_url) = a.get("archive_download_url").and_then(Value::as_str).filter(|u| validate_artifact_url_for_id(u, artifact_id)) else { continue };
        let expires_at = a.get("expires_at").and_then(Value::as_str).map(str::to_string);
        return Ok(Some(DevBuild {
            run_id: run.run_id,
            run_number: run.run_number,
            commit_sha: run.commit_sha.clone(),
            arch,
            artifact_id,
            artifact_name: want.to_string(),
            size_bytes,
            sha256,
            download_url: download_url.to_string(),
            expires_at,
        }));
    }
    Ok(None)
}

/// Discovers the newest eligible official build for `arch` using strictly anonymous API requests.
pub fn discover_latest(arch: Arch, http: &impl HttpClient) -> Result<DevBuild, DevError> {
    let resp = http.get_json(&runs_api_url())?;
    if !(200..300).contains(&resp.status) {
        let hint = String::from_utf8_lossy(&resp.body);
        return Err(map_http_status(resp.status, &resp.headers, &hint));
    }
    let candidates = parse_eligible_runs(&resp.body)?;
    for run in &candidates {
        let aresp = http.get_json(&run.artifacts_url)?;
        if matches!(aresp.status, 404 | 410) {
            continue;
        }
        if !(200..300).contains(&aresp.status) {
            let hint = String::from_utf8_lossy(&aresp.body);
            return Err(map_http_status(aresp.status, &aresp.headers, &hint));
        }
        if let Some(build) = pick_artifact_for_arch(run, &aresp.body, arch)? {
            return Ok(build);
        }
    }
    Err(DevError::NoEligibleBuild)
}

/// Finds a specific eligible `main` push build by `(run_id, artifact_id)` anonymously.
pub fn find_build_by_ids(arch: Arch, run_id: u64, artifact_id: u64, http: &impl HttpClient) -> Result<DevBuild, DevError> {
    let resp = http.get_json(&runs_api_url())?;
    if !(200..300).contains(&resp.status) {
        return Err(map_http_status(resp.status, &resp.headers, &String::from_utf8_lossy(&resp.body)));
    }
    let run = parse_eligible_runs(&resp.body)?
        .into_iter()
        .find(|r| r.run_id == run_id)
        .ok_or(DevError::NoEligibleBuild)?;
    let aresp = http.get_json(&run.artifacts_url)?;
    if !(200..300).contains(&aresp.status) {
        return Err(map_http_status(aresp.status, &aresp.headers, &String::from_utf8_lossy(&aresp.body)));
    }
    let build = pick_artifact_for_arch(&run, &aresp.body, arch)?.ok_or(DevError::NotFound)?;
    if build.artifact_id != artifact_id {
        return Err(DevError::InvalidResponse("artifact id mismatch".into()));
    }
    Ok(build)
}
