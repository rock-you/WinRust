//! rust-settings: what the sidebar's search finds. It looks through the rows every page already has in memory (built when the
//! window starts and read again when their page opens), so typing reads nothing from the system. The programs on the Apps page have
//! that page's own field; the rows of the Security sub-pages are read only there, so the search knows those by their titles.

use super::*;

/// What a row is called; None for the pictures (they are found by the header above them).
pub(super) fn label(row: &Row) -> Option<&str> {
    match row {
        Row::Toggle { label, .. } | Row::Info(label, _) | Row::Progress(label, _) | Row::Cycle(label, ..) | Row::Slider(label, _) | Row::Item(label, ..) | Row::Switch(label, ..) | Row::State(label, ..) | Row::Header(label) => Some(label),
        Row::Adapter(ad, _) => Some(&ad.name),
        Row::Wifi(n, _) => Some(&n.ssid),
        Row::Menu(e) => Some(&e.name),
        Row::Optional(_, title, _) => Some(title),
        Row::Arrange(_) | Row::Styles(_) | Row::Swatches(_) | Row::Preview(_) => None,
    }
}

/// How well a row answers the words: 1 all of them are in its label, 2 the section or the page has the others, None not at all.
fn rank(words: &[&str], label: &str, section: &str, page: &str) -> Option<u8> {
    let (label, around) = (label.to_lowercase(), format!("{section} {page}").to_lowercase());
    let own = words.iter().filter(|w| label.contains(**w)).count();
    if own == words.len() {
        return Some(1);
    }
    (own > 0 && words.iter().all(|w| label.contains(w) || around.contains(w))).then_some(2)
}

/// A line the search found: the row `name` under the header `section` of a page. Both are empty for the page itself; on the
/// Security page `name` is the title of a sub-page.
#[derive(Debug, PartialEq)]
pub(super) struct Hit {
    pub page: usize,
    pub section: String,
    pub name: String,
}

/// What answers `query`: matching pages first, then settings, the closest ones on top.
pub(super) fn hits(pages: &[Page], query: &str) -> Vec<Hit> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut hits: Vec<(u8, Hit)> = vec![];
    for (page, pg) in pages.iter().enumerate().filter(|_| !words.is_empty()) {
        if rank(&words, &pg.title, "", "").is_some() || PAGE_KEYS[page].iter().any(|k| k.starts_with(&query)) {
            hits.push((0, Hit { page, section: String::new(), name: String::new() }));
        }
        if page == SECURITY_PAGE {
            let views = security::view_titles().into_iter().filter_map(|name| Some((rank(&words, &name, "", &pg.title)?, name)));
            hits.extend(views.map(|(n, name)| (n, Hit { page, section: String::new(), name })));
        }
        if matches!(page, SECURITY_PAGE | APPS_PAGE) {
            continue;
        }
        let mut section = "";
        for row in &pg.rows {
            let Some(l) = label(row) else { continue };
            if matches!(row, Row::Header(_)) {
                section = "";
            }
            if let Some(n) = rank(&words, l, section, &pg.title) {
                hits.push((n, Hit { page, section: section.into(), name: l.into() }));
            }
            if let Row::Header(h) = row {
                section = h;
            }
        }
    }
    hits.sort_by_key(|h| h.0); // stable: the order of the pages stays
    hits.into_iter().map(|h| h.1).collect()
}

/// Where the row `name` under the header `section` is; a header whose text changed meanwhile (a count in it) does not hide the row.
pub(super) fn place(rows: &[Row], section: &str, name: &str) -> Option<usize> {
    let (mut at, mut other) = ("", None);
    for (i, row) in rows.iter().enumerate() {
        if label(row) == Some(name) {
            if at == section {
                return Some(i);
            }
            other = other.or(Some(i));
        }
        if let Row::Header(h) = row {
            at = h;
        }
    }
    other
}

/// Opens the page of a result with its row in view and marked.
pub(super) unsafe fn open(hwnd: HWND, page: usize, section: String, name: String) {
    unsafe {
        goto(hwnd, page); // reads the page's rows: the found one may be at another place now
        if page == SECURITY_PAGE {
            security::open_view(&name);
            refresh_page(hwnd);
            return;
        }
        APP.with_borrow_mut(|a| {
            if let Some(i) = a.pages.get(page).and_then(|p| place(&p.rows, &section, &name)).filter(|_| !name.is_empty()) {
                a.scroll = ROW_H * (i as i32 - 1).max(0); // the row above it, often its header, shows too
                a.found = Some((section, name));
            }
        });
        fx::FX.with_borrow_mut(|f| f.jump());
        clamp_scroll(hwnd, 0);
        InvalidateRect(hwnd, null(), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages() -> Vec<Page> {
        let mut v: Vec<Page> = (0..PAGE_KEYS.len()).map(|i| Page { title: format!("Page{i}"), rows: vec![] }).collect();
        let info = |s: &str| Row::Info(s.into(), "value".into());
        v[0].title = "Display".into();
        v[0].rows = vec![Row::Header("Selected display".into()), info("Refresh rate"), Row::Header("Colour".into()), info("Night light")];
        v[1].rows = vec![Row::Header("Output".into()), info("Volume"), Row::Header("Input".into()), info("Volume"), info("Rate")];
        v[APPS_PAGE].rows = vec![info("Night Player")];
        v
    }

    /// The results as (label, section, page).
    fn found(q: &str) -> Vec<(String, String, usize)> {
        hits(&pages(), q).into_iter().map(|h| (h.name, h.section, h.page)).collect()
    }

    fn names(q: &str) -> Vec<String> {
        found(q).into_iter().map(|h| h.0).collect()
    }

    #[test]
    fn a_setting_is_found_with_its_page_and_section_by_any_case() {
        assert_eq!(found(" NIGHT "), [("Night light".to_string(), "Colour".to_string(), 0)]); // no programs
        assert!(found("value").is_empty(), "values are not searched");
        assert!(found("nothing like it").is_empty() && found("  ").is_empty());
    }

    #[test]
    fn pages_come_first_and_the_closest_label_before_a_match_in_the_section() {
        assert_eq!(names("display"), ["", "Selected display"]);
        assert_eq!(found("wifi")[0].2, NET_PAGE); // a page's own words, whatever the language of its title
        assert_eq!(names("rate"), ["Refresh rate", "Rate"]);
        assert_eq!(rank(&["rate", "display"], "Refresh rate", "", "Display"), Some(2));
        assert_eq!(rank(&["colour", "display"], "Refresh rate", "Colour", "Display"), None); // the label has none of the words
    }

    #[test]
    fn equal_labels_are_told_apart_by_their_section() {
        let rows = &pages()[1].rows;
        assert_eq!((place(rows, "Output", "Volume"), place(rows, "Input", "Volume")), (Some(1), Some(3)));
        assert_eq!(place(rows, "Renamed", "Volume"), Some(1));
        assert_eq!((place(rows, "", "Input"), place(rows, "Input", "Gone"), place(rows, "", "")), (Some(2), None, None));
    }
}
