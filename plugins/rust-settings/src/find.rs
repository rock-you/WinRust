//! rust-settings: what the sidebar's search finds. It looks through the rows every page already has in memory (built when the
//! window starts and read again when their page opens; those of the taskbar's cards when a search begins), so typing reads nothing
//! from the system. The programs on the Apps page have that page's own field; the rows of the Security sub-pages are read only there, so the search knows those by their titles.

use super::*;
use windows_sys::Win32::Globalization::{NormalizationD, NormalizeString};

/// What a row is called; None for the pictures (they are found by the header above them).
pub(super) fn label(row: &Row) -> Option<&str> {
    match row {
        Row::Toggle { label, .. } | Row::Info(label, _) | Row::Progress(label, _) | Row::Cycle(label, ..) | Row::Slider(label, ..) | Row::Item(label, ..) | Row::Switch(label, ..) | Row::State(label, ..) | Row::Header(label) => Some(label),
        Row::Adapter(ad, _) => Some(&ad.name),
        Row::Wifi(n, _) => Some(&n.ssid),
        Row::Menu(e) => Some(&e.name),
        Row::Optional(_, title, _) => Some(title),
        Row::Hint(inner, _) => label(inner),
        Row::PowerOrder => Some(topbar_opts::position_ui::power_order_title()),
        Row::Detail(_) | Row::Arrange(_) | Row::Styles(_) | Row::Walls(..) | Row::Swatches(_) | Row::Preview(_) | Row::BarPreview(..) | Row::BarPosition(_) | Row::BarMenuItem(..) => None,
    }
}

/// `text` as the search compares it: lower case, and Latin letters without their accents, so "energia" finds "Energía".
/// Other scripts stay as they are: "й" is a letter of its own, not an accented "и".
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.to_lowercase().chars() {
        if ('\u{300}'..='\u{36f}').contains(&c) && out.ends_with(|p: char| p.is_ascii_alphabetic()) {
            continue; // an accent written as a mark of its own
        }
        out.push(latin_base(c).unwrap_or(c));
    }
    out
}

/// The Latin letter `c` is an accented form of.
fn latin_base(c: char) -> Option<char> {
    if c.is_ascii() {
        return None;
    }
    let (mut from, mut parts) = ([0u16; 2], [0u16; 8]);
    let from = c.encode_utf16(&mut from);
    let n = unsafe { NormalizeString(NormalizationD, from.as_ptr(), from.len() as i32, parts.as_mut_ptr(), parts.len() as i32) };
    (n > 0).then(|| char::from_u32(parts[0] as u32)).flatten().filter(char::is_ascii_alphabetic)
}

/// How well a row answers the words: 1 all of them are in its label, 2 the section or the page has the others, None not at all.
fn rank(words: &[&str], label: &str, section: &str, page: &str) -> Option<u8> {
    let (label, around) = (fold(label), fold(&format!("{section} {page}")));
    let own = words.iter().filter(|w| label.contains(**w)).count();
    if own == words.len() {
        return Some(1);
    }
    (own > 0 && words.iter().all(|w| label.contains(w) || around.contains(w))).then_some(2)
}

/// Ranks a row by its label (1 or 2) or, failing that, by its hint text (3).
fn row_rank(words: &[&str], row: &Row, name: &str, section: &str, page: &str) -> Option<u8> {
    let hint = if let Row::Hint(_, text) = row { text.as_str() } else { "" };
    rank(words, name, section, page).or_else(|| {
        if hint.is_empty() {
            return None;
        }
        let ctx = if section.is_empty() { name.to_string() } else { format!("{name} {section}") };
        rank(words, hint, &ctx, page).map(|_| 3)
    })
}

/// A line the search found: the row `name` under the header `section` of a page (and Topbar `card` when on `TOPBAR_PAGE`).
/// Both `section` and `name` are empty for the page itself; on Security/Topbar, `card` is empty for a sub-page or card title.
#[derive(Debug, PartialEq)]
pub(super) struct Hit {
    pub page: usize,
    pub card: String,
    pub section: String,
    pub name: String,
}

/// What answers `query`: matching visible pages first, then settings, the closest ones on top.
pub(super) fn hits_with(pages: &[Page], query: &str, visible: impl Fn(usize) -> bool) -> Vec<Hit> {
    let query = fold(query.trim());
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut hits: Vec<(u8, Hit)> = vec![];
    for (page, pg) in pages.iter().enumerate().filter(|(i, _)| !words.is_empty() && visible(*i)) {
        if rank(&words, &pg.title, "", "").is_some() || PAGE_KEYS[page].iter().any(|k| k.starts_with(&query)) {
            hits.push((0, Hit { page, card: String::new(), section: String::new(), name: String::new() }));
        }
        if page == SECURITY_PAGE {
            let views = security::view_titles().into_iter().filter_map(|name| Some((rank(&words, &name, "", &pg.title)?, name)));
            hits.extend(views.map(|(n, name)| (n, Hit { page, card: String::new(), section: String::new(), name })));
        }
        if page == TOPBAR_PAGE {
            // The options of a card come from memory: they were read when the search began.
            topbar_opts::with_index(|cards| for (card, rows) in cards {
                if let Some(n) = rank(&words, card, "", &pg.title) {
                    hits.push((n, Hit { page, card: String::new(), section: String::new(), name: card.clone() }));
                }
                let mut sub = "";
                for row in rows {
                    let Some(name) = label(row) else { continue };
                    if matches!(row, Row::Header(_)) {
                        sub = "";
                    }
                    let ctx = if sub.is_empty() { card.clone() } else { format!("{card} {sub}") };
                    if let Some(n) = row_rank(&words, row, name, &ctx, &pg.title) {
                        hits.push((n, Hit { page, card: card.clone(), section: sub.into(), name: name.into() }));
                    }
                    if let Row::Header(h) = row {
                        sub = h;
                    }
                }
            });
        }
        if matches!(page, SECURITY_PAGE | TOPBAR_PAGE | APPS_PAGE) {
            continue;
        }
        let mut section = "";
        for row in &pg.rows {
            let Some(l) = label(row) else { continue };
            if matches!(row, Row::Header(_)) {
                section = "";
            }
            if let Some(n) = row_rank(&words, row, l, section, &pg.title) {
                hits.push((n, Hit { page, card: String::new(), section: section.into(), name: l.into() }));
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
pub(super) unsafe fn open(hwnd: HWND, hit: Hit) {
    let Hit { page, card, section, name } = hit;
    unsafe {
        goto(hwnd, page); // reads the page's rows: the found one may be at another place now
        if page == SECURITY_PAGE {
            security::open_view(&name);
            refresh_page(hwnd);
            return;
        }
        if page == TOPBAR_PAGE {
            topbar_opts::open_view(if card.is_empty() { &name } else { &card });
            refresh_page(hwnd);
            if card.is_empty() { return; }
        }
        APP.with_borrow_mut(|a| {
            if !name.is_empty() {
                let top = a.pages.get(page).and_then(|p| place(&p.rows, &section, &name).map(|i| row_top(&p.rows, i.saturating_sub(1))));
                if let Some(top) = top {
                    a.scroll = top; // the row above it, often its header, shows too
                    a.found = Some((section, name));
                }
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
        hits_with(&pages(), q, |_| true).into_iter().map(|h| (h.name, h.section, h.page)).collect()
    }

    #[test]
    fn enhancements_are_searchable_without_opening_the_card() {
        let v = pages();
        let hits = hits_with(&v, "f1", |_| true);
        assert!(hits.iter().any(|h| h.page == TOPBAR_PAGE && h.card == topbar_opts::enhancements::title()));
        assert!(hits_with(&v, "f1", |i| i != TOPBAR_PAGE).is_empty());
        let sources = hits_with(&v, "Everything", |i| i == TOPBAR_PAGE);
        assert_eq!(sources.len(), 2);
        for hit in sources {
            topbar_opts::open_view(&hit.card);
            assert!(place(&topbar_opts::rows(), &hit.section, &hit.name).is_some());
            topbar_opts::close_view();
        }
    }

    #[test]
    fn the_options_of_every_taskbar_card_are_found_and_open_their_card() {
        let v = pages();
        let cards = topbar_opts::with_index(|cards| cards.iter().map(|(card, rows)| (card.clone(), rows.iter().filter_map(label).map(String::from).collect::<Vec<_>>())).collect::<Vec<_>>());
        assert_eq!(cards.len(), topbar_opts::card_count());
        for (card, names) in cards {
            assert!(!names.is_empty(), "{card}");
            for name in names {
                let hits = hits_with(&v, &name, |i| i == TOPBAR_PAGE);
                let hit = hits.iter().find(|h| h.card == card && h.name == name).unwrap_or_else(|| panic!("{card}: {name}"));
                topbar_opts::open_view(&card);
                assert!(place(&topbar_opts::rows(), &hit.section, &name).is_some(), "{card}: {name}");
            }
        }
        topbar_opts::go_cards();
    }

    #[test]
    fn taskbar_power_controls_are_searchable_with_subsection_context() {
        let v = pages();
        let (power_card, power_section, power_label) = topbar_opts::with_index(|cards| {
            for (card, rows) in cards {
                let mut sub = "";
                for row in rows {
                    match row {
                        Row::Header(h) => sub = h,
                        Row::Hint(inner, _) => {
                            if let Row::Switch(name, _, Op::BarFlag(67)) = inner.as_ref() {
                                return Some((card.clone(), sub.to_string(), name.clone()));
                            }
                        }
                        _ => {}
                    }
                }
            }
            None
        }).expect("Op::BarFlag(67) should live in a Topbar card with a hint");
        assert!(!power_section.is_empty());

        let order_title = topbar_opts::position_ui::power_order_title();
        assert_eq!(label(&Row::PowerOrder), Some(order_title));
        let order_hits = hits_with(&v, order_title, |i| i == TOPBAR_PAGE);
        assert!(order_hits.iter().any(|h| h.card == power_card && h.section == power_section && h.name == order_title));

        if matches!(lang!(), winrust_common::Lang::En | winrust_common::Lang::Ru) {
            let restart_q = if lang!() == winrust_common::Lang::Ru { "перезагрузк" } else { "restart" };
            let hits = hits_with(&v, restart_q, |i| i == TOPBAR_PAGE);
            let bar_hit = hits.iter().find(|h| h.name == power_label).expect("restart query should find taskbar power toggle");
            assert_eq!(bar_hit.card, power_card);
            assert_eq!(bar_hit.section, power_section);
            topbar_opts::open_view(&bar_hit.card);
            assert!(place(&topbar_opts::rows(), &bar_hit.section, &bar_hit.name).is_some());
            topbar_opts::go_cards();

            let power_q = if lang!() == winrust_common::Lang::Ru { "питани" } else { "power" };
            assert!(hits_with(&v, power_q, |i| i == TOPBAR_PAGE).iter().any(|h| h.name == power_label));
        }
    }

    #[test]
    fn hidden_topbar_page_is_omitted_from_search() {
        let v = pages();
        assert!(hits_with(&v, "остров", |i| page_visible_with(i, false)).is_empty());
        assert!(!hits_with(&v, "остров", |i| page_visible_with(i, true)).is_empty());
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
    fn accents_do_not_hide_a_setting() {
        assert_eq!(fold("Energía Y ALMACENAMIENTO, tamaño"), "energia y almacenamiento, tamano");
        assert_eq!(fold("Çözünürlük İ"), "cozunurluk i");
        assert_eq!((fold("Йод"), fold("ガ"), fold("e\u{301}")), ("йод".to_string(), "ガ".to_string(), "e".to_string()));
        assert_eq!(rank(&[&fold("energia")], "Plan de energía", "", ""), Some(1));
        assert_eq!(rank(&[&fold("energía")], "Plan de energia", "", ""), Some(1));
    }

    #[test]
    fn equal_labels_are_told_apart_by_their_section() {
        let rows = &pages()[1].rows;
        assert_eq!((place(rows, "Output", "Volume"), place(rows, "Input", "Volume")), (Some(1), Some(3)));
        assert_eq!(place(rows, "Renamed", "Volume"), Some(1));
        assert_eq!((place(rows, "", "Input"), place(rows, "Input", "Gone"), place(rows, "", "")), (Some(2), None, None));
    }

    #[test]
    fn wallpaper_fit_row_is_searchable_on_wallpapers_page() {
        let wall = crate::rows::pages_for(|i| i == WALL_PAGE);
        let fit_name = label(&backdrop::fit_row()).unwrap().to_string();
        let hits = hits_with(&wall, &fit_name, |_| true);
        assert!(hits.iter().any(|h| h.page == WALL_PAGE && h.name == fit_name));
        assert!(place(&wall[WALL_PAGE].rows, &hits[0].section, &fit_name).is_some());
    }

    #[test]
    fn hints_are_searchable_on_every_page_and_rank_after_label_matches() {
        let mut v = pages();
        v[0].rows[1] = Row::Hint(Box::new(Row::Info("Refresh rate".into(), "60 Hz".into())), "Higher Hz makes motion smoother".into());
        v[1].rows.push(Row::Info("Smoother audio".into(), "on".into()));
        let hits = hits_with(&v, "smoother", |_| true);
        assert_eq!(hits, [
            Hit { page: 1, card: String::new(), section: "Input".into(), name: "Smoother audio".into() },
            Hit { page: 0, card: String::new(), section: "Selected display".into(), name: "Refresh rate".into() },
        ]);
        let combined = hits_with(&v, "display motion", |_| true);
        assert_eq!(combined, [Hit { page: 0, card: String::new(), section: "Selected display".into(), name: "Refresh rate".into() }]);
        assert_eq!(place(&v[0].rows, "Selected display", "Refresh rate"), Some(1));
    }
}
