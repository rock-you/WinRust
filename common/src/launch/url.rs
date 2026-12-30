//! Safe URL validation and de-elevated launch through the user's default handler.

use std::path::Path;

/// Maximum URL length accepted by [`url`] and captive portal detection.
pub(crate) const MAX_URL_LEN: usize = 2048;

/// Validates an `http://` or `https://` URL: non-empty host, length cap, and no control characters,
/// whitespace, or shell/HTML delimiters (`"`, `<`, `>`, `\`).
pub fn is_safe_http_url(target: &str) -> bool {
    let t = target.trim();
    if t.is_empty() || t.len() > MAX_URL_LEN {
        return false;
    }
    let rest = if t.len() > 8 && t.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) {
        &t[8..]
    } else if t.len() > 7 && t.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) {
        &t[7..]
    } else {
        return false;
    };
    if t.bytes().any(|b| b <= 0x20 || b == 0x7F || matches!(b, b'"' | b'<' | b'>' | b'\\')) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host.is_empty() {
        return false;
    }
    if let Some(after) = host.strip_prefix('[') {
        after.split_once(']').is_some_and(|(addr, _)| !addr.is_empty())
    } else {
        !host.split(':').next().unwrap_or("").is_empty()
    }
}

/// Accepts `http://`, `https://` (via [`is_safe_http_url`]), and non-empty `mailto:` targets.
pub(super) fn is_allowed_url(target: &str) -> bool {
    let t = target.trim();
    if is_safe_http_url(t) {
        return true;
    }
    t.len() > 7
        && t.len() <= MAX_URL_LEN
        && t.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
        && !t.bytes().any(|b| b <= 0x20 || b == 0x7F || matches!(b, b'"' | b'<' | b'>' | b'\\'))
}

/// Open a URL with the shell's default handler, without `cmd.exe` parsing it.
/// From an elevated caller, hand it to `explorer.exe` via [`super::executable_args`] so the browser
/// never starts with administrator rights.
pub fn url(target: &str) -> bool {
    let t = target.trim();
    if !is_allowed_url(t) {
        return false;
    }
    if super::elevated() {
        let explorer = super::system_program("explorer.exe");
        super::executable_args(Path::new(&explorer), &[t])
    } else {
        super::shell_execute(t)
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_URL_LEN, is_allowed_url, is_safe_http_url};

    #[test]
    fn http_url_validation_rejects_bad_schemes_chars_and_lengths() {
        assert!(is_safe_http_url("http://example.com"));
        assert!(is_safe_http_url("https://portal.uni.edu:8443/login?next=http://www.msftconnecttest.com/connecttest.txt"));
        assert!(is_safe_http_url("HTTPS://[::1]:8080/auth"));
        assert!(is_safe_http_url("  http://192.168.1.1/  "));
        assert!(!is_safe_http_url(""));
        assert!(!is_safe_http_url("https://"));
        assert!(!is_safe_http_url("http:///path"));
        assert!(!is_safe_http_url("http://user@/path"));
        assert!(!is_safe_http_url("http://[]/path"));
        assert!(!is_safe_http_url("file:///C:/Windows/System32/cmd.exe"));
        assert!(!is_safe_http_url("javascript:alert(1)"));
        assert!(!is_safe_http_url("http://example.com/a\"b"));
        assert!(!is_safe_http_url("http://example.com/a<b>c"));
        assert!(!is_safe_http_url("http://example.com/a\\b"));
        assert!(!is_safe_http_url("http://example.com/a b"));
        assert!(!is_safe_http_url("http://example.com/\r\nX: 1"));
        assert!(!is_safe_http_url(&format!("http://example.com/{}", "a".repeat(MAX_URL_LEN))));
    }

    #[test]
    fn allowed_url_keeps_mailto_and_rejects_non_ascii_scheme() {
        assert!(is_allowed_url("mailto:support@example.com"));
        assert!(!is_allowed_url("mailto:"));
        assert!(!is_allowed_url("mailto:support @example.com"));
        assert!(!is_allowed_url("https\u{e9}x"));
        assert!(!is_allowed_url("cmd.exe"));
    }
}
