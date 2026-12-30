//! One blocking HTTP request on WinHTTP: a JSON `POST` or a `GET`, with a timeout, for a program that talks to a service on
//! this machine (an OpenAI-compatible model server) or elsewhere. No async runtime: the caller runs it on a thread of its own.
//! Redirects are never followed, so a token cannot travel to another host. The system proxy is used, except for loopback.
use std::{ffi::c_void, ptr::{null, null_mut}};

const NO_PROXY: u32 = 1;
const DEFAULT_PROXY: u32 = 0;
const SECURE: u32 = 0x0080_0000;
const DISABLE_FEATURE: u32 = 63;
const DISABLE_REDIRECTS: u32 = 2;
const QUERY_STATUS_CODE: u32 = 19;
const QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
const MAX_BODY: usize = 16 << 20;

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSetTimeouts(h: *mut c_void, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
    fn WinHttpConnect(session: *mut c_void, server: *const u16, port: u16, reserved: u32) -> *mut c_void;
    fn WinHttpOpenRequest(conn: *mut c_void, verb: *const u16, path: *const u16, version: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSetOption(h: *mut c_void, opt: u32, buf: *const c_void, len: u32) -> i32;
    fn WinHttpSendRequest(req: *mut c_void, headers: *const u16, hlen: u32, optional: *const c_void, olen: u32, total: u32, ctx: usize) -> i32;
    fn WinHttpReceiveResponse(req: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(req: *mut c_void, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    fn WinHttpQueryDataAvailable(req: *mut c_void, avail: *mut u32) -> i32;
    fn WinHttpReadData(req: *mut c_void, buf: *mut c_void, to_read: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

/// `http://127.0.0.1:8080/v1/models` into its parts. Only `http` and `https`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    /// With the query, starting with `/`.
    pub path: String,
}

impl Url {
    /// A request to this machine: the system proxy would only get in the way (some proxies refuse loopback).
    pub fn loopback(&self) -> bool {
        let h = self.host.as_str();
        h.eq_ignore_ascii_case("localhost") || h == "[::1]" || h == "::1" || h.starts_with("127.")
    }

    /// `http://host:port/v1` of `.../v1/chat/completions`: the base a service names its endpoints from (the path's parent folder).
    pub fn base(&self) -> String {
        let path = self.path.split(['?', '#']).next().unwrap_or("/");
        let trimmed = path.trim_end_matches('/');
        let cut = trimmed.rfind('/').unwrap_or(0);
        // `/v1/chat/completions` is the one endpoint with two segments of its own
        let cut = if trimmed.ends_with("/chat/completions") { trimmed[..cut].trim_end_matches('/').rfind('/').unwrap_or(0) } else { cut };
        format!("http{}://{}:{}{}", if self.secure { "s" } else { "" }, self.host, self.port, &path[..cut])
    }
}

pub fn parse_url(url: &str) -> Option<Url> {
    let (secure, rest) = url.strip_prefix("https://").map(|r| (true, r)).or_else(|| url.strip_prefix("http://").map(|r| (false, r)))?;
    let rest = rest.trim();
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let authority = authority.rsplit('@').next()?; // user:password@ is not supported; the host is what follows
    let default = if secure { 443 } else { 80 };
    // an IPv6 literal is in brackets; its port, if any, follows the closing bracket
    let (host, port) = if let Some(end) = authority.find(']') {
        let port = authority[end + 1..].strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default);
        (authority[1..end].to_string(), port) // skips the '[' the literal starts with
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), if p.is_empty() { default } else { p.parse().ok()? }),
            None => (authority.to_string(), default),
        }
    };
    if host.is_empty() || host.contains(['/', '?', '#', '[', ']']) || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(Url { secure, host, port, path })
}

/// What came back. A 2xx `status` is what the caller wanted; the body is text (JSON, an error page).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    /// Sent as `Authorization: Bearer <token>` when not empty.
    pub bearer: &'a str,
    pub body: Option<&'a [u8]>,
    /// Resolve, connect and send each get this budget; receiving gets ten times as much (a slow model still answers).
    pub timeout_ms: u32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The WinHTTP error code in words a person can act on.
pub fn describe(code: u32) -> String {
    match code {
        12002 => "timeout: the server did not answer in time".into(),
        12007 => "no such host".into(),
        12029 => "cannot connect: is the server running, and is the port right?".into(),
        12030 => "the connection dropped".into(),
        12175 => "the TLS certificate was not accepted".into(),
        c => format!("WinHTTP error {c}"),
    }
}

struct Handles(*mut c_void, *mut c_void, *mut c_void); // request, connection, session
impl Drop for Handles {
    fn drop(&mut self) {
        unsafe {
            for h in [self.0, self.1, self.2] {
                if !h.is_null() {
                    WinHttpCloseHandle(h);
                }
            }
        }
    }
}

fn exchange(req: &Request, url: &Url, h: &mut Handles) -> Result<Response, String> {
    let w_verb = wide(req.method);
    let w_path = wide(&url.path);
    unsafe {
        h.0 = WinHttpOpenRequest(h.1, w_verb.as_ptr(), w_path.as_ptr(), null(), null(), null(), if url.secure { SECURE } else { 0 });
        if h.0.is_null() {
            return Err(describe(GetLastError()));
        }
        if WinHttpSetOption(h.0, DISABLE_FEATURE, (&DISABLE_REDIRECTS as *const u32).cast(), 4) == 0 {
            return Err(describe(GetLastError()));
        }
        let mut headers = String::from("Content-Type: application/json\r\nAccept: application/json\r\n");
        if !req.bearer.trim().is_empty() {
            headers.push_str(&format!("Authorization: Bearer {}\r\n", req.bearer.trim()));
        }
        let w_headers = wide(&headers);
        let body = req.body.unwrap_or(&[]);
        let (ptr, len) = (if body.is_empty() { null() } else { body.as_ptr() as *const c_void }, body.len() as u32);
        let sent = WinHttpSendRequest(h.0, w_headers.as_ptr(), (w_headers.len() - 1) as u32, ptr, len, len, 0) != 0 && WinHttpReceiveResponse(h.0, null_mut()) != 0;
        if !sent {
            return Err(describe(GetLastError()));
        }
        let (mut status, mut len) = (0u32, 4u32);
        if WinHttpQueryHeaders(h.0, QUERY_STATUS_CODE | QUERY_FLAG_NUMBER, null(), (&mut status as *mut u32).cast(), &mut len, null_mut()) == 0 {
            return Err(describe(GetLastError()));
        }
        let mut bytes = Vec::new();
        let mut buf = vec![0u8; 16384];
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(h.0, &mut avail) == 0 {
                return Err(describe(GetLastError()));
            }
            if avail == 0 || bytes.len() >= MAX_BODY {
                break; // the end, or a body this large is not the JSON we asked for
            }
            let mut read = 0u32;
            if WinHttpReadData(h.0, buf.as_mut_ptr().cast(), avail.min(buf.len() as u32), &mut read) == 0 {
                return Err(describe(GetLastError()));
            }
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&buf[..read as usize]);
        }
        Ok(Response { status: status as u16, body: String::from_utf8_lossy(&bytes).into_owned() })
    }
}

/// One request. Err is a message naming the host and the WinHTTP error.
pub fn send(req: &Request) -> Result<Response, String> {
    let url = parse_url(req.url).ok_or_else(|| format!("not an http(s) URL: {}", req.url))?;
    let (w_agent, w_host) = (wide("WinRust/1.0"), wide(&url.host));
    unsafe {
        let mut h = Handles(null_mut(), null_mut(), WinHttpOpen(w_agent.as_ptr(), if url.loopback() { NO_PROXY } else { DEFAULT_PROXY }, null(), null(), 0));
        if h.2.is_null() {
            return Err(format!("{}: {}", url.host, describe(GetLastError())));
        }
        let t = req.timeout_ms as i32;
        WinHttpSetTimeouts(h.2, t, t, t, t.saturating_mul(10));
        h.1 = WinHttpConnect(h.2, w_host.as_ptr(), url.port, 0);
        if h.1.is_null() {
            return Err(format!("{}: {}", url.host, describe(GetLastError())));
        }
        exchange(req, &url, &mut h).map_err(|e| format!("{}: {e}", url.host))
    }
}

/// `POST` with a JSON body.
pub fn post_json(url: &str, body: &str, bearer: &str, timeout_ms: u32) -> Result<Response, String> {
    send(&Request { method: "POST", url, bearer, body: Some(body.as_bytes()), timeout_ms })
}

pub fn get(url: &str, bearer: &str, timeout_ms: u32) -> Result<Response, String> {
    send(&Request { method: "GET", url, bearer, body: None, timeout_ms })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_split_into_host_port_and_path() {
        let u = parse_url("http://127.0.0.1:8080/v1/chat/completions").unwrap();
        assert_eq!((u.secure, u.host.as_str(), u.port, u.path.as_str()), (false, "127.0.0.1", 8080, "/v1/chat/completions"));
        assert!(u.loopback());
        let s = parse_url("https://api.example.com/v1/models?x=1").unwrap();
        assert_eq!((s.secure, s.port, s.path.as_str()), (true, 443, "/v1/models?x=1"));
        assert!(!s.loopback());
        assert!(parse_url("http://[::1]:8080/").unwrap().loopback());
        assert!(parse_url("http://LOCALHOST:11434/api/chat").unwrap().loopback());
        assert_eq!(parse_url("http://192.168.1.2").unwrap().path, "/");
        assert_eq!(parse_url("http://host:80/").unwrap().port, 80);
        assert_eq!(parse_url("http://u:p@host:9/x").unwrap().host, "host");
        assert_eq!(parse_url("http://[::1]:9/x").unwrap(), Url { secure: false, host: "::1".into(), port: 9, path: "/x".into() });
    }

    #[test]
    fn what_is_not_a_url_is_refused() {
        for bad in ["ftp://x/", "http://", "http://host:99999/", "http://ho st/", "http://host:x/", "http://[::1:9/", ""] {
            assert_eq!(parse_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn base_is_the_path_without_its_last_part() {
        assert_eq!(parse_url("http://127.0.0.1:8080/v1/chat/completions").unwrap().base(), "http://127.0.0.1:8080/v1");
        assert_eq!(parse_url("http://h:1/v1/").unwrap().base(), "http://h:1");
        assert_eq!(parse_url("http://h").unwrap().base(), "http://h:80");
        assert_eq!(parse_url("https://h/api/chat").unwrap().base(), "https://h:443/api");
        assert_eq!(parse_url("http://h/models?x=1").unwrap().base(), "http://h:80");
    }

    #[test]
    fn the_errors_name_what_to_do() {
        assert!(describe(12029).contains("running"));
        assert!(describe(12002).contains("timeout"));
        assert_eq!(describe(5), "WinHTTP error 5");
    }
}
