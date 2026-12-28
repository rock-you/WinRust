//! Which pin a window belongs to: the rule that puts a window on a pinned button, kept apart from the Win32 code so it
//! also compiles and tests on the host (`rustc --test plugins/topbar/src/pinmatch.rs`).

/// One pin of the window's executable: its index in the bar's pin list and the AppUserModelID its shortcut carries
/// (lower-case, "" when it has none).
pub(crate) type PinKey<'a> = (usize, &'a str);

/// The pins a window of `exe` with the app id `id` may join: those of its executable in bar order, then those of another
/// one that carry its app id. A web app is pinned by its browser's proxy (msedge_proxy.exe) and runs in the browser: its
/// window belongs there also while the browser itself is pinned (#2098). `pins` are (target, key).
pub(crate) fn candidates<'a>(pins: impl Iterator<Item = (&'a str, PinKey<'a>)> + Clone, exe: &str, id: &str) -> Vec<PinKey<'a>> {
    let own = |target: &str| !target.is_empty() && target == exe;
    let same = pins.clone().filter(|(t, _)| own(t));
    same.chain(pins.filter(|(t, (_, a))| !own(t) && !id.is_empty() && *a == id)).map(|(_, k)| k).collect()
}

/// The pin a window belongs to, if any. `pins` are the window's `candidates`; `claimed` remembers
/// which AUMID-less pins already stand for a window's AppUserModelID in this pass.
pub(crate) fn pick_pin(pins: &[PinKey], claimed: &mut Vec<(usize, String)>, id: &str) -> Option<usize> {
    if let Some((i, _)) = pins.iter().find(|(_, a)| !id.is_empty() && *a == id) {
        return Some(*i);
    }
    if id.is_empty() {
        // A window without an app id still joins a pin of its exe: the first without one, or the first pin of
        // its exe when every pin carries one (ZapFast: the shortcut has an app id, its window none; lost in #612)
        return pins.iter().find(|(_, a)| a.is_empty()).or_else(|| pins.first()).map(|(i, _)| *i);
    }
    // A pin without an AppUserModelID cannot tell web apps apart: it stands for one of them only, and the next
    // different one gets its own button instead of joining it (#508).
    if let Some((i, _)) = claimed.iter().find(|(_, a)| a == id) {
        return Some(*i);
    }
    let free = pins.iter().find(|(i, a)| a.is_empty() && !claimed.iter().any(|(c, _)| c == i)).map(|(i, _)| *i)?;
    claimed.push((free, id.to_string()));
    Some(free)
}

const NON_DOC_EXTS: &[&str] = &[
    "exe", "com", "bat", "cmd", "msc", "lnk", "dll", "sys", "ocx", "cpl", "scr",
    "msi", "msix", "appx", "ps1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "py",
    "pyw", "jar", "ahk", "hta", "lua", "rb", "pl", "sh", "url",
];

fn is_doc_path(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() || s.contains("://") || s.ends_with(['\\', '/']) {
        return false;
    }
    let name = s.rsplit(['\\', '/']).next().unwrap_or(s);
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    if stem.is_empty() || ext.is_empty() || ext.len() > 8 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) || ext.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    !NON_DOC_EXTS.contains(&ext.to_ascii_lowercase().as_str())
}

/// The document path a pin points to, if it is a document pin: either a direct document target (`C:\Path\FileA.xlsx`)
/// or an executable shortcut whose arguments name a document (`EXCEL.EXE "C:\Path\FileA.xlsx"`).
pub(crate) fn pin_document<'a>(target: &'a str, args: &'a str) -> Option<&'a str> {
    if is_doc_path(target) {
        return Some(target);
    }
    let trimmed = args.trim();
    if target.is_empty() || trimmed.is_empty() {
        return None;
    }
    if !trimmed.starts_with(['-', '/', '"']) && !trimmed.contains('"') && is_doc_path(trimmed) {
        return Some(trimmed);
    }
    let bytes = args.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let tok = if bytes[i] == b'"' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let slice = &args[start..i];
            if i < bytes.len() {
                i += 1;
            }
            slice
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            &args[start..i]
        };
        if !tok.starts_with(['-', '/']) && is_doc_path(tok) {
            return Some(tok);
        }
    }
    None
}

fn unversioned_parts(p: &str) -> impl Iterator<Item = &str> {
    p.split('\\').filter(|s| !s.strip_prefix("app-").or_else(|| s.strip_prefix("phoenix-")).is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit())))
}

fn same_exe(target: &str, exe: &str) -> bool {
    target == exe || (!target.is_empty() && !exe.is_empty() && unversioned_parts(target).eq(unversioned_parts(exe)))
}

fn is_boundary(rest: &str) -> bool {
    rest.starts_with([' ', '-', '[', '(', '|', ':', '*', ',', '\u{2013}', '\u{2014}'])
}

fn has_title_token(title: &str, needle: &str) -> bool {
    if title.strip_prefix(needle).is_some_and(|rest| rest.is_empty() || is_boundary(rest)) {
        return true;
    }
    for sep in [" - ", " | ", " \u{2013} ", " \u{2014} "] {
        let mut s = title;
        while let Some((_, after)) = s.split_once(sep) {
            if after.strip_prefix(needle).is_some_and(|rest| rest.is_empty() || is_boundary(rest)) {
                return true;
            }
            s = after;
        }
    }
    false
}

/// How well a window `title` matches `doc_path`. Full filename beats bare stem; bare stem is skipped when the title
/// already carries the file extension (so `FileA - Copy.xlsx` never matches `FileA.xlsx`).
pub(crate) fn doc_match_score(title: &str, doc_path: &str, direct: bool) -> Option<usize> {
    let name = doc_path.rsplit(['\\', '/']).next().unwrap_or(doc_path).to_lowercase();
    let dot = name.rfind('.')?;
    let (stem, ext) = (&name[..dot], &name[dot..]);
    if stem.is_empty() {
        return None;
    }
    let t = title.trim().trim_start_matches(['*', '\u{25cf}', '\u{2022}', ' ', '\t']).to_lowercase();
    if t.is_empty() {
        return None;
    }
    if has_title_token(&t, &name) {
        return Some(10_000 + name.len());
    }
    if !t.contains(ext) {
        if direct && ![" - ", " | ", " \u{2013} ", " \u{2014} "].iter().any(|sep| t.contains(sep)) {
            return None;
        }
        if has_title_token(&t, stem) {
            return Some(stem.len());
        }
    }
    None
}

/// The document pin a window of `exe` with app id `id` and `title` belongs to, if any.
/// `pins` yields `(index, target, args, aumid)` with `target` and `aumid` lower-case.
pub(crate) fn pick_doc_pin<'a>(
    pins: impl Iterator<Item = (usize, &'a str, &'a str, &'a str)>,
    exe: &str,
    id: &str,
    title: &str,
) -> Option<usize> {
    let mut best: Option<(usize, bool, usize)> = None;
    for (i, target, args, aumid) in pins {
        let Some(doc) = pin_document(target, args) else { continue };
        let direct = is_doc_path(target);
        if direct {
            if exe.ends_with(r"\explorer.exe") || exe.ends_with(r"\rust-explorer.exe") {
                continue;
            }
        } else if !same_exe(target, exe) {
            continue;
        }
        let Some(score) = doc_match_score(title, doc, direct) else { continue };
        let exact_id = !id.is_empty() && aumid == id;
        if best.is_none_or(|(bs, bid, _)| (score, exact_id) > (bs, bid)) {
            best = Some((score, exact_id, i));
        }
    }
    best.map(|(_, _, i)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two web apps of one browser, neither pin carrying an AppUserModelID: each window must get a button of its own
    /// instead of both collapsing into the first pin (#508).
    #[test]
    fn web_apps_of_one_browser_do_not_share_a_pin() {
        let pins = [(0, ""), (1, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "brave_webapp_a"), Some(0));
        assert_eq!(pick_pin(&pins, &mut claimed, "brave_webapp_b"), Some(1));
    }

    /// One pin cannot stand for two different web apps: the second one stays a button of its own.
    #[test]
    fn one_pin_takes_only_one_unknown_web_app() {
        let pins = [(0, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "webapp_a"), Some(0));
        assert_eq!(pick_pin(&pins, &mut claimed, "webapp_b"), None);
    }

    /// Several windows of the same web app stay together on the pin they already claimed.
    #[test]
    fn windows_of_the_same_web_app_share_their_pin() {
        let pins = [(0, ""), (1, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "webapp_a"), Some(0));
        assert_eq!(pick_pin(&pins, &mut claimed, "webapp_a"), Some(0));
    }

    /// A pin that carries the window's own AppUserModelID still wins, AUMID-less pins or not.
    #[test]
    fn an_exact_app_id_still_wins() {
        let pins = [(0, ""), (1, "exact")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "exact"), Some(1));
    }

    /// Windows without an AppUserModelID keep grouping on the first AUMID-less pin: two Notepad windows, one button.
    #[test]
    fn windows_without_an_app_id_keep_grouping() {
        let pins = [(0, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, ""), Some(0));
        assert_eq!(pick_pin(&pins, &mut claimed, ""), Some(0));
    }

    /// A window without an AppUserModelID joins a pin of its exe that carries one when that is the only pin
    /// (ZapFast: the shortcut has `me.paolino.zapfast`, its window none).
    #[test]
    fn a_window_without_an_app_id_joins_a_pin_with_one() {
        let pins = [(0, "me.paolino.zapfast")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, ""), Some(0));
    }

    /// A window without an AppUserModelID still prefers the pin of its exe that has none.
    #[test]
    fn a_window_without_an_app_id_prefers_a_pin_without_one() {
        let pins = [(0, "exact"), (1, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, ""), Some(1));
    }

    /// Edge and one of its web apps are both pinned: the app's window joins its own pin, not Edge's and no new button (#2098).
    #[test]
    fn a_web_app_joins_its_pin_next_to_its_browsers() {
        const EDGE: &str = r"c:\edge\msedge.exe";
        const PROXY: &str = r"c:\edge\msedge_proxy.exe";
        for edge_id in ["msedge", ""] {
            let pins = [(EDGE, (0, edge_id)), (PROXY, (1, "netflix")), (PROXY, (2, "music"))];
            let pick = |id| pick_pin(&candidates(pins.into_iter(), EDGE, id), &mut Vec::new(), id);
            assert_eq!(pick("netflix"), Some(1));
            assert_eq!(pick("music"), Some(2));
            assert_eq!(pick("msedge"), Some(0));
            assert_eq!(pick(""), Some(0), "a window without an app id takes no web app's pin");
        }
        assert!(candidates([(PROXY, (0, "netflix")), ("", (1, ""))].into_iter(), EDGE, "").is_empty());
    }

    /// The pin of the window's own executable comes before another one's with the same app id.
    #[test]
    fn a_pin_of_the_same_exe_comes_first() {
        let pins = [("old.exe", (0, "app")), ("app.exe", (1, "app"))];
        assert_eq!(candidates(pins.into_iter(), "app.exe", "app"), [(1, "app"), (0, "app")]);
    }

    /// A pin that belongs to another app is never taken by a window with an AppUserModelID.
    #[test]
    fn a_pin_with_another_app_id_never_takes_it() {
        let pins = [(0, "other")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "mine"), None);
    }

    #[test]
    fn pin_document_extracts_excel_shortcuts_and_ignores_non_documents() {
        const EXCEL: &str = r"c:\program files\microsoft office\root\office16\excel.exe";
        assert_eq!(pin_document(EXCEL, r#""C:\Path\FileA.xlsx""#), Some(r"C:\Path\FileA.xlsx"));
        assert_eq!(pin_document(EXCEL, r#"/x /r "C:\My Docs\Budget 2026.xlsx""#), Some(r"C:\My Docs\Budget 2026.xlsx"));
        assert_eq!(pin_document(EXCEL, r"C:\My Docs\File B.xlsx"), Some(r"C:\My Docs\File B.xlsx"));
        assert_eq!(pin_document(r"c:\path\filea.xlsx", ""), Some(r"c:\path\filea.xlsx"));

        assert_eq!(pin_document(EXCEL, ""), None);
        assert_eq!(pin_document(EXCEL, "/x"), None);
        assert_eq!(pin_document(r"c:\chrome\chrome.exe", r#"--profile-directory="Profile 1""#), None);
        assert_eq!(pin_document(r"c:\chrome\chrome.exe", "https://example.com/report.pdf"), None);
        assert_eq!(pin_document(r"c:\discord\update.exe", "--processStart Discord.exe"), None);
        assert_eq!(pin_document(r"c:\python\python.exe", r"C:\scripts\run.py"), None);
        assert_eq!(pin_document(r"c:\release\v1.0", ""), None);
    }

    #[test]
    fn separate_excel_document_pins_match_their_own_workbooks_only() {
        const EXCEL: &str = r"c:\office\excel.exe";
        let pins = [
            (0, EXCEL, r#""C:\Path\FileA.xlsx""#, "microsoft.office.excel.exe.15"),
            (1, EXCEL, r#""C:\Path\FileB.xlsx""#, "microsoft.office.excel.exe.15"),
            (2, EXCEL, "", "microsoft.office.excel.exe.15"),
        ];
        let pick = |title| pick_doc_pin(pins.into_iter(), EXCEL, "microsoft.office.excel.exe.15", title);
        assert_eq!(pick("FileA.xlsx - Excel"), Some(0));
        assert_eq!(pick("FileB.xlsx - Excel"), Some(1));
        assert_eq!(pick("FileA [Read-Only] - Excel"), Some(0));
        assert_eq!(pick("Microsoft Excel - FileB.xlsx"), Some(1));
        assert_eq!(pick("FileC.xlsx - Excel"), None);
        assert_eq!(pick("FileA - Copy.xlsx - Excel"), None);
        assert_eq!(pick("FileA2.xlsx - Excel"), None);
    }

    #[test]
    fn direct_document_pins_match_host_windows_but_not_file_explorer() {
        const EXCEL: &str = r"c:\office\excel.exe";
        const EXPLORER: &str = r"c:\windows\explorer.exe";
        let pins = [
            (0, r"c:\path\budget.xlsx", "", ""),
            (1, r"c:\path\budget - q2.xlsx", "", ""),
        ];
        assert_eq!(pick_doc_pin(pins.into_iter(), EXCEL, "", "Budget.xlsx - Excel"), Some(0));
        assert_eq!(pick_doc_pin(pins.into_iter(), EXCEL, "", "Budget - Q2 - Excel"), Some(1));
        assert_eq!(pick_doc_pin(pins.into_iter(), EXCEL, "", "*Budget.xlsx - Excel"), Some(0));
        assert_eq!(pick_doc_pin(pins.into_iter(), EXPLORER, "", "Budget - File Explorer"), None);
        assert_eq!(pick_doc_pin(pins.into_iter(), EXCEL, "", "Budget"), None);
    }

    #[test]
    fn duplicate_document_names_use_custom_aumid_as_tiebreaker() {
        const EXCEL: &str = r"c:\office\excel.exe";
        let pins = [
            (0, EXCEL, r#""C:\A\Report.xlsx""#, "custom.excel.a"),
            (1, EXCEL, r#""C:\B\Report.xlsx""#, "custom.excel.b"),
        ];
        assert_eq!(pick_doc_pin(pins.into_iter(), EXCEL, "custom.excel.b", "Report.xlsx - Excel"), Some(1));
        assert_eq!(pick_doc_pin(pins.into_iter(), EXCEL, "custom.excel.a", "Report.xlsx - Excel"), Some(0));
    }
}
