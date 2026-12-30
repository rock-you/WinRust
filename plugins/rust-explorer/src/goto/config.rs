//! Goto bookmark configuration (`%APPDATA%\WinRust\goto.txt`) parsing, tree building, and atomic edits.
use std::{
    env, fs,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::HWND,
    Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW},
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};
use crate::w;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind { Folder, File, App }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GotoItem {
    /// Nested group path (e.g. `["Work", "MCU"]` for `Work/MCU/Label = Path`), empty for root items.
    pub group: Vec<String>,
    pub label: String,
    pub target: String,
    pub args: String,
    pub admin: bool,
    pub kind: ItemKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GotoConfig {
    /// Explicitly declared empty groups (e.g. `Work/FPGA/` or `[Work/FPGA]`), in file order.
    pub groups: Vec<Vec<String>>,
    pub items: Vec<GotoItem>,
}

#[derive(Default, Debug)]
pub(super) struct GroupNode {
    pub name: String,
    pub items: Vec<GotoItem>,
    pub children: Vec<GroupNode>,
}

pub fn config_path() -> Option<PathBuf> {
    env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\goto.txt"))
}

pub fn infer_kind(target: &str) -> ItemKind {
    let p = Path::new(target);
    if p.is_dir() { return ItemKind::Folder; }
    let low = target.to_ascii_lowercase();
    if [".exe", ".bat", ".cmd", ".lnk", ".msc", ".com"].iter().any(|e| low.ends_with(e)) { return ItemKind::App; }
    if p.is_file() { return ItemKind::File; }
    if !target.contains(['\\', '/']) { return ItemKind::App; }
    if p.extension().is_none() { ItemKind::Folder } else { ItemKind::File }
}

pub(super) fn glyph_for(kind: ItemKind) -> &'static str {
    match kind { ItemKind::Folder => "\u{E8B7}", ItemKind::File => "\u{E8A5}", ItemKind::App => "\u{E7AC}" }
}

fn split_group_segments(s: &str) -> Vec<String> {
    s.split('/').map(str::trim).filter(|seg| !seg.is_empty()).map(str::to_string).collect()
}

fn parse_empty_group_line(line: &str) -> Option<Vec<String>> {
    if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        if !inner.contains('=') {
            let segs = split_group_segments(inner);
            if !segs.is_empty() { return Some(segs); }
        }
    }
    if let Some((lhs, rhs)) = line.split_once('=') {
        if rhs.trim().is_empty() {
            let segs = split_group_segments(lhs);
            if !segs.is_empty() { return Some(segs); }
        }
        return None;
    }
    if line.ends_with('/') && !line.contains(':') && !line.starts_with(r"\\") && !line.starts_with("//") {
        let segs = split_group_segments(line);
        if !segs.is_empty() { return Some(segs); }
    }
    None
}

pub fn parse_config(text: &str) -> GotoConfig {
    let mut cfg = GotoConfig::default();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') { continue; }
        if let Some(grp) = parse_empty_group_line(line) {
            if !cfg.groups.contains(&grp) { cfg.groups.push(grp); }
            continue;
        }
        let (group, label, rhs) = if let Some((lhs, rhs)) = line.split_once('=') {
            let mut segs = split_group_segments(lhs);
            let lbl = segs.pop().unwrap_or_default();
            (segs, lbl, rhs.trim())
        } else {
            let clean = line.trim_matches('"');
            let lbl = Path::new(clean).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| clean.to_string());
            (Vec::new(), lbl, clean)
        };
        let parts: Vec<&str> = rhs.split('|').map(str::trim).collect();
        let target = parts.first().copied().unwrap_or("").trim_matches('"').to_string();
        if target.is_empty() { continue; }
        let (mut args, mut admin) = (String::new(), false);
        for extra in parts.iter().skip(1) {
            if extra.eq_ignore_ascii_case("admin") || extra.eq_ignore_ascii_case("runas") { admin = true; }
            else if !extra.is_empty() && args.is_empty() { args = (*extra).to_string(); }
        }
        let kind = infer_kind(&target);
        let label = if label.is_empty() {
            Path::new(&target).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| target.clone())
        } else { label };
        cfg.items.push(GotoItem { group, label, target, args, admin, kind });
    }
    cfg
}

pub fn load_config() -> GotoConfig {
    config_path().and_then(|p| fs::read_to_string(p).ok()).map(|s| parse_config(&s)).unwrap_or_default()
}

fn ensure_group<'a>(mut node: &'a mut GroupNode, path: &[String]) -> &'a mut GroupNode {
    for seg in path {
        let idx = match node.children.iter().position(|c| c.name == *seg) {
            Some(i) => i,
            None => {
                node.children.push(GroupNode { name: seg.clone(), ..Default::default() });
                node.children.len() - 1
            }
        };
        node = &mut node.children[idx];
    }
    node
}

/// Builds a hierarchical group tree preserving every empty group and intermediate folder (never auto-collapsing).
pub(super) fn build_tree(cfg: &GotoConfig) -> GroupNode {
    let mut root = GroupNode::default();
    for grp in &cfg.groups {
        ensure_group(&mut root, grp);
    }
    for it in &cfg.items {
        ensure_group(&mut root, &it.group).items.push(it.clone());
    }
    root
}

fn sanitize_label(s: &str) -> String {
    s.chars().map(|c| if matches!(c, '=' | '/' | '\r' | '\n') { '_' } else { c }).collect()
}

pub fn append_bookmark_to_text(existing: &str, group: &[String], path: &Path) -> Option<String> {
    let target = path.to_string_lossy();
    let cfg = parse_config(existing);
    if cfg.items.iter().any(|it| it.group == group && it.target.eq_ignore_ascii_case(&target)) { return None; }
    let raw_label = path.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| target.to_string());
    let label = sanitize_label(&raw_label);
    let new_line = if group.is_empty() {
        format!("{label} = {target}")
    } else {
        format!("{}/{label} = {target}", group.join("/"))
    };
    let nl = if existing.contains("\r\n") || !existing.contains('\n') { "\r\n" } else { "\n" };
    if !group.is_empty() {
        let lines: Vec<&str> = existing.lines().collect();
        // 1. Replace an explicit empty-group placeholder (`Group/Sub/` or `Group/Sub/ =`) with the new entry
        if let Some(pos) = lines.iter().position(|l| {
            let t = l.trim();
            !t.starts_with('[') && parse_empty_group_line(t).as_deref() == Some(group)
        }) {
            let mut out = Vec::with_capacity(lines.len());
            for (i, &l) in lines.iter().enumerate() {
                out.push(if i == pos { &new_line } else { l });
            }
            return Some(out.join(nl) + nl);
        }
        // 2. Otherwise insert right after the last line belonging to this group or its `[Group]` header
        let anchor = lines.iter().rposition(|l| {
            let t = l.trim();
            if t.is_empty() || t.starts_with('#') || t.starts_with(';') { return false; }
            if parse_empty_group_line(t).as_deref().is_some_and(|g| g.starts_with(group)) { return true; }
            t.split_once('=').is_some_and(|(lhs, _)| {
                let segs = split_group_segments(lhs);
                segs.len() > group.len() && segs.starts_with(group)
            })
        });
        if let Some(last_idx) = anchor {
            let mut out = Vec::with_capacity(lines.len() + 1);
            for (i, &l) in lines.iter().enumerate() {
                out.push(l);
                if i == last_idx { out.push(&new_line); }
            }
            return Some(out.join(nl) + nl);
        }
    }
    let mut out = existing.to_string();
    if !out.is_empty() && !out.ends_with('\n') { out.push_str(nl); }
    out.push_str(&new_line);
    out.push_str(nl);
    Some(out)
}

fn default_template() -> &'static str {
    "# [Group/Subgroup/]Label = Path or command [| args] [| admin]\r\n# Empty group: Group/  or  Group/Subgroup/\r\n"
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("txt.{}.tmp", std::process::id()));
    fs::write(&tmp, text)?;
    let (src_w, dst_w) = (w(&tmp.to_string_lossy()), w(&path.to_string_lossy()));
    if unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_REPLACE_EXISTING) } != 0 {
        return Ok(());
    }
    let _ = fs::remove_file(&tmp);
    fs::write(path, text)
}

pub(super) fn append_bookmark(path: &Path, group: &[String]) -> std::io::Result<()> {
    let Some(cfg) = config_path() else { return Ok(()) };
    if let Some(dir) = cfg.parent() { fs::create_dir_all(dir)?; }
    let existing = fs::read_to_string(&cfg).unwrap_or_else(|_| default_template().to_string());
    if let Some(updated) = append_bookmark_to_text(&existing, group, path) { write_atomic(&cfg, &updated)?; }
    Ok(())
}

pub(super) fn open_config_file(h: HWND) {
    let Some(cfg) = config_path() else { return };
    if !cfg.exists() {
        if let Some(dir) = cfg.parent() { let _ = fs::create_dir_all(dir); }
        let _ = fs::write(&cfg, default_template());
    }
    let (v, p) = (w("open"), w(&cfg.to_string_lossy()));
    unsafe { ShellExecuteW(h, v.as_ptr(), p.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_groups_empty_groups_and_preserves_intermediate_folders() {
        let txt = "\
# header
Projects/WinRust = C:\\Windows
Tools/Notepad = notepad.exe | -n | admin
Work/MCU/SmartCar = C:\\Projects\\Car
Work/FPGA/
Work/EmptyEq =
[EmptyRoot]
Docs/Notes = C:\\demo\\notes.md
C:\\Windows\\notepad.exe
";
        let cfg = parse_config(txt);
        assert_eq!(cfg.groups, vec![vec!["Work", "FPGA"], vec!["Work", "EmptyEq"], vec!["EmptyRoot"]]);
        assert_eq!(cfg.items.len(), 5);
        assert_eq!(cfg.items[0].group, vec!["Projects"]);
        assert_eq!(cfg.items[0].kind, ItemKind::Folder);
        assert_eq!(cfg.items[1].group, vec!["Tools"]);
        assert_eq!(cfg.items[1].kind, ItemKind::App);
        assert_eq!(cfg.items[1].args, "-n");
        assert!(cfg.items[1].admin);
        assert_eq!(cfg.items[2].group, vec!["Work", "MCU"]);
        assert_eq!(cfg.items[2].label, "SmartCar");
        assert_eq!(cfg.items[3].kind, ItemKind::File);
        assert_eq!(cfg.items[4].kind, ItemKind::App);

        // Tree preserves single-child intermediate folders AND empty groups without collapsing
        let tree = build_tree(&cfg);
        let work = tree.children.iter().find(|c| c.name == "Work").unwrap();
        assert!(work.items.is_empty());
        assert_eq!(work.children.len(), 3);
        let mcu = work.children.iter().find(|c| c.name == "MCU").unwrap();
        assert_eq!(mcu.items.len(), 1);
        assert_eq!(mcu.items[0].label, "SmartCar");
        let fpga = work.children.iter().find(|c| c.name == "FPGA").unwrap();
        assert!(fpga.items.is_empty() && fpga.children.is_empty());
        assert!(tree.children.iter().any(|c| c.name == "EmptyRoot"));
    }

    #[test]
    fn append_bookmark_supports_nested_middle_and_empty_groups_preserving_crlf() {
        let base = "Folders/WinRust = F:\\WinRust\nTools/Notepad = notepad.exe\n";
        let folders = vec!["Folders".to_string()];
        assert!(append_bookmark_to_text(base, &folders, Path::new(r"f:\winrust")).is_none());
        let grouped = append_bookmark_to_text(base, &folders, Path::new(r"C:\Temp\a=b")).unwrap();
        assert!(!grouped.contains("\r\n"));
        let lines: Vec<&str> = grouped.lines().collect();
        assert_eq!(lines[1], r"Folders/a_b = C:\Temp\a=b");
        assert_eq!(lines[2], "Tools/Notepad = notepad.exe");

        // Adding into an empty group replaces its trailing-slash placeholder while preserving CRLF
        let crlf_base = "Work/MCU/SmartCar = E:\\Car\r\nWork/FPGA/\r\n";
        let added_empty = append_bookmark_to_text(crlf_base, &["Work".into(), "FPGA".into()], Path::new(r"E:\Board")).unwrap();
        assert_eq!(added_empty, "Work/MCU/SmartCar = E:\\Car\r\nWork/FPGA/Board = E:\\Board\r\n");

        // Adding directly into an intermediate folder (Work) when it only holds nested subgroups (including spaces around `/`)
        let added_mid = append_bookmark_to_text("Work / MCU / SmartCar = E:\\Car\r\nOther = C:\\Other\r\n", &["Work".into()], Path::new(r"E:\Overview")).unwrap();
        assert_eq!(added_mid, "Work / MCU / SmartCar = E:\\Car\r\nWork/Overview = E:\\Overview\r\nOther = C:\\Other\r\n");

        // Adding into an empty group declared with `Group =` replaces that placeholder
        let added_eq = append_bookmark_to_text("Work/EmptyEq =\r\n", &["Work".into(), "EmptyEq".into()], Path::new(r"E:\Notes")).unwrap();
        assert_eq!(added_eq, "Work/EmptyEq/Notes = E:\\Notes\r\n");
    }
}
