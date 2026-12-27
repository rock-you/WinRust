//! Shared on-demand captive-portal detector for Wi-Fi sign-in pages (#768).
//!
//! No permanent background thread runs while online or when no network panel is open: callers pass
//! `offline` to [`update`] while the Wi-Fi panel or Settings Network page is visible. The detected
//! URL (and any query string it carries) is kept in memory only and never written to a log file.

use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

const PROBE_HOST: &str = "www.msftconnecttest.com";
const PROBE_PORT: u16 = 80;
const PROBE_PATH: &str = "/connecttest.txt";
const EXPECTED_BODY: &str = "Microsoft Connect Test";
const FALLBACK_URL: &str = "http://www.msftconnecttest.com/redirect";
const REPROBE_INTERVAL: Duration = Duration::from_secs(8);
const IO_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_RESPONSE_BYTES: usize = 8192;

#[derive(Default)]
struct State {
    url: Option<String>,
    last_seen: Option<String>,
    probing: bool,
    last_probe: Option<Instant>,
    generation: u64,
}

static STATE: Mutex<State> = Mutex::new(State {
    url: None,
    last_seen: None,
    probing: false,
    last_probe: None,
    generation: 0,
});

fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Clears any cached portal URL and invalidates any in-flight probe (call on disconnect or switch).
pub fn clear() {
    let mut s = lock();
    s.generation = s.generation.wrapping_add(1);
    s.url = None;
    s.last_seen = None;
    s.last_probe = None;
    s.probing = false;
}

/// Returns the currently detected captive portal login URL, if any.
pub fn current() -> Option<String> {
    lock().url.clone()
}

/// Opens the currently detected portal URL with the user's default browser (de-elevated if admin).
pub fn open_current() -> bool {
    open_current_with(crate::launch::url)
}

fn open_current_with(open: impl FnOnce(&str) -> bool) -> bool {
    current().is_some_and(|u| open(&u))
}

/// Advances on-demand probing and returns `true` if the visible portal URL changed since the last call.
pub fn update(offline: bool) -> bool {
    update_with(offline, Instant::now(), spawn_probe)
}

fn update_with(offline: bool, now: Instant, spawn: impl FnOnce(u64)) -> bool {
    let (to_spawn, changed) = {
        let mut s = lock();
        if !offline {
            let had = s.url.is_some() || s.last_seen.is_some();
            if had || s.probing || s.last_probe.is_some() {
                s.generation = s.generation.wrapping_add(1);
                s.url = None;
                s.last_seen = None;
                s.last_probe = None;
                s.probing = false;
            }
            return had;
        }
        let changed = s.url != s.last_seen;
        if changed {
            s.last_seen = s.url.clone();
        }
        let due = s.last_probe.is_none_or(|t| now.saturating_duration_since(t) >= REPROBE_INTERVAL);
        let generation = if !s.probing && due {
            s.probing = true;
            s.last_probe = Some(now);
            Some(s.generation)
        } else {
            None
        };
        (generation, changed)
    };
    if let Some(generation) = to_spawn {
        spawn(generation);
    }
    changed
}

fn spawn_probe(generation: u64) {
    let spawned = std::thread::Builder::new().name("portal-probe".into()).spawn(move || {
        let found = probe_http();
        let mut s = lock();
        if s.generation == generation {
            s.url = found;
            s.probing = false;
        }
    });
    if spawned.is_err() {
        let mut s = lock();
        if s.generation == generation {
            s.probing = false;
        }
    }
}

fn probe_http() -> Option<String> {
    let mut addrs: Vec<_> = (PROBE_HOST, PROBE_PORT).to_socket_addrs().ok()?.collect();
    // Prefer IPv4 first: many captive portals intercept only IPv4 HTTP traffic.
    addrs.sort_by_key(|a| !a.is_ipv4());
    probe_http_at(&addrs)
}

fn probe_http_at(addrs: &[std::net::SocketAddr]) -> Option<String> {
    let mut stream = addrs.iter().find_map(|addr| TcpStream::connect_timeout(addr, IO_TIMEOUT).ok())?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let req = format!("GET {PROBE_PATH} HTTP/1.1\r\nHost: {PROBE_HOST}\r\nConnection: close\r\nUser-Agent: Microsoft NCSI\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::with_capacity(1024);
    let _ = stream.take(MAX_RESPONSE_BYTES as u64).read_to_end(&mut buf);
    parse_probe_response(&String::from_utf8_lossy(&buf))
}

/// Extracts the host portion of an `http://` or `https://` URL (lowercased, without port or brackets).
fn host_of(url: &str) -> Option<String> {
    let t = url.trim();
    let rest = if t.len() > 8 && t.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) {
        &t[8..]
    } else if t.len() > 7 && t.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) {
        &t[7..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host_port.is_empty() {
        return None;
    }
    let host = if let Some(after) = host_port.strip_prefix('[') {
        after.split_once(']')?.0
    } else {
        host_port.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn is_probe_domain(host: &str) -> bool {
    const DOMAINS: [&str; 3] = ["microsoft.com", "msftconnecttest.com", "msftncsi.com"];
    DOMAINS.iter().any(|d| host == *d || host.strip_suffix(d).is_some_and(|p| p.ends_with('.')))
}

fn accept_portal_url(candidate: &str) -> Option<String> {
    let u = candidate.trim();
    if !crate::launch::is_safe_http_url(u) {
        return None;
    }
    let host = host_of(u)?;
    (!is_probe_domain(&host)).then(|| u.to_string())
}

fn parse_status_code(line: &str) -> Option<u16> {
    let mut parts = line.split_whitespace();
    let proto = parts.next()?;
    if !proto.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse().ok()
}

fn header_value<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then_some(v.trim())
    })
}

fn extract_meta_refresh_url(body: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(pos) = lower[offset..].find("<meta") {
        let start = offset + pos;
        let end = lower[start..].find('>')? + start;
        let tag = &body[start..end];
        let tag_lower = &lower[start..end];
        if tag_lower.contains("refresh") {
            if let Some(u_pos) = tag_lower.find("url=") {
                let raw = tag[u_pos + 4..].trim().trim_start_matches(['\'', '"']);
                let url = raw.split(['"', '\'', '>', ';', ' ']).next().unwrap_or("").trim();
                if let Some(ok) = accept_portal_url(url) {
                    return Some(ok);
                }
            }
        }
        offset = end + 1;
    }
    None
}

/// Parses an HTTP response from `www.msftconnecttest.com/connecttest.txt` and returns a safe
/// captive-portal sign-in URL when interception is detected, or `None` when online/unrecognized.
pub(crate) fn parse_probe_response(raw: &str) -> Option<String> {
    let (head, body) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .unwrap_or((raw, ""));
    let mut lines = head.lines();
    let status = parse_status_code(lines.next()?)?;
    let headers = head.split_once('\n').map_or("", |(_, h)| h);
    match status {
        301 | 302 | 303 | 307 | 308 => {
            let loc = header_value(headers, "location")?;
            accept_portal_url(loc)
        }
        200 => {
            if body.trim() == EXPECTED_BODY {
                return None;
            }
            if let Some(url) = extract_meta_refresh_url(body) {
                return Some(url);
            }
            (!body.trim().is_empty()).then(|| FALLBACK_URL.to_string())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_parses_ports_userinfo_queries_and_ipv6() {
        assert_eq!(host_of("https://Portal.Uni.EDU:8443/login?next=http://microsoft.com").as_deref(), Some("portal.uni.edu"));
        assert_eq!(host_of("http://10.0.0.1/auth").as_deref(), Some("10.0.0.1"));
        assert_eq!(host_of("http://user:pass@wifi.hotel.example/").as_deref(), Some("wifi.hotel.example"));
        assert_eq!(host_of("https://[2001:db8::1]:8443/cap").as_deref(), Some("2001:db8::1"));
        assert_eq!(host_of("ftp://example.com/"), None);
    }

    #[test]
    fn probe_detects_portal_redirects_and_ignores_microsoft_responses() {
        assert_eq!(parse_probe_response("HTTP/1.1 200 OK\r\nContent-Length: 22\r\n\r\nMicrosoft Connect Test"), None);
        assert_eq!(parse_probe_response("HTTP/1.1 302 Found\r\nLocation: https://www.microsoft.com/en-us\r\n\r\n"), None);
        assert_eq!(parse_probe_response("HTTP/1.1 302 Found\r\nLocation: http://www.msftconnecttest.com/redirect\r\n\r\n"), None);
        let portal = "http://login.campus.edu/portal?orig=http://www.msftconnecttest.com/connecttest.txt";
        let resp = format!("HTTP/1.1 302 Found\r\nlocation: {portal}\r\n\r\n");
        assert_eq!(parse_probe_response(&resp).as_deref(), Some(portal));
        // Relative redirects resolve to the probe host itself and are ignored.
        assert_eq!(parse_probe_response("HTTP/1.1 302 Found\r\nLocation: /portal/login\r\n\r\n"), None);
        // Unsafe characters and non-HTTP schemes are rejected.
        assert_eq!(parse_probe_response("HTTP/1.1 302 Found\r\nLocation: javascript:alert(1)\r\n\r\n"), None);
        assert_eq!(parse_probe_response("HTTP/1.1 302 Found\r\nLocation: http://evil.test/a\"b\r\n\r\n"), None);
        assert_eq!(parse_probe_response(&format!("HTTP/1.1 302 Found\r\nLocation: http://evil.test/{}\r\n\r\n", "x".repeat(2050))), None);
    }

    #[test]
    fn probe_handles_meta_refresh_and_transparent_html_pages() {
        let meta = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html><head><META HTTP-EQUIV=\"Refresh\" CONTENT=\"0; URL=https://wifi.hotel.example/login\"></head></html>";
        assert_eq!(parse_probe_response(meta).as_deref(), Some("https://wifi.hotel.example/login"));
        let meta_quoted = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html><head><meta http-equiv=\"refresh\" content=\"0; url='https://wifi.hotel.example/login'\"></head></html>";
        assert_eq!(parse_probe_response(meta_quoted).as_deref(), Some("https://wifi.hotel.example/login"));
        let generic = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html><body>Please sign in</body></html>";
        assert_eq!(parse_probe_response(generic).as_deref(), Some(FALLBACK_URL));
        assert_eq!(parse_probe_response("HTTP/1.1 500 Server Error\r\n\r\nerror"), None);
    }

    #[test]
    fn update_clears_cached_url_immediately_when_online() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let t0 = Instant::now();
        let mut spawned = 0;
        assert!(!update_with(true, t0, |generation| {
            spawned += 1;
            let mut s = lock();
            if s.generation == generation {
                s.url = Some("http://portal.example/login".into());
                s.probing = false;
            }
        }));
        assert_eq!(spawned, 1);
        assert!(update_with(true, t0 + Duration::from_secs(1), |_| spawned += 1));
        assert_eq!(spawned, 1, "must not re-probe before interval");
        assert_eq!(current().as_deref(), Some("http://portal.example/login"));
        assert!(update_with(false, t0 + Duration::from_secs(2), |_| spawned += 1));
        assert_eq!(current(), None);
        assert!(!update_with(false, t0 + Duration::from_secs(3), |_| spawned += 1));
    }

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn serve_once(response: String) -> (std::net::SocketAddr, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept loopback");
            let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
            let mut req = Vec::with_capacity(512);
            let mut chunk = [0u8; 512];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut chunk).expect("read request");
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&chunk[..n]);
            }
            let text = String::from_utf8_lossy(&req).into_owned();
            stream.write_all(response.as_bytes()).expect("write response");
            let _ = stream.shutdown(std::net::Shutdown::Write);
            text
        });
        (addr, handle)
    }

    #[test]
    fn simulated_captive_portal_redirect_detects_and_opens_login_page() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let (login_addr, login_srv) = serve_once(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html><body>Portal Sign In</body></html>".into(),
        );
        let expected_url = format!("http://{login_addr}/signin?next=http://www.msftconnecttest.com/connecttest.txt");
        let (probe_addr, probe_srv) = serve_once(format!(
            "HTTP/1.1 302 Found\r\nLocation: {expected_url}\r\nConnection: close\r\n\r\n"
        ));

        let t0 = Instant::now();
        assert!(!update_with(true, t0, |generation| {
            let found = probe_http_at(&[probe_addr]);
            let mut s = lock();
            if s.generation == generation {
                s.url = found;
                s.probing = false;
            }
        }));
        let probe_req = probe_srv.join().expect("probe server join");
        assert!(probe_req.starts_with("GET /connecttest.txt HTTP/1.1\r\n"), "{probe_req:?}");
        assert!(probe_req.contains("Host: www.msftconnecttest.com\r\n"), "{probe_req:?}");

        assert!(update_with(true, t0 + Duration::from_secs(1), |_| panic!("must not re-probe")));
        assert_eq!(current().as_deref(), Some(expected_url.as_str()));

        let mut opened_body = String::new();
        let opened = open_current_with(|url| {
            assert!(crate::launch::is_safe_http_url(url));
            assert_eq!(url, expected_url);
            let path = url.strip_prefix(&format!("http://{login_addr}")).expect("loopback login URL");
            let mut stream = TcpStream::connect_timeout(&login_addr, IO_TIMEOUT).expect("connect login server");
            let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
            let req = format!("GET {path} HTTP/1.1\r\nHost: {login_addr}\r\nConnection: close\r\n\r\n");
            stream.write_all(req.as_bytes()).expect("send login GET");
            stream.read_to_string(&mut opened_body).expect("read login response");
            true
        });
        assert!(opened);
        let login_req = login_srv.join().expect("login server join");
        assert!(login_req.starts_with("GET /signin?next=http://www.msftconnecttest.com/connecttest.txt HTTP/1.1\r\n"), "{login_req:?}");
        assert!(opened_body.starts_with("HTTP/1.1 200 OK\r\n"), "{opened_body:?}");
        assert!(opened_body.contains("Portal Sign In"), "{opened_body:?}");

        assert!(update(false));
        assert_eq!(current(), None);
    }

    #[test]
    fn simulated_captive_portal_online_and_meta_refresh_over_tcp() {
        let (online_addr, online_srv) = serve_once(
            "HTTP/1.1 200 OK\r\nContent-Length: 22\r\nConnection: close\r\n\r\nMicrosoft Connect Test".into(),
        );
        assert_eq!(probe_http_at(&[online_addr]), None);
        let _ = online_srv.join().expect("online server join");

        let (meta_addr, meta_srv) = serve_once(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<meta http-equiv=\"refresh\" content=\"0; url='http://127.0.0.1:8080/captive'\">".into(),
        );
        assert_eq!(probe_http_at(&[meta_addr]).as_deref(), Some("http://127.0.0.1:8080/captive"));
        let _ = meta_srv.join().expect("meta server join");
    }
}
