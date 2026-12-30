//! Remote desktop and VM foreground detection (built-in allowlist, Java VNC cmdline, and user rules).

use super::*;
use std::time::SystemTime;

const USER_RULES_FILE: &str = "topbar-remote-apps.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Clause {
    Exe(String),
    Class(String),
    Title(String),
    Cmd(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RemoteRule {
    clauses: Vec<Clause>,
}

/// True for standard dialogs, menus, and tooltips (e.g. mstsc's connection dialog) that must stay local.
fn is_standard_popup_class(class: &str) -> bool {
    matches!(class, "#32770" | "#32768" | "tooltips_class32")
}

/// True when `exe_file` is a Java runtime that can host a VNC viewer (e.g. ZS-Desktop / TurboVNC).
fn is_java_exe(exe_file: &str) -> bool {
    exe_file.eq_ignore_ascii_case("javaw.exe") || exe_file.eq_ignore_ascii_case("java.exe")
}

/// True when a Java process command line identifies a known VNC viewer rather than an ordinary Java app.
pub(super) fn is_java_vnc_cmdline(cmdline: &str) -> bool {
    let lower = cmdline.to_ascii_lowercase();
    ["zs-desktop.jar", "vncviewer.jar", "turbovnc"]
        .iter()
        .any(|needle| lower.contains(needle))
}

/// True when the foreground window is a built-in remote desktop or VM session that owns Win / Alt+Tab keys (#771).
pub(super) fn is_remote_desktop_window(class: &str, exe_file: &str) -> bool {
    if is_standard_popup_class(class) {
        return false;
    }
    if matches!(class, "TscShellContainerClass" | "TSSHELLWND" | "VMUIFrame" | "VMPlayerFrame") {
        return true;
    }
    let file = exe_file.to_ascii_lowercase();
    matches!(
        file.as_str(),
        "sunloginclient.exe"
            | "orayremote.exe"
            | "todesk.exe"
            | "anydesk.exe"
            | "rustdesk.exe"
            | "teamviewer.exe"
            | "parsecd.exe"
            | "moonlight.exe"
            | "vncviewer.exe"
            | "tvnviewer.exe"
            | "vmware-vmrc.exe"
            | "horizon-protocol.exe"
            | "vmware-remotemks.exe"
            | "remotemks.exe"
            | "virtualboxvm.exe"
            | "vmconnect.exe"
            | "nxplayer.exe"
    ) || file.starts_with("qemu-system-")
}

/// Parses `%APPDATA%\topbar-remote-apps.txt`.
/// One rule per line (`#` or `;` starts a comment). Clauses on a line combine with `&&`:
/// bare `name.exe` or `exe:name.exe` (exact exe basename), `class:Cls` (exact class),
/// `title:Sub` (window title substring), `cmd:Sub` (command-line substring), all case-insensitive.
pub(super) fn parse_user_rules(text: &str) -> Vec<RemoteRule> {
    text.lines().filter_map(parse_rule_line).collect()
}

fn parse_rule_line(raw: &str) -> Option<RemoteRule> {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
        return None;
    }
    let mut clauses = Vec::new();
    for part in line.split("&&") {
        clauses.push(parse_clause(part.trim())?);
    }
    (!clauses.is_empty()).then_some(RemoteRule { clauses })
}

fn parse_clause(token: &str) -> Option<Clause> {
    if token.is_empty() {
        return None;
    }
    if let Some((prefix, val)) = token.split_once(':') {
        let val = val.trim().to_ascii_lowercase();
        if val.is_empty() {
            return None;
        }
        return match prefix.trim().to_ascii_lowercase().as_str() {
            "exe" => Some(Clause::Exe(val)),
            "class" => Some(Clause::Class(val)),
            "title" => Some(Clause::Title(val)),
            "cmd" => Some(Clause::Cmd(val)),
            _ => None,
        };
    }
    Some(Clause::Exe(token.to_ascii_lowercase()))
}

impl RemoteRule {
    fn cheap_matches(&self, class_lower: &str, exe_lower: &str) -> bool {
        self.clauses.iter().all(|c| match c {
            Clause::Exe(v) => exe_lower == v,
            Clause::Class(v) => class_lower == v,
            Clause::Title(_) | Clause::Cmd(_) => true,
        })
    }

    fn needs_title(&self) -> bool {
        self.clauses.iter().any(|c| matches!(c, Clause::Title(_)))
    }

    fn needs_cmd(&self) -> bool {
        self.clauses.iter().any(|c| matches!(c, Clause::Cmd(_)))
    }

    fn matches(&self, class_lower: &str, exe_lower: &str, title_lower: Option<&str>, cmd_lower: Option<&str>) -> bool {
        self.clauses.iter().all(|c| match c {
            Clause::Exe(v) => exe_lower == v,
            Clause::Class(v) => class_lower == v,
            Clause::Title(v) => title_lower.is_some_and(|t| t.contains(v)),
            Clause::Cmd(v) => cmd_lower.is_some_and(|m| m.contains(v)),
        })
    }
}

/// Evaluates built-in rules, Java VNC command-line detection, and user rules using lazy title/cmdline lookups.
pub(super) fn matches_remote_window(
    class: &str,
    exe_file: &str,
    rules: &[RemoteRule],
    mut get_title: impl FnMut() -> Option<String>,
    mut get_cmdline: impl FnMut() -> Option<String>,
) -> bool {
    if is_standard_popup_class(class) {
        return false;
    }
    if is_remote_desktop_window(class, exe_file) {
        return true;
    }
    let mut cmd_cache: Option<Option<String>> = None;
    if is_java_exe(exe_file)
        && cmd_cache
            .get_or_insert_with(|| get_cmdline().map(|s| s.to_ascii_lowercase()))
            .as_deref()
            .is_some_and(is_java_vnc_cmdline)
    {
        return true;
    }
    if rules.is_empty() {
        return false;
    }
    let class_lower = class.to_ascii_lowercase();
    let exe_lower = exe_file.to_ascii_lowercase();
    let mut title_cache: Option<Option<String>> = None;
    for rule in rules {
        if !rule.cheap_matches(&class_lower, &exe_lower) {
            continue;
        }
        let title = if rule.needs_title() {
            title_cache
                .get_or_insert_with(|| get_title().map(|s| s.to_ascii_lowercase()))
                .as_deref()
        } else {
            None
        };
        let cmd = if rule.needs_cmd() {
            cmd_cache
                .get_or_insert_with(|| get_cmdline().map(|s| s.to_ascii_lowercase()))
                .as_deref()
        } else {
            None
        };
        if rule.matches(&class_lower, &exe_lower, title, cmd) {
            return true;
        }
    }
    false
}

#[derive(Default)]
struct UserRulesCache {
    stamp: Option<(Option<SystemTime>, u64)>,
    rules: Vec<RemoteRule>,
}

thread_local! {
    static USER_RULES: RefCell<UserRulesCache> = RefCell::new(UserRulesCache::default());
}

fn with_user_rules<R>(f: impl FnOnce(&[RemoteRule]) -> R) -> R {
    USER_RULES.with_borrow_mut(|cache| {
        let path = appdata_file(USER_RULES_FILE);
        let stamp = std::fs::metadata(&path).ok().map(|m| (m.modified().ok(), m.len()));
        if cache.stamp != stamp {
            cache.rules = stamp
                .and_then(|_| std::fs::read_to_string(&path).ok())
                .map(|s| parse_user_rules(&s))
                .unwrap_or_default();
            cache.stamp = stamp;
        }
        f(&cache.rules)
    })
}

unsafe fn window_title(hwnd: HWND) -> Option<String> {
    let mut buf = [0u16; 256];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// UI-thread check for `update_remote_fg`: combines built-in allowlist, Java VNC cmdline, and user rules.
pub(super) unsafe fn is_remote_fg_window(fg: HWND, pid: u32, class: &str, exe_file: &str) -> bool {
    with_user_rules(|rules| {
        matches_remote_window(
            class,
            exe_file,
            rules,
            || unsafe { window_title(fg) },
            || (pid != 0).then(|| winrust_common::proc::cmdline(pid)).flatten(),
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AltTabAction {
    PassDownstream(LRESULT),
    StepSwitcher,
    Swallow,
}

/// Decides how `kb_hook` handles `Alt+Tab` without Ctrl. While the switcher is closed, `downstream` carries
/// `CallNextHookEx`'s return value so keyboard-grab hooks win before topbar opens its switcher (#4480).
pub(super) fn alt_tab_action(switching: bool, down: bool, downstream: Option<LRESULT>) -> AltTabAction {
    if switching {
        return if down { AltTabAction::StepSwitcher } else { AltTabAction::Swallow };
    }
    let r = downstream.unwrap_or(0);
    if r != 0 || !down {
        AltTabAction::PassDownstream(r)
    } else {
        AltTabAction::StepSwitcher
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_vnc_cmdline_matches_zs_desktop_and_turbovnc_only() {
        assert!(matches_remote_window(
            "SunAwtFrame",
            "javaw.exe",
            &[],
            || panic!("title should not be queried"),
            || Some(r#""C:\Program Files\Java\bin\javaw.exe" -jar ZS-Desktop.jar"#.into()),
        ));
        assert!(matches_remote_window(
            "SunAwtFrame",
            "JAVA.EXE",
            &[],
            || None,
            || Some(r#"java.exe -jar "C:\Program Files\TurboVNC\java\VncViewer.jar" host:1"#.into()),
        ));
        assert!(matches_remote_window(
            "SunAwtFrame",
            "javaw.exe",
            &[],
            || None,
            || Some("javaw.exe -cp viewer.jar com.turbovnc.vncviewer.VncViewer".into()),
        ));
        // Ordinary Java apps stay local
        assert!(!matches_remote_window(
            "LWJGL",
            "javaw.exe",
            &[],
            || None,
            || Some("javaw.exe -Xmx4G -jar minecraft.jar".into()),
        ));
        assert!(!matches_remote_window("SunAwtFrame", "javaw.exe", &[], || None, || None));
        // Standard dialogs on javaw.exe stay local even if cmdline matches
        assert!(!matches_remote_window(
            "#32770",
            "javaw.exe",
            &[],
            || None,
            || Some("javaw.exe -jar ZS-Desktop.jar".into()),
        ));
    }

    #[test]
    fn user_rules_parse_and_match_without_false_positives() {
        let rules = parse_user_rules(
            "
            # comment line
            ; another comment
            MyCustomVdi.exe
            class:CustomRemoteClass
            title:Corp Remote Desktop
            javaw.exe && cmd:custom-vnc.jar
            javaw.exe && title:Zshield Linux
            # invalid / empty rules must be ignored, never match everything
            title:
            cmd:
            unknown:foo
            javaw.exe &&
            ",
        );
        assert_eq!(rules.len(), 5);

        assert!(matches_remote_window("AnyClass", "mycustomvdi.exe", &rules, || None, || None));
        assert!(matches_remote_window("customremoteclass", "other.exe", &rules, || None, || None));
        assert!(matches_remote_window("Chrome_WidgetWin_1", "chrome.exe", &rules, || Some("Work - Corp Remote Desktop".into()), || None));
        assert!(matches_remote_window("SunAwtFrame", "javaw.exe", &rules, || None, || Some("javaw.exe -jar custom-vnc.jar".into())));
        assert!(matches_remote_window("SunAwtFrame", "javaw.exe", &rules, || Some("Zshield Linux (10.0.0.2)".into()), || None));

        // Non-matching apps and standard dialogs stay local
        assert!(!matches_remote_window("Chrome_WidgetWin_1", "chrome.exe", &rules, || Some("GitHub".into()), || Some("chrome.exe".into())));
        assert!(!matches_remote_window("#32770", "MyCustomVdi.exe", &rules, || Some("Corp Remote Desktop".into()), || None));
        assert!(!matches_remote_window("SunAwtFrame", "javaw.exe", &rules, || Some("Other App".into()), || Some("javaw.exe -jar other.jar".into())));
    }

    #[test]
    fn cheap_rule_mismatch_skips_cmdline_and_title_queries() {
        let rules = parse_user_rules("javaw.exe && cmd:custom-vnc.jar\nother.exe && title:Remote");
        assert!(!matches_remote_window(
            "CabinetWClass",
            "explorer.exe",
            &rules,
            || panic!("title must not be queried when exe does not match"),
            || panic!("cmdline must not be queried when exe does not match"),
        ));
    }
}
