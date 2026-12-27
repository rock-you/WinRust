//! On-demand multi-threaded SIMD (`memchr::memmem`) document content search (`content:`).
//! Pre-filters paths via MFT, strictly skips OneDrive/cloud placeholders, and extracts text from
//! plain text/source, OOXML (`.docx`/`.xlsx`/`.pptx` via `winrust_common::zipx`), and basic PDF streams.
#![allow(dead_code)]
use memchr::memmem;
use std::{
    fs,
    io::Read,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use winrust_common::zipx;

const CLOUD_ATTRS: u32 = 0x1000 | 0x0004_0000 | 0x0040_0000; // OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentQuery {
    pub scope: Option<String>,
    pub ext_filter: Option<String>,
    pub needle: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentHit {
    pub path: String,
    pub line_no: usize,
    pub snippet: String,
}

/// Parses `content:*.rs my_fn` or `content:D:\proj hello` or `content:needle`.
pub fn parse_query(raw: &str) -> Option<ContentQuery> {
    let rest = raw.trim().strip_prefix("content:")?.trim();
    if rest.is_empty() {
        return None;
    }
    let mut parts = rest.splitn(2, char::is_whitespace);
    let first = parts.next().unwrap_or("");
    if let Some(tail) = parts.next().map(str::trim).filter(|t| !t.is_empty()) {
        if let Some(ext) = first.strip_prefix("*.") {
            return Some(ContentQuery {
                scope: None,
                ext_filter: Some(ext.to_ascii_lowercase()),
                needle: tail.to_string(),
            });
        }
        if first.contains('\\') || first.contains(':') {
            return Some(ContentQuery {
                scope: Some(first.to_ascii_lowercase()),
                ext_filter: None,
                needle: tail.to_string(),
            });
        }
    }
    Some(ContentQuery {
        scope: None,
        ext_filter: None,
        needle: rest.to_string(),
    })
}

pub fn is_cloud_placeholder(attrs: u32) -> bool {
    attrs & CLOUD_ATTRS != 0
}

pub fn is_text_or_doc_ext(p: &Path) -> bool {
    let Some(ext) = p.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "txt" | "md" | "rs" | "toml" | "json" | "yaml" | "yml" | "xml" | "html" | "htm" | "css" | "js" | "ts"
            | "tsx" | "jsx" | "py" | "c" | "cpp" | "h" | "hpp" | "cs" | "go" | "java" | "ps1" | "bat" | "sh"
            | "ini" | "cfg" | "conf" | "log" | "csv" | "sql" | "rhai" | "docx" | "xlsx" | "pptx" | "pdf"
    )
}

fn strip_xml_tags(xml: &[u8]) -> String {
    let s = String::from_utf8_lossy(xml);
    let mut out = String::with_capacity(s.len() / 2);
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with(' ') && !out.ends_with('\n') {
                    out.push(' ');
                }
            }
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn extract_ooxml_text(path: &Path, ext: &str) -> Option<String> {
    let entries = match ext {
        "docx" => vec!["word/document.xml"],
        "xlsx" => vec!["xl/sharedStrings.xml"],
        "pptx" => vec!["ppt/slides/slide1.xml", "ppt/slides/slide2.xml", "ppt/slides/slide3.xml"],
        _ => return None,
    };
    let mut combined = String::new();
    for entry in entries {
        if let Ok(bytes) = zipx::read_entry_bytes(path, entry, 8 << 20) {
            combined.push_str(&strip_xml_tags(&bytes));
            combined.push('\n');
        }
    }
    (!combined.trim().is_empty()).then_some(combined)
}

fn extract_pdf_text(path: &Path, max_bytes: usize) -> Option<String> {
    const MAX_TOTAL_INFLATE: u64 = 8 << 20;
    const MAX_OUT_BYTES: usize = 2 << 20;
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes as u64 {
        return None;
    }
    let raw = fs::read(path).ok()?;
    if raw.len() > max_bytes {
        return None;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut total_inflated = 0u64;
    let mut out = String::new();
    // Extract literal PDF text strings `(...)` and inflate FlateDecode streams within a strict byte & time budget.
    let mut i = 0;
    while i < raw.len() {
        if out.len() >= MAX_OUT_BYTES || std::time::Instant::now() >= deadline {
            break;
        }
        if raw[i] == b'(' {
            i += 1;
            let mut s = Vec::new();
            let mut depth = 1;
            while i < raw.len() && depth > 0 {
                if raw[i] == b'\\' && i + 1 < raw.len() {
                    s.push(raw[i + 1]);
                    i += 2;
                    continue;
                }
                if raw[i] == b'(' {
                    depth += 1;
                } else if raw[i] == b')' {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                s.push(raw[i]);
                i += 1;
            }
            let text = String::from_utf8_lossy(&s);
            if text.chars().any(|c| c.is_alphanumeric()) {
                out.push_str(&text);
                out.push('\n');
            }
        } else if raw[i..].starts_with(b"stream\r\n") || raw[i..].starts_with(b"stream\n") {
            let start = if raw[i..].starts_with(b"stream\r\n") { i + 8 } else { i + 7 };
            if let Some(end_rel) = memmem::find(&raw[start..], b"endstream") {
                let chunk = &raw[start..start + end_rel];
                if chunk.len() > 2 && chunk[0] == 0x78 && total_inflated < MAX_TOTAL_INFLATE {
                    let mut dec = Vec::new();
                    let mut written = 0u64;
                    let budget = MAX_TOTAL_INFLATE - total_inflated;
                    if zipx::inflate(&chunk[2..], &mut dec, &mut |n| {
                        written += n;
                        written <= (2 << 20).min(budget)
                    }).is_ok() {
                        total_inflated += written;
                        let dec_s = String::from_utf8_lossy(&dec);
                        for line in dec_s.lines() {
                            if line.contains('(') && line.contains(')') {
                                out.push_str(line);
                                out.push('\n');
                            }
                        }
                    }
                }
                i = start + end_rel + 9;
                continue;
            }
            i += 6;
        } else {
            i += 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn read_searchable_text(path: &Path, max_bytes: usize) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() as usize > max_bytes {
        return None;
    }
    if is_cloud_placeholder(meta.file_attributes()) {
        return None;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "docx" | "xlsx" | "pptx" => extract_ooxml_text(path, &ext),
        "pdf" => extract_pdf_text(path, max_bytes),
        _ => {
            let f = fs::File::open(path).ok()?;
            let mut buf = Vec::with_capacity(meta.len().min(max_bytes as u64) as usize);
            f.take(max_bytes as u64).read_to_end(&mut buf).ok()?;
            // Skip NUL-heavy binary files unless UTF-16LE BOM
            if buf.starts_with(&[0xFF, 0xFE]) {
                let u16s: Vec<u16> = buf[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                return Some(String::from_utf16_lossy(&u16s));
            }
            if buf.iter().take(1024).filter(|&&b| b == 0).count() > 8 {
                return None;
            }
            Some(String::from_utf8_lossy(&buf).into_owned())
        }
    }
}

/// Scans `paths` in parallel using SIMD `memmem::Finder`, respecting `cancel` and `max_hits`.
pub fn search_paths(
    paths: &[PathBuf],
    needle: &str,
    max_file_bytes: usize,
    max_hits: usize,
    cancel: &Arc<AtomicBool>,
) -> Vec<ContentHit> {
    let needle_low = needle.to_ascii_lowercase();
    if needle_low.is_empty() || paths.is_empty() {
        return Vec::new();
    }
    let finder = memmem::Finder::new(needle_low.as_bytes());
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(6);
    let chunk = paths.len().div_ceil(threads).max(1);

    let finder_ref = &finder;
    let needle_ref = &needle_low;
    std::thread::scope(|s| {
        let mut handles = Vec::new();
        for ch in paths.chunks(chunk) {
            handles.push(s.spawn(move || {
                let mut local = Vec::new();
                for p in ch {
                    if cancel.load(Relaxed) || local.len() >= max_hits {
                        break;
                    }
                    let Some(text) = read_searchable_text(p, max_file_bytes) else { continue };
                    let low = text.to_ascii_lowercase();
                    if finder_ref.find(low.as_bytes()).is_some() {
                        for (idx, line) in text.lines().enumerate() {
                            if line.to_ascii_lowercase().contains(needle_ref.as_str()) {
                                let snip: String = line.trim().chars().take(120).collect();
                                local.push(ContentHit {
                                    path: p.to_string_lossy().into_owned(),
                                    line_no: idx + 1,
                                    snippet: snip,
                                });
                                break;
                            }
                        }
                    }
                }
                local
            }));
        }
        let mut out = Vec::new();
        for h in handles {
            if let Ok(mut part) = h.join() {
                out.append(&mut part);
            }
        }
        out.truncate(max_hits);
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_content_queries_and_scans_text_and_ooxml() {
        let q1 = parse_query("content:*.rs WinRust").unwrap();
        assert_eq!(q1.ext_filter.as_deref(), Some("rs"));
        assert_eq!(q1.needle, "WinRust");

        let q2 = parse_query(r"content:D:\code\WinRust search").unwrap();
        assert_eq!(q2.scope.as_deref(), Some(r"d:\code\winrust"));
        assert_eq!(q2.needle, "search");

        let dir = std::env::temp_dir().join(format!("winrust-content-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let txt = dir.join("note.rs");
        fs::write(&txt, "fn hello() {\n    // WinRust SIMD content search\n}\n").unwrap();

        let docx = dir.join("doc.docx");
        let mut w = zipx::Writer::new(fs::File::create(&docx).unwrap());
        let xml_tmp = dir.join("document.xml");
        fs::write(&xml_tmp, "<w:p><w:t>Hello WinRust DocxBody</w:t></w:p>").unwrap();
        w.add_prepared(zipx::prepare("word/document.xml".into(), &xml_tmp).unwrap()).unwrap();
        w.finish().unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let hits = search_paths(&[txt.clone(), docx.clone()], "WinRust", 4 << 20, 20, &cancel);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.path.ends_with("note.rs") && h.line_no == 2));
        assert!(hits.iter().any(|h| h.path.ends_with("doc.docx") && h.snippet.contains("DocxBody")));

        assert!(is_cloud_placeholder(0x0004_0000));
        assert!(!is_cloud_placeholder(0x20));
        let _ = fs::remove_dir_all(&dir);
    }
}
