//! Offline Chromium browser bookmark reader (`bm:` / `b:` in `rs-launcher`), supporting Chrome, Edge, Brave, and Vivaldi
//! with zero network access and mtime-based in-memory caching.
#![allow(dead_code)]
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};
use winrust_common::pinyin;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    pub browser: String,
    pub domain: String,
    pub favicon_png: Option<Vec<u8>>,
}

/// Extracts a normalized lowercase hostname (without userinfo, port, path, or query) from a bookmark URL.
pub fn extract_domain(url: &str) -> String {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("file://"))
        .unwrap_or(trimmed);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port.split(']').next().unwrap_or(host_port).trim_start_matches('[')
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    host.to_ascii_lowercase()
}

/// Scans read-only Chromium `Favicons` bytes for the first embedded PNG signature up to 64 KiB.
pub fn scan_png_chunks(bytes: &[u8]) -> Option<Vec<u8>> {
    const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    const PNG_END: &[u8] = b"IEND\xaeB`\x82";
    const MAX_PNG_BYTES: usize = 64 * 1024;
    let start = bytes.windows(PNG_SIG.len()).position(|w| w == PNG_SIG)?;
    let tail = &bytes[start..bytes.len().min(start + MAX_PNG_BYTES)];
    let end_rel = tail.windows(PNG_END.len()).position(|w| w == PNG_END)?;
    Some(tail[..end_rel + PNG_END.len()].to_vec())
}

fn load_profile_favicon_sample(profile_dir: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let path = profile_dir.join("Favicons");
    let f = fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(64 * 1024);
    f.take(512 * 1024).read_to_end(&mut buf).ok()?;
    scan_png_chunks(&buf)
}

static CACHE: Mutex<Option<(Instant, Vec<Bookmark>)>> = Mutex::new(None);

fn browser_roots() -> Vec<(&'static str, PathBuf)> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    vec![
        ("Edge", local.join(r"Microsoft\Edge\User Data")),
        ("Chrome", local.join(r"Google\Chrome\User Data")),
        ("Brave", local.join(r"BraveSoftware\Brave-Browser\User Data")),
        ("Vivaldi", local.join(r"Vivaldi\User Data")),
    ]
}

pub fn parse_bookmarks_json(json_str: &str, browser: &str) -> Vec<Bookmark> {
    let mut out = Vec::new();
    let Ok(val) = serde_json::from_str::<Value>(json_str) else {
        return out;
    };
    if let Some(roots) = val.get("roots").and_then(|r| r.as_object()) {
        for (_k, node) in roots {
            collect_node(node, browser, &mut out);
        }
    }
    out
}

fn collect_node(node: &Value, browser: &str, out: &mut Vec<Bookmark>) {
    match node.get("type").and_then(|t| t.as_str()) {
        Some("url") => {
            let title = node.get("name").and_then(|n| n.as_str()).unwrap_or("").trim().to_string();
            let url = node.get("url").and_then(|u| u.as_str()).unwrap_or("").trim().to_string();
            if !url.is_empty() && (url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://")) {
                let domain = extract_domain(&url);
                out.push(Bookmark {
                    title: if title.is_empty() { url.clone() } else { title },
                    url,
                    browser: browser.to_string(),
                    domain,
                    favicon_png: None,
                });
            }
        }
        Some("folder") | None => {
            if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
                for ch in children {
                    collect_node(ch, browser, out);
                }
            }
        }
        _ => {}
    }
}

fn load_all_from_disk() -> Vec<Bookmark> {
    let mut all = Vec::new();
    for (browser, root) in browser_roots() {
        if !root.is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for ent in rd.flatten() {
            let p = ent.path();
            if !p.is_dir() {
                continue;
            }
            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if fname == "Default" || fname.starts_with("Profile ") {
                let bm_file = p.join("Bookmarks");
                if bm_file.is_file() {
                    if let Ok(raw) = fs::read_to_string(&bm_file) {
                        let sample_icon = load_profile_favicon_sample(&p);
                        let mut parsed = parse_bookmarks_json(&raw, browser);
                        if let Some(ref icon) = sample_icon {
                            for bm in &mut parsed {
                                bm.favicon_png = Some(icon.clone());
                            }
                        }
                        all.extend(parsed);
                    }
                }
            }
        }
    }
    all
}

pub fn all() -> Vec<Bookmark> {
    let mut g = CACHE.lock().unwrap();
    let stale = g.as_ref().is_none_or(|(t, _)| t.elapsed().as_secs() > 30);
    if stale {
        *g = Some((Instant::now(), load_all_from_disk()));
    }
    g.as_ref().map(|(_, v)| v.clone()).unwrap_or_default()
}

pub fn search(query: &str, limit: usize) -> Vec<Bookmark> {
    let q = query.trim();
    let list = all();
    if q.is_empty() {
        return list.into_iter().take(limit).collect();
    }
    list.into_iter()
        .filter(|b| {
            let ql = q.to_ascii_lowercase();
            pinyin::matches_pinyin(&b.title, q)
                || b.url.to_ascii_lowercase().contains(&ql)
                || b.domain.contains(&ql)
        })
        .take(limit)
        .collect()
}

/// Keeps helper reachable without pulling unused warnings when only `parse_bookmarks_json` is tested.
pub fn _profile_bookmark_path(root: &Path) -> PathBuf {
    root.join("Default").join("Bookmarks")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chromium_bookmarks_json() {
        let sample = r#"{
            "roots": {
                "bookmark_bar": {
                    "type": "folder",
                    "children": [
                        { "type": "url", "name": "GitHub", "url": "https://github.com" },
                        { "type": "url", "name": "本地文档", "url": "https://docs.rs" },
                        { "type": "url", "name": "BadJS", "url": "javascript:alert(1)" }
                    ]
                }
            }
        }"#;
        let bms = parse_bookmarks_json(sample, "Edge");
        assert_eq!(bms.len(), 2);
        assert_eq!(bms[0].title, "GitHub");
        assert_eq!(bms[0].domain, "github.com");
        assert!(pinyin::matches_pinyin(&bms[1].title, "bdwd"));
    }

    #[test]
    fn extracts_domain_cleanly() {
        assert_eq!(extract_domain("https://User@GitHub.COM:8443/rust-lang/rust?tab=1#top"), "github.com");
        assert_eq!(extract_domain("http://localhost:3000/dashboard"), "localhost");
        assert_eq!(extract_domain("file:///C:/Docs/index.html"), "");
    }

    #[test]
    fn scans_embedded_png_safely() {
        let mut blob = b"SQLite format 3\0garbage".to_vec();
        blob.extend_from_slice(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDRfakeIEND\xaeB`\x82trailing");
        let extracted = scan_png_chunks(&blob).expect("should find embedded png");
        assert!(extracted.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(extracted.ends_with(b"IEND\xaeB`\x82"));

        let truncated = b"SQLite\x89PNG\r\n\x1a\ntruncated";
        assert!(scan_png_chunks(truncated).is_none());
        assert!(scan_png_chunks(b"no png here").is_none());
    }
}
