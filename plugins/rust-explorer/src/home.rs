//! rust-explorer: the virtual Home page (Quick access pins, Favorites, and Recent files), like stock Windows 11 Explorer (#3650).

use crate::*;

/// Windows 11 Explorer's Home (Quick access) shell CLSID.
pub(crate) const HOME: &str = "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}";

/// Maximum recent files shown on Home so the page stays fast and scannable.
const HOME_RECENT_MAX: usize = 20;

pub(crate) fn is_home(p: &Path) -> bool { p.as_os_str() == HOME }

/// The Home page's shell address: on a command line, in start-dir.txt, or typed in the address bar.
pub(crate) fn is_home_address(address: &str) -> bool {
    let a = address.trim();
    let a = a.get(..6).filter(|s| s.eq_ignore_ascii_case("shell:")).map_or(a, |_| &a[6..]);
    a.eq_ignore_ascii_case(HOME)
        || a.eq_ignore_ascii_case("HomeFolder")
        || a.eq_ignore_ascii_case("QuickAccess")
}

pub(crate) fn home_label() -> &'static str {
    t!("Главная", "Home", ar: "الرئيسية", ja: "ホーム", pt: "Início", zh: "主页", cs: "Domů", es: "Inicio", de: "Start", fr: "Accueil", tr: "Ana sayfa", tw: "首頁", ko: "홈", uk: "Головна", pl: "Strona główna")
}

/// Section headings for Home in group-id order: 0 = Quick access, 1 = Favorites, 2 = Recent files.
/// Empty sections are skipped automatically by `insert_headers` and `fill_icon_groups`.
pub(crate) fn group_titles() -> Vec<String> {
    vec![pins::heading().into(), labels::favorites_label().into(), finding::recent_label().into()]
}

fn folder_row(path: &Path, grp: i32) -> Row {
    // Never probe offline network shares synchronously while opening a new tab.
    let time = if !finding::remote(path) {
        fs::metadata(path).ok().map_or(0, |m| m.last_write_time())
    } else {
        0
    };
    Row { avail: 0, display_date: None, name: path.to_string_lossy().into_owned(), dir: true, size: SIZE_UNKNOWN, time, icon: -1, thumb: -2, hdr: false, grp }
}

/// Builds the Home page rows on a worker thread: Quick access pins, Favorites, and local Recent files.
pub(crate) fn rows() -> Vec<Row> {
    let mut out = Vec::new();
    let known = pins::known_folders();
    for p in pins::load(&known) {
        if !p.as_os_str().is_empty() { out.push(folder_row(&p, 0)); }
    }
    for p in labels::folders() {
        if !p.as_os_str().is_empty() { out.push(folder_row(&p, 1)); }
    }
    if finding::recent_allowed() {
        out.extend(finding::home_recent_rows(HOME_RECENT_MAX));
    }
    out
}

/// Sorts Home rows inside each section while keeping Quick access, Favorites, and Recent separate.
pub(crate) fn sort_rows_in_groups(rows: &mut [Row], col: usize, asc: bool) {
    let mut sections: [Vec<Row>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for r in rows.iter() {
        let g = (r.grp.max(0) as usize).min(2);
        sections[g].push(r.clone());
    }
    let mut i = 0;
    for (g, sec) in sections.iter_mut().enumerate() {
        sort_rows(sec, col, asc, None);
        for r in sec.drain(..) {
            let mut r = r;
            r.grp = g as i32;
            rows[i] = r;
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_is_known_by_its_shell_addresses() {
        for a in [
            HOME,
            "::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}",
            "shell:::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}",
            "shell:HomeFolder",
            "SHELL:quickaccess",
        ] {
            assert!(is_home_address(a), "{a}");
        }
        for a in ["", "Home", THIS_PC, NETWORK, r"C:\Users\me", "shell:MyComputerFolder"] {
            assert!(!is_home_address(a), "{a}");
        }
    }

    #[test]
    fn home_behaves_as_a_virtual_page() {
        let home = Path::new(HOME);
        assert!(is_home(home));
        assert!(no_folder(home));
        assert_eq!(up_target(home), None);
        assert_eq!(label(home), home_label());
        assert_eq!(address_text(home), home_label());
    }

    #[test]
    fn sort_rows_in_groups_preserves_section_order() {
        let mk = |name: &str, dir: bool, grp: i32| Row { avail: 0,
            display_date: None, name: name.into(), dir, size: 10, time: 0, icon: -1, thumb: -2, hdr: false, grp,
        };
        let mut rows = vec![
            mk(r"C:\Users\me\Videos", true, 0),
            mk(r"C:\Users\me\Desktop", true, 0),
            mk(r"C:\Work\z.txt", false, 2),
            mk(r"C:\Work\a.txt", false, 2),
        ];
        sort_rows_in_groups(&mut rows, 0, true);
        let names: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.grp)).collect();
        assert_eq!(names, [
            (r"C:\Users\me\Desktop", 0),
            (r"C:\Users\me\Videos", 0),
            (r"C:\Work\a.txt", 2),
            (r"C:\Work\z.txt", 2),
        ]);
    }
}
