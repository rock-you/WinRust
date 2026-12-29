//! Strictly anonymous HTTPS downloads for signed rolling `dev` pre-release assets.
//! Never attaches credentials or Authorization headers on any hop.
use super::DevError;
use super::winhttp::{
    DownloadStep, classify_download_response, is_redirect_status, open_request, parse_https_url,
    query_status_and_headers, read_body_to_writer,
};
use super::MAX_REDIRECTS;
use std::io::Write;

const DEV_HOST: &str = "github.com";
const DEV_PREFIX: &str = "/HuhDept/WinRust/releases/download/dev/";

/// Validates that an initial anonymous download URL strictly targets the `dev` pre-release on `HuhDept/WinRust`.
pub fn is_allowed_dev_release_url(url: &str) -> bool {
    let Ok(p) = parse_https_url(url) else { return false };
    p.host == DEV_HOST
        && p.port == 443
        && p.path_and_query.starts_with(DEV_PREFIX)
        && !p.path_and_query.contains("..")
        && !p.path_and_query.contains('\\')
}

/// Downloads a public asset under `releases/download/dev/` with zero credentials, following only allowlisted redirects.
pub fn download_public_dev_asset(url: &str, max_bytes: u64, dst: &mut dyn Write) -> Result<u64, DevError> {
    if !is_allowed_dev_release_url(url) {
        return Err(DevError::InvalidRedirect("unexpected dev release endpoint".into()));
    }
    let mut current = parse_https_url(url)?;
    for hop in 0..=MAX_REDIRECTS {
        let (_s, _c, req) = unsafe { open_request(&current, &[], None)? };
        let (status, headers) = unsafe { query_status_and_headers(req.0)? };
        let err_hint = if !(200..300).contains(&status) && !is_redirect_status(status) {
            let mut err_body = Vec::new();
            let _ = unsafe { read_body_to_writer(req.0, 4096, &mut err_body) };
            String::from_utf8_lossy(&err_body).into_owned()
        } else {
            String::new()
        };
        match classify_download_response(hop, status, &headers, &err_hint) {
            DownloadStep::Redirect(next) => current = next,
            DownloadStep::Done => return unsafe { read_body_to_writer(req.0, max_bytes, dst) },
            DownloadStep::Error(e) => return Err(e),
        }
    }
    Err(DevError::InvalidRedirect("too many redirects".into()))
}

pub fn get_public_dev_bytes(url: &str, max_bytes: u64) -> Result<Vec<u8>, DevError> {
    let mut buf = Vec::new();
    download_public_dev_asset(url, max_bytes, &mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::is_allowed_dev_release_url;

    #[test]
    fn public_dev_url_allowlist_pins_repo_and_dev_tag() {
        assert!(is_allowed_dev_release_url("https://github.com/HuhDept/WinRust/releases/download/dev/dev-manifest-x64.txt"));
        assert!(is_allowed_dev_release_url("https://github.com/HuhDept/WinRust/releases/download/dev/WinRust-x64.exe"));
        assert!(!is_allowed_dev_release_url("https://github.com/HuhDept/WinRust/releases/latest/download/manifest.txt"));
        assert!(!is_allowed_dev_release_url("https://github.com/evil/WinRust/releases/download/dev/WinRust-x64.exe"));
        assert!(!is_allowed_dev_release_url("https://github.com/HuhDept/WinRust/releases/download/dev/../v0.9.0/WinRust.exe"));
        assert!(!is_allowed_dev_release_url("http://github.com/HuhDept/WinRust/releases/download/dev/WinRust-x64.exe"));
    }
}
