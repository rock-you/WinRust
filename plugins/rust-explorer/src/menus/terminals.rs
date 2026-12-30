//! User-configurable custom terminals (`%APPDATA%\WinRust\terminals.txt`), following the same pattern as `share.txt`.
use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
    ptr,
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW},
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{HMENU, SW_SHOWNORMAL},
    },
};
use winrust_common::t;
use crate::{menu, w, warn};

pub(crate) const MENU_CUSTOM_TERM_BASE: u32 = 0x9200;
pub(crate) const MENU_CUSTOM_TERM_MAX: u32 = 0x92FE;
pub(crate) const MENU_CUSTOM_TERM_EDIT: u32 = 0x92FF;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CustomTerminal {
    pub label: String,
    pub exe: String,
    pub args: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub id: u32,
    pub terminal: CustomTerminal,
}

pub(crate) fn config_path() -> Option<PathBuf> {
    env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\terminals.txt"))
}

pub(crate) fn parse_config(text: &str) -> Vec<CustomTerminal> {
    let mut out = Vec::new();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') { continue; }
        let Some((k, v)) = line.split_once('=') else { continue };
        if !k.trim().eq_ignore_ascii_case("terminal") { continue; }
        let parts: Vec<&str> = v.split('|').map(str::trim).collect();
        if parts.len() < 2 { continue; }
        let label = parts[0];
        let exe = parts[1].trim_matches('"').trim();
        if label.is_empty() || exe.is_empty() { continue; }
        let args = parts.get(2).copied().unwrap_or("").to_string();
        out.push(CustomTerminal { label: label.to_string(), exe: exe.to_string(), args });
    }
    out
}

pub(crate) fn load_entries() -> Vec<Entry> {
    let items = config_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|s| parse_config(&s))
        .unwrap_or_default();
    let cap = (MENU_CUSTOM_TERM_MAX - MENU_CUSTOM_TERM_BASE + 1) as usize;
    items
        .into_iter()
        .take(cap)
        .enumerate()
        .map(|(i, terminal)| Entry { id: MENU_CUSTOM_TERM_BASE + i as u32, terminal })
        .collect()
}

pub(crate) fn is_custom_term_id(id: u32) -> bool {
    (MENU_CUSTOM_TERM_BASE..=MENU_CUSTOM_TERM_MAX).contains(&id)
}

pub(crate) fn edit_label() -> &'static str {
    t!("Изменить…", "Edit…", ar: "تحرير…", ja: "編集…", pt: "Editar…", zh: "编辑…", es: "Editar…", de: "Bearbeiten…", fr: "Modifier…", tr: "Düzenle…", tw: "編輯…", ko: "편집…", uk: "Змінити…", pl: "Edytuj…")
}

/// Appends configured custom terminals and an "Edit…" item to the background `Terminal` submenu.
pub(crate) unsafe fn append_bg_items(term: HMENU) -> Vec<Entry> {
    let entries = load_entries();
    if !entries.is_empty() {
        unsafe { menu::sep(term) };
        for e in &entries {
            unsafe { menu::item(term, e.id as usize, "\u{E756}", &e.terminal.label, false) };
        }
    }
    unsafe {
        menu::sep(term);
        menu::item(term, MENU_CUSTOM_TERM_EDIT as usize, "\u{E713}", edit_label(), false);
    }
    entries
}

pub(crate) fn handle_id(h: HWND, id: u32, entries: &[Entry], dir: &Path) -> bool {
    if id == MENU_CUSTOM_TERM_EDIT {
        open_config_file(h);
        return true;
    }
    let Some(entry) = entries.iter().find(|e| e.id == id) else { return false };
    if let Err(e) = build_command(&entry.terminal, dir).spawn() {
        warn(h, &e.to_string());
    }
    true
}

fn open_config_file(h: HWND) {
    let Some(path) = config_path() else { return };
    if !path.exists() {
        if let Some(dir) = path.parent() { let _ = fs::create_dir_all(dir); }
        let template = "\
# Custom terminals for rust-explorer's context menus.
# Format:
#   terminal = Label | Executable | [Args]
# Placeholders in Args: {dir} (target folder path).
# Working directory is always set to the target folder, so \".\" works safely
# even when folder names contain spaces or special characters.
#
# Examples:
# terminal = Open in Tabby | Tabby.exe | open .
# terminal = Open in WezTerm | wezterm-gui.exe | start --cwd .
# terminal = Open in Alacritty | alacritty.exe | --working-directory .
# terminal = Open in Git Bash | %ProgramFiles%\\Git\\git-bash.exe | --cd=.
";
        let _ = fs::write(&path, template);
    }
    let (verb_w, path_w) = (w("open"), w(&path.to_string_lossy()));
    unsafe { ShellExecuteW(h, verb_w.as_ptr(), path_w.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
}

fn expand_env_vars_with(s: &str, mut lookup: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            if !name.is_empty() && let Some(val) = lookup(name) {
                out.push_str(&val);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('%');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Splits `template` into argv tokens (honoring quotes) and expands `{dir}` single-pass
/// without re-scanning or splitting the substituted folder path.
fn split_args_with_dir(template: &str, dir: &Path) -> Vec<String> {
    let dir_str = dir.to_string_lossy();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut rest = template;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix("{dir}") {
            cur.push_str(&dir_str);
            in_token = true;
            rest = tail;
            continue;
        }
        let mut chars = rest.chars();
        let ch = chars.next().unwrap();
        rest = chars.as_str();
        match quote {
            Some(q) if ch == q => quote = None,
            Some('"') if ch == '\\' && rest.starts_with('"') => {
                cur.push('"');
                rest = &rest[1..];
            }
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                in_token = true;
            }
            None if ch.is_whitespace() => {
                if in_token {
                    out.push(std::mem::take(&mut cur));
                    in_token = false;
                }
            }
            None => {
                cur.push(ch);
                in_token = true;
            }
        }
    }
    if in_token { out.push(cur); }
    out
}

fn app_path_entries(exe_name: &str) -> Vec<String> {
    let sub = w(&format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe_name}"));
    let read = |root: HKEY| -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let r = unsafe {
            RegGetValueW(root, sub.as_ptr(), ptr::null(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len)
        };
        if r != 0 { return None; }
        buf.truncate((len as usize / 2).saturating_sub(1));
        Some(String::from_utf16_lossy(&buf))
    };
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().filter_map(read).collect()
}

fn parse_app_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    let unquoted = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(trimmed).trim();
    (!unquoted.is_empty()).then(|| PathBuf::from(unquoted))
}

fn exe_candidates(exe: &str) -> Vec<String> {
    let mut names = vec![exe.to_string()];
    if !exe.to_ascii_lowercase().ends_with(".exe") {
        names.push(format!("{exe}.exe"));
    }
    names
}

fn find_in_path(path_var: &OsStr, names: &[String]) -> Option<PathBuf> {
    env::split_paths(path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|p| p.is_file()))
}

fn resolve_exe_in(
    exe: &str,
    app_paths: impl IntoIterator<Item = String>,
    path_var: Option<&OsStr>,
    windows_apps: Option<&Path>,
) -> PathBuf {
    if exe.contains('\\') || exe.contains('/') {
        return PathBuf::from(exe);
    }
    let names = exe_candidates(exe);
    app_paths
        .into_iter()
        .filter_map(|raw| parse_app_path(&raw))
        .find(|p| p.is_file())
        .or_else(|| path_var.and_then(|p| find_in_path(p, &names)))
        .or_else(|| {
            let dir = windows_apps?;
            names.iter().map(|n| dir.join(n)).find(|p| p.symlink_metadata().is_ok())
        })
        .unwrap_or_else(|| PathBuf::from(exe))
}

fn resolve_exe(exe: &str) -> PathBuf {
    let expanded = expand_env_vars_with(exe, |name| env::var(name).ok());
    if expanded.contains('\\') || expanded.contains('/') {
        return PathBuf::from(expanded);
    }
    let mut reg_entries = Vec::new();
    for name in exe_candidates(&expanded) {
        reg_entries.extend(app_path_entries(&name));
    }
    let path_var = env::var_os("PATH");
    let win_apps = env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\WindowsApps"));
    resolve_exe_in(&expanded, reg_entries, path_var.as_deref(), win_apps.as_deref())
}

fn build_command(entry: &CustomTerminal, dir: &Path) -> Command {
    let mut cmd = Command::new(resolve_exe(&entry.exe));
    cmd.args(split_args_with_dir(&entry.args, dir)).current_dir(dir);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_terminals_config_with_comments_bom_and_optional_args() {
        let txt = "\u{feff}\
# comment
; semicolon comment
terminal = Open in Tabby | Tabby.exe | open .
terminal = Open in WezTerm | \"C:\\Program Files\\WezTerm\\wezterm-gui.exe\" | start --cwd .
terminal = Plain Shell | C:\\Tools\\term.exe
other = Ignored | foo.exe
terminal = | missing-label.exe
terminal = Missing Exe | \"\"
";
        let got = parse_config(txt);
        assert_eq!(
            got,
            vec![
                CustomTerminal { label: "Open in Tabby".into(), exe: "Tabby.exe".into(), args: "open .".into() },
                CustomTerminal { label: "Open in WezTerm".into(), exe: r"C:\Program Files\WezTerm\wezterm-gui.exe".into(), args: "start --cwd .".into() },
                CustomTerminal { label: "Plain Shell".into(), exe: r"C:\Tools\term.exe".into(), args: String::new() },
            ]
        );
    }

    #[test]
    fn splits_args_and_expands_dir_single_pass() {
        let dir = Path::new(r"C:\my project\ä; {dir} & b");
        assert_eq!(split_args_with_dir("open .", dir), vec!["open", "."]);
        assert_eq!(split_args_with_dir("--cd={dir}", dir), vec![r"--cd=C:\my project\ä; {dir} & b"]);
        assert_eq!(
            split_args_with_dir(r#"start --profile "My Profile" --cwd "{dir}""#, dir),
            vec!["start", "--profile", "My Profile", "--cwd", r"C:\my project\ä; {dir} & b"]
        );
        assert!(split_args_with_dir("   ", dir).is_empty());
    }

    #[test]
    fn expands_env_vars_without_reexpanding_values() {
        let expanded = expand_env_vars_with(r"%LOCALAPPDATA%\Programs\Tabby\Tabby.exe", |k| {
            (k == "LOCALAPPDATA").then(|| r"C:\Users\%OTHER%\AppData\Local".into())
        });
        assert_eq!(expanded, r"C:\Users\%OTHER%\AppData\Local\Programs\Tabby\Tabby.exe");
        assert_eq!(expand_env_vars_with(r"%MISSING%\a.exe", |_| None), r"%MISSING%\a.exe");
    }

    #[test]
    fn resolves_bare_exe_from_app_paths_then_path_then_windows_apps() {
        let root = std::env::temp_dir().join(format!("rx-custom-terms-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (reg_dir, path_dir, apps_dir) = (root.join("reg"), root.join("path"), root.join("apps"));
        fs::create_dir_all(&reg_dir).unwrap();
        fs::create_dir_all(&path_dir).unwrap();
        fs::create_dir_all(&apps_dir).unwrap();
        let (reg_exe, path_exe, apps_exe) = (reg_dir.join("Tabby.exe"), path_dir.join("Tabby.exe"), apps_dir.join("Tabby.exe"));
        fs::write(&reg_exe, b"stub").unwrap();
        fs::write(&path_exe, b"stub").unwrap();
        fs::write(&apps_exe, b"stub").unwrap();
        let joined = env::join_paths([&path_dir]).unwrap();
        let quoted_reg = format!("\"{}\"", reg_exe.display());

        assert_eq!(resolve_exe_in("Tabby.exe", [quoted_reg], Some(&joined), Some(&apps_dir)), reg_exe);
        assert_eq!(resolve_exe_in("Tabby", Vec::<String>::new(), Some(&joined), Some(&apps_dir)), path_exe);
        assert_eq!(resolve_exe_in("Tabby.exe", Vec::<String>::new(), Some(OsStr::new("")), Some(&apps_dir)), apps_exe);
        assert_eq!(resolve_exe_in(r"C:\Custom\Tabby.exe", Vec::<String>::new(), Some(&joined), Some(&apps_dir)), PathBuf::from(r"C:\Custom\Tabby.exe"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_term_ids_are_disjoint_from_share_and_bg_ranges() {
        const {
            assert!(MENU_CUSTOM_TERM_BASE > crate::share::MENU_SHARE_BASE + 0xFF);
            assert!(MENU_CUSTOM_TERM_MAX < MENU_CUSTOM_TERM_EDIT);
        }
        for id in [MENU_CUSTOM_TERM_BASE as usize, MENU_CUSTOM_TERM_MAX as usize, MENU_CUSTOM_TERM_EDIT as usize] {
            assert!(!(crate::viewmode::FIRST..=crate::date_format::LAST).contains(&id));
            assert!(!(crate::ownstyle::FIRST..=crate::ownstyle::LAST).contains(&id));
        }
    }
}
