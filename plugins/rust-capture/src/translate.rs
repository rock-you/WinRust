//! Opt-in 1:1 in-place screenshot translation (disabled by default; uses local Ollama or BYOK endpoint via `winhttp.dll`).
use std::{ffi::c_void, ptr::{null, null_mut}};
use winrust_common::config::TranslateConfig;

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
    fn WinHttpConnect(sess: *mut c_void, host: *const u16, port: u16, res: u32) -> *mut c_void;
    fn WinHttpOpenRequest(conn: *mut c_void, verb: *const u16, path: *const u16, ver: *const u16, ref_p: *const u16, types: *const *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSendRequest(req: *mut c_void, hdrs: *const u16, hdrs_len: u32, opt: *const c_void, opt_len: u32, total: u32, ctx: usize) -> i32;
    fn WinHttpReceiveResponse(req: *mut c_void, res: *mut c_void) -> i32;
    fn WinHttpReadData(req: *mut c_void, buf: *mut u8, len: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: *mut c_void) -> i32;
}

/// Checks if a text line looks like code/identifiers that should stay protected during translation.
pub fn looks_like_code(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return true;
    }
    let sym = t.bytes().filter(|b| matches!(b, b'{' | b'}' | b'(' | b')' | b';' | b'=' | b':' | b'<' | b'>' | b'/' | b'\\')).count();
    sym * 4 >= t.len() || t.starts_with("fn ") || t.starts_with("let ") || t.starts_with("pub ") || t.contains("::")
}

pub fn parse_http_url(url: &str) -> Option<(bool, String, u16, String)> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (host_port, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match host_port.split_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()?),
        None => (host_port.to_string(), if https { 443 } else { 80 }),
    };
    Some((https, host, port, path.to_string()))
}

fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => {}
            '\t' => o.push_str("\\t"),
            c => o.push(c),
        }
    }
    o
}

/// Translates OCR lines into `cfg.target_lang`, skipping lines detected as source code.
pub fn translate_lines(cfg: &TranslateConfig, lines: &[String]) -> Result<Vec<String>, String> {
    if !cfg.enabled {
        return Err("In-place translation is disabled in settings (opt-in)".into());
    }
    let (https, host, port, path) = parse_http_url(&cfg.endpoint).ok_or_else(|| "Invalid translation endpoint URL".to_string())?;

    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        if looks_like_code(line) {
            out.push(line.clone());
            continue;
        }
        let body = format!(
            "{{\"model\":\"{}\",\"stream\":false,\"messages\":[{{\"role\":\"system\",\"content\":\"Translate accurately to {}. Output only the translation.\"}},{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
            json_escape(&cfg.model),
            json_escape(&cfg.target_lang),
            json_escape(line)
        );
        let resp = http_post_json(https, &host, port, &path, &cfg.api_key, &body)?;
        // Extract `"content":"..."` cleanly without pulling extra parser deps
        let translated = extract_json_content(&resp).unwrap_or_else(|| line.clone());
        out.push(translated);
    }
    Ok(out)
}

fn extract_json_content(resp: &str) -> Option<String> {
    let marker = "\"content\":\"";
    let start = resp.find(marker)? + marker.len();
    let bytes = resp.as_bytes();
    let mut i = start;
    let mut out = String::new();
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'n' => out.push('\n'),
                b't' => out.push('\t'),
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                other => out.push(other as char),
            }
            i += 2;
        } else if bytes[i] == b'"' {
            return Some(out);
        } else {
            let ch = resp[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    None
}

fn http_post_json(https: bool, host: &str, port: u16, path: &str, api_key: &str, body: &str) -> Result<String, String> {
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let sess = WinHttpOpen(w("WinRust/1.0").as_ptr(), 1, null(), null(), 0);
        if sess.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let conn = WinHttpConnect(sess, w(host).as_ptr(), port, 0);
        if conn.is_null() {
            WinHttpCloseHandle(sess);
            return Err("WinHttpConnect failed".into());
        }
        let flags = if https { 0x0080_0000 } else { 0 };
        let req = WinHttpOpenRequest(conn, w("POST").as_ptr(), w(path).as_ptr(), null(), null(), null(), flags);
        if req.is_null() {
            WinHttpCloseHandle(conn);
            WinHttpCloseHandle(sess);
            return Err("WinHttpOpenRequest failed".into());
        }
        let hdrs = if api_key.trim().is_empty() {
            "Content-Type: application/json\r\n".to_string()
        } else {
            format!("Content-Type: application/json\r\nAuthorization: Bearer {}\r\n", api_key.trim())
        };
        let wh = w(&hdrs);
        let b = body.as_bytes();
        let ok = WinHttpSendRequest(req, wh.as_ptr(), (wh.len() - 1) as u32, b.as_ptr() as *const c_void, b.len() as u32, b.len() as u32, 0) != 0
            && WinHttpReceiveResponse(req, null_mut()) != 0;
        let mut resp = Vec::new();
        if ok {
            let mut buf = [0u8; 4096];
            let mut read = 0u32;
            while WinHttpReadData(req, buf.as_mut_ptr(), buf.len() as u32, &mut read) != 0 && read > 0 {
                resp.extend_from_slice(&buf[..read as usize]);
            }
        }
        WinHttpCloseHandle(req);
        WinHttpCloseHandle(conn);
        WinHttpCloseHandle(sess);
        if !ok {
            return Err("HTTP request failed".into());
        }
        Ok(String::from_utf8_lossy(&resp).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_protection_and_url_parsing() {
        assert!(looks_like_code("fn main() { let x = foo::bar(); }"));
        assert!(!looks_like_code("Welcome to WinRust productivity suite"));
        assert_eq!(
            parse_http_url("http://127.0.0.1:11434/api/chat"),
            Some((false, "127.0.0.1".into(), 11434, "/api/chat".into()))
        );
        assert_eq!(
            extract_json_content(r#"{"message":{"content":"你好，世界\n"}}"#),
            Some("你好，世界\n".into())
        );
    }
}
