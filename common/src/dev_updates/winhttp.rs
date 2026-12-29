//! WinHTTP transport with automatic redirects disabled so GitHub credentials never cross hosts.
use super::{DevError, HttpClient, HttpResponse, MAX_API_BYTES, MAX_REDIRECTS, Token, discovery::validate_artifact_url, map_http_status};
use std::ffi::c_void;
use std::io::Write;
use std::ptr::{null, null_mut};

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_OPTION_DISABLE_FEATURE: u32 = 63;
const WINHTTP_DISABLE_REDIRECTS: u32 = 0x0000_0002;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
const WINHTTP_QUERY_RAW_HEADERS_CRLF: u32 = 22;
const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSetTimeouts(h: *mut c_void, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
    fn WinHttpConnect(session: *mut c_void, server: *const u16, port: u16, reserved: u32) -> *mut c_void;
    fn WinHttpOpenRequest(conn: *mut c_void, verb: *const u16, path: *const u16, version: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSetOption(h: *mut c_void, opt: u32, buf: *const c_void, len: u32) -> i32;
    fn WinHttpAddRequestHeaders(req: *mut c_void, headers: *const u16, len: u32, modifiers: u32) -> i32;
    fn WinHttpSendRequest(req: *mut c_void, headers: *const u16, hlen: u32, optional: *const c_void, olen: u32, total: u32, ctx: usize) -> i32;
    fn WinHttpReceiveResponse(req: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(req: *mut c_void, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    fn WinHttpQueryDataAvailable(req: *mut c_void, avail: *mut u32) -> i32;
    fn WinHttpReadData(req: *mut c_void, buf: *mut c_void, to_read: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: *mut c_void) -> i32;
}

pub(super) struct Handle(pub(super) *mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0); }
        }
    }
}

struct ZeroWide(Vec<u16>);
impl Drop for ZeroWide {
    fn drop(&mut self) {
        for u in &mut self.0 {
            unsafe { std::ptr::write_volatile(u, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Strictly parses an `https://` URL without userinfo or control characters.
pub fn parse_https_url(url: &str) -> Result<ParsedUrl, DevError> {
    if url.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err(DevError::InvalidRedirect("control characters in URL".into()));
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(DevError::InvalidRedirect("only https:// URLs are allowed".into()));
    };
    let (authority, path_and_query) = match rest.find(['/', '?']) {
        Some(i) => (&rest[..i], if rest[i..].starts_with('?') { format!("/{}", &rest[i..]) } else { rest[i..].to_string() }),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(DevError::InvalidRedirect("invalid URL authority".into()));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| DevError::InvalidRedirect("invalid port".into()))?),
        None => (authority, 443),
    };
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
        return Err(DevError::InvalidRedirect("invalid host".into()));
    }
    Ok(ParsedUrl { host: host.to_ascii_lowercase(), port, path_and_query })
}

/// Allowlist for GitHub Actions artifact redirect hosts (Azure Blob Storage and GitHub asset hosts).
pub fn is_allowed_redirect_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let ends_sub = |suffix: &str| h.strip_suffix(suffix).is_some_and(|pre| !pre.is_empty() && !pre.ends_with('.') && pre.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'));
    ends_sub(".blob.core.windows.net")
        || h == "objects.githubusercontent.com"
        || h == "release-assets.githubusercontent.com"
        || ends_sub(".githubusercontent.com")
}

/// Credentials may only be attached on hop 0 when targeting `api.github.com`.
pub fn should_send_auth(hop: usize, target_host: &str) -> bool {
    hop == 0 && target_host.eq_ignore_ascii_case("api.github.com")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DownloadStep {
    Redirect(ParsedUrl),
    Done,
    Error(DevError),
}

pub(super) fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

pub(super) fn classify_download_response(hop: usize, status: u16, headers: &[(String, String)], body_hint: &str) -> DownloadStep {
    if is_redirect_status(status) {
        if hop >= MAX_REDIRECTS {
            return DownloadStep::Error(DevError::InvalidRedirect("too many redirects".into()));
        }
        let Some(loc) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Location")).map(|(_, v)| v.as_str()) else {
            return DownloadStep::Error(DevError::InvalidRedirect("missing Location header".into()));
        };
        let next = match parse_https_url(loc) {
            Ok(u) => u,
            Err(e) => return DownloadStep::Error(e),
        };
        if !is_allowed_redirect_host(&next.host) {
            return DownloadStep::Error(DevError::InvalidRedirect(format!("disallowed redirect host: {}", next.host)));
        }
        return DownloadStep::Redirect(next);
    }
    if (200..300).contains(&status) {
        DownloadStep::Done
    } else {
        DownloadStep::Error(map_http_status(status, headers, body_hint))
    }
}

fn last_err(prefix: &str) -> DevError {
    let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    DevError::Network(format!("{prefix} (winhttp error {code})"))
}

pub(super) unsafe fn query_status_and_headers(req: *mut c_void) -> Result<(u16, Vec<(String, String)>), DevError> {
    unsafe {
        let mut code = 0u32;
        let mut clen = size_of::<u32>() as u32;
        if WinHttpQueryHeaders(req, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), (&mut code as *mut u32).cast(), &mut clen, null_mut()) == 0 {
            return Err(last_err("query status"));
        }
        let mut hlen = 0u32;
        WinHttpQueryHeaders(req, WINHTTP_QUERY_RAW_HEADERS_CRLF, null(), null_mut(), &mut hlen, null_mut());
        let mut headers = Vec::new();
        if hlen > 0 {
            let mut raw = vec![0u16; (hlen as usize / 2) + 1];
            if WinHttpQueryHeaders(req, WINHTTP_QUERY_RAW_HEADERS_CRLF, null(), raw.as_mut_ptr().cast(), &mut hlen, null_mut()) != 0 {
                let text = String::from_utf16_lossy(&raw[..(hlen as usize / 2)]);
                for line in text.split("\r\n").skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.push((k.trim().to_string(), v.trim().to_string()));
                    }
                }
            }
        }
        Ok((code as u16, headers))
    }
}

pub(super) unsafe fn open_request(url: &ParsedUrl, extra_headers: &[&str], token: Option<&Token>) -> Result<(Handle, Handle, Handle), DevError> {
    unsafe {
        let agent = wide("winrust-dev-updater/1.0");
        let session = Handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0));
        if session.0.is_null() { return Err(last_err("WinHttpOpen")); }
        WinHttpSetTimeouts(session.0, 10_000, 15_000, 30_000, 120_000);
        let host = wide(&url.host);
        let conn = Handle(WinHttpConnect(session.0, host.as_ptr(), url.port, 0));
        if conn.0.is_null() { return Err(last_err("WinHttpConnect")); }
        let verb = wide("GET");
        let path = wide(&url.path_and_query);
        let req = Handle(WinHttpOpenRequest(conn.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE));
        if req.0.is_null() { return Err(last_err("WinHttpOpenRequest")); }
        let disable = WINHTTP_DISABLE_REDIRECTS;
        if WinHttpSetOption(req.0, WINHTTP_OPTION_DISABLE_FEATURE, (&disable as *const u32).cast(), size_of::<u32>() as u32) == 0 {
            return Err(last_err("disable redirects"));
        }
        for h in extra_headers {
            let hw = wide(&format!("{h}\r\n"));
            WinHttpAddRequestHeaders(req.0, hw.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD);
        }
        if let Some(tok) = token {
            let mut buf = Vec::with_capacity(24 + tok.as_bytes().len());
            buf.extend_from_slice(b"Authorization: Bearer ");
            buf.extend_from_slice(tok.as_bytes());
            buf.extend_from_slice(b"\r\n");
            let mut auth_w = ZeroWide(buf.iter().map(|&b| b as u16).chain([0]).collect());
            for b in &mut buf { std::ptr::write_volatile(b, 0); }
            let ok = WinHttpAddRequestHeaders(req.0, auth_w.0.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD) != 0;
            for u in &mut auth_w.0 { std::ptr::write_volatile(u, 0); }
            if !ok { return Err(last_err("set auth header")); }
        }
        if WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0) == 0 {
            return Err(last_err("WinHttpSendRequest"));
        }
        if WinHttpReceiveResponse(req.0, null_mut()) == 0 {
            return Err(last_err("WinHttpReceiveResponse"));
        }
        Ok((session, conn, req))
    }
}

pub(super) unsafe fn read_body_to_writer(req: *mut c_void, max_bytes: u64, dst: &mut dyn Write) -> Result<u64, DevError> {
    unsafe {
        let mut total = 0u64;
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(req, &mut avail) == 0 { return Err(last_err("query data")); }
            if avail == 0 { break; }
            let want = (avail as usize).min(chunk.len()) as u32;
            let mut read = 0u32;
            if WinHttpReadData(req, chunk.as_mut_ptr().cast(), want, &mut read) == 0 { return Err(last_err("read data")); }
            if read == 0 { break; }
            total = total.checked_add(read as u64).ok_or_else(|| DevError::InvalidResponse("size overflow".into()))?;
            if total > max_bytes {
                return Err(DevError::SizeMismatch { expected: max_bytes, actual: total });
            }
            dst.write_all(&chunk[..read as usize]).map_err(|e| DevError::Io(e.to_string()))?;
        }
        Ok(total)
    }
}

pub struct WinHttpClient;

impl HttpClient for WinHttpClient {
    fn get_json(&self, url: &str) -> Result<HttpResponse, DevError> {
        let parsed = parse_https_url(url)?;
        if !parsed.host.eq_ignore_ascii_case("api.github.com") {
            return Err(DevError::InvalidRedirect("discovery host must be api.github.com".into()));
        }
        unsafe {
            let (_s, _c, req) = open_request(&parsed, &["Accept: application/vnd.github+json", "X-GitHub-Api-Version: 2022-11-28"], None)?;
            let (status, headers) = query_status_and_headers(req.0)?;
            let mut body = Vec::new();
            read_body_to_writer(req.0, MAX_API_BYTES as u64, &mut body)?;
            Ok(HttpResponse { status, headers, body })
        }
    }

    fn download_artifact(&self, url: &str, token: &Token, max_bytes: u64, dst: &mut dyn Write) -> Result<u64, DevError> {
        if !validate_artifact_url(url) {
            return Err(DevError::InvalidRedirect("unexpected artifact endpoint".into()));
        }
        let mut current = parse_https_url(url)?;
        for hop in 0..=MAX_REDIRECTS {
            let send_auth = should_send_auth(hop, &current.host);
            let extra: &[&str] = if send_auth {
                &["Accept: application/vnd.github+json", "X-GitHub-Api-Version: 2022-11-28"]
            } else {
                &[]
            };
            let (_s, _c, req) = unsafe { open_request(&current, extra, send_auth.then_some(token))? };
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
}
