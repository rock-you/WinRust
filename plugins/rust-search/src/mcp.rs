//! Opt-in read-only Model Context Protocol (`rs --mcp`) JSON-RPC 2.0 stdio server.
//! Hardened with `search.mcp_enabled` gate and `mcp_deny_globs` secret-path filtering.
#![allow(dead_code)]
use crate::content;
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};
use winrust_common::{config, search as win_search};

const HARD_DENY_PARTS: &[&str] = &[
    "/.ssh/",
    "\\.ssh\\",
    "/.aws/",
    "\\.aws\\",
    "/.gnupg/",
    "\\.gnupg\\",
    "/.env",
    "\\.env",
    "login data",
    "cookies",
    "id_rsa",
    "id_ed25519",
    ".pfx",
    ".pem",
];

pub fn is_path_denied(path: &str, extra_globs: &[String]) -> bool {
    let low = path.to_ascii_lowercase();
    if HARD_DENY_PARTS.iter().any(|p| low.contains(p)) {
        return true;
    }
    let norm = low.replace('\\', "/");
    for g in extra_globs {
        let pat = g.trim().to_ascii_lowercase().replace('\\', "/");
        let core = pat.trim_matches('*').trim_matches('/');
        if !core.is_empty() && norm.contains(core) {
            return true;
        }
    }
    false
}

/// The string-level check, plus the check a plain glob cannot do: symlinks and directory junctions anywhere
/// along the path may point INTO a denied place (`docs\ssh -> ~/.ssh`, `D:\proj\.env -> ~/secrets.env`), so the
/// whole chain is resolved once. MCP is opt-in and its result lists are short (a few hundred paths at most), so
/// the extra canonicalize per surviving path is affordable.
pub fn is_path_denied_deep(path: &str, extra_globs: &[String]) -> bool {
    if is_path_denied(path, extra_globs) {
        return true;
    }
    if let Ok(canon) = std::fs::canonicalize(path) {
        let c = canon.to_string_lossy();
        if c != path && is_path_denied(&c, extra_globs) {
            return true;
        }
    }
    false
}

pub fn handle_rpc_line(line: &str, cfg: &config::SearchConfig) -> Option<Value> {
    let req: Value = serde_json::from_str(line).ok()?;
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    if id.is_none() && method.starts_with("notifications/") {
        return None;
    }
    let resp = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "winrust-search-mcp", "version": "0.9.0" }
            }
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": [
                    {
                        "name": "search_files",
                        "description": "Search indexed NTFS file paths on Windows.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "query": { "type": "string" },
                                "limit": { "type": "integer", "default": 20 }
                            },
                            "required": ["query"]
                        }
                    },
                    {
                        "name": "search_content",
                        "description": "Search text inside matching local documents (Office/PDF/source).",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "path_query": { "type": "string" },
                                "needle": { "type": "string" },
                                "limit": { "type": "integer", "default": 15 }
                            },
                            "required": ["path_query", "needle"]
                        }
                    },
                    {
                        "name": "list_recent",
                        "description": "List recent user files matching an optional filter.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "query": { "type": "string", "default": "" },
                                "limit": { "type": "integer", "default": 20 }
                            }
                        }
                    }
                ]
            }
        }),
        "tools/call" => {
            if !cfg.mcp_enabled {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32001, "message": "WinRust MCP server is disabled in Settings (search.mcp_enabled = false)" }
                })
            } else {
                let params = req.get("params").cloned().unwrap_or(json!({}));
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let text = dispatch_tool(name, &args, cfg);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "content": [{ "type": "text", "text": text }] }
                })
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Unknown method: {method}") }
        }),
    };
    Some(resp)
}

fn dispatch_tool(name: &str, args: &Value, cfg: &config::SearchConfig) -> String {
    match name {
        "search_files" => {
            let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("").trim();
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).min(100) as usize;
            let hits: Vec<String> = win_search::ask_all(q)
                .into_iter()
                .filter(|p| !is_path_denied_deep(p, &cfg.mcp_deny_globs))
                .take(limit)
                .collect();
            hits.join("\n")
        }
        "search_content" => {
            let pq = args.get("path_query").and_then(|v| v.as_str()).unwrap_or("").trim();
            let needle = args.get("needle").and_then(|v| v.as_str()).unwrap_or("").trim();
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(15).min(50) as usize;
            let paths: Vec<PathBuf> = win_search::ask_all(pq)
                .into_iter()
                .filter(|p| !is_path_denied_deep(p, &cfg.mcp_deny_globs))
                .map(PathBuf::from)
                .take(300)
                .collect();
            let cancel = Arc::new(AtomicBool::new(false));
            let hits = content::search_paths(&paths, needle, cfg.content_max_file_mb * 1024 * 1024, limit, &cancel);
            hits.into_iter()
                .map(|h| format!("{}:{}: {}", h.path, h.line_no, h.snippet))
                .collect::<Vec<_>>()
                .join("\n")
        }
        "list_recent" => {
            let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("").trim();
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).min(50) as usize;
            let base = if q.is_empty() { ".txt" } else { q };
            win_search::ask_all(base)
                .into_iter()
                .filter(|p| !is_path_denied_deep(p, &cfg.mcp_deny_globs))
                .take(limit)
                .collect::<Vec<_>>()
                .join("\n")
        }
        other => format!("Unknown tool: {other}"),
    }
}

pub fn run_stdio() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let cfg = config::load().search;
        if let Some(resp) = handle_rpc_line(&line, &cfg) {
            let _ = writeln!(out, "{resp}");
            let _ = out.flush();
        }
    }
}

pub fn status_json(drives: &[char], mcp_enabled: bool, exclude_count: usize) -> String {
    let drive_strs: Vec<String> = drives.iter().map(|c| c.to_string()).collect();
    json!({ "ok": true, "drives": drive_strs, "mcp_enabled": mcp_enabled, "exclude_count": exclude_count }).to_string()
}

pub fn search_json(query: &str, paths: &[String]) -> String {
    json!({ "ok": true, "query": query, "count": paths.len(), "paths": paths }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_enforces_opt_in_gate_and_deny_globs() {
        let mut cfg = config::SearchConfig::default();
        assert!(!cfg.mcp_enabled);
        assert!(is_path_denied(r"C:\Users\alice\.ssh\id_rsa", &cfg.mcp_deny_globs));
        assert!(is_path_denied(r"D:\app\.env.production", &cfg.mcp_deny_globs));
        assert!(!is_path_denied(r"D:\code\WinRust\README.md", &cfg.mcp_deny_globs));

        let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_files","arguments":{"query":"readme"}}}"#;
        let blocked = handle_rpc_line(call, &cfg).unwrap();
        assert!(blocked.get("error").is_some());

        cfg.mcp_enabled = true;
        let init = handle_rpc_line(r#"{"jsonrpc":"2.0","id":2,"method":"initialize"}"#, &cfg).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "winrust-search-mcp");
    }

    #[test]
    fn mcp_deep_deny_catches_a_symlink_pointing_into_a_denied_place() {
        let dir = std::env::temp_dir().join(format!("winrust-mcp-esc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::create_dir_all(dir.join(".ssh")).unwrap();
        std::fs::write(dir.join(".ssh").join("authorized_keys"), "secret").unwrap();
        // a clean-looking name that is a junction/symlink into the denied .ssh directory ("authorized_keys" is
        // deliberately NOT in HARD_DENY_PARTS: only the resolved .ssh component may trip the deny)
        let link = dir.join("docs").join("ssh");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(dir.join(".ssh"), &link).is_ok();
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(dir.join(".ssh"), &link).is_ok();
        if !made {
            let _ = std::fs::remove_dir_all(&dir);
            return; // no symlink privilege on this account: the string-level checks still ran above
        }
        let cfg = config::SearchConfig::default();
        let clean = dir.join("docs").join("ssh").join("authorized_keys").to_string_lossy().into_owned();
        assert!(!is_path_denied(&clean, &cfg.mcp_deny_globs), "the plain glob must NOT see through the reparse point");
        assert!(is_path_denied_deep(&clean, &cfg.mcp_deny_globs), "the resolved target is denied");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_json_builders_emit_valid_objects() {
        let s = status_json(&['C', 'D'], false, 1);
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["mcp_enabled"], false);
        assert_eq!(v["drives"], json!(["C", "D"]));
        assert_eq!(v["exclude_count"], 1);

        let r = search_json("hello", &[r"C:\a.txt".into()]);
        let vr: Value = serde_json::from_str(&r).unwrap();
        assert_eq!(vr["ok"], true);
        assert_eq!(vr["query"], "hello");
        assert_eq!(vr["count"], 1);
        assert_eq!(vr["paths"], json!([r"C:\a.txt"]));
    }
}
