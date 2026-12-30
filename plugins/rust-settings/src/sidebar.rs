//! rust-settings: the sidebar. The logo (it opens the overview), the search over every page's rows, the pages with their live
//! badges, and the signed-in user (opens About).

use super::*;

mod groups;
mod header;
use groups::{Entry, GROUP_GAP, entry_tops, resolve_item, scroll_to, step_item};
pub(super) use groups::{entries, max_scroll};
#[cfg(test)]
use groups::{entries_with, first_item, page_group, total_height};
use header::header;
pub(super) use header::header_at;

pub(super) const NAV_TOP: i32 = 138;
pub(super) const NAV_H: i32 = 32;
const FOOT: i32 = 62; // the user's strip at the bottom
/// Top and bottom of the search pill.
pub(super) const SEARCH: (i32, i32) = (92, 122);
pub(super) const NAV_SEARCH: i32 = 102;

/// What the pointer is over in the sidebar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Nav {
    Logo,
    Mini,
    Search,
    Item(usize),
    User,
}

/// The text of a line; rows with the same name are told apart by their section.
fn line_text(e: &find::Hit, list: &[Entry], pages: &[Page]) -> String {
    let title = &pages[e.page].title;
    if e.name.is_empty() {
        title.clone()
    } else if list.iter().filter(|o| matches!(o, Entry::Item(h) if h.name == e.name)).count() > 1 {
        let same = !e.card.is_empty() && !e.section.is_empty() && list.iter().filter(|o| matches!(o, Entry::Item(h) if h.name == e.name && h.section == e.section)).count() > 1;
        if same { format!("{} · {} · {}", e.name, e.card, e.section) } else { format!("{} · {}", e.name, if !e.section.is_empty() { &e.section } else if !e.card.is_empty() { &e.card } else { title }) }
    } else {
        e.name.clone()
    }
}

fn search_pill(dpi: i32) -> RECT {
    let p = |v: i32| v * dpi / 96;
    RECT { left: p(16), top: p(SEARCH.0), right: p(SIDE - 16), bottom: p(SEARCH.1) }
}

fn search_placeholder_for(l: winrust_common::Lang) -> &'static str {
    use winrust_common::Lang::*;
    match l {
        Ru => "Поиск настроек", En => "Search settings", Ja => "設定を検索", Pt => "Buscar configurações",
        Zh => "搜索设置", Cs => "Hledat v nastavení", Es => "Buscar ajustes", De => "Einstellungen suchen",
        Fr => "Rechercher", Tr => "Ayarlarda ara", ZhTw => "搜尋設定", Ko => "설정 검색", Uk => "Пошук налаштувань", Ar => "البحث في الإعدادات", Pl => "Szukaj ustawień",
    }
}

fn search_placeholder_rect(dpi: i32) -> RECT {
    let (sp, p) = (search_pill(dpi), |v: i32| v * dpi / 96);
    RECT { left: sp.left + p(30), right: sp.right - p(52), ..sp }
}

fn search_hint_rect(dpi: i32) -> RECT {
    let (sp, p) = (search_pill(dpi), |v: i32| v * dpi / 96);
    RECT { left: sp.right - p(50), right: sp.right - p(10), ..sp }
}

/// The text field inside the pill.
pub(super) fn field(dpi: i32) -> RECT {
    let (r, p) = (search_pill(dpi), |v: i32| v * dpi / 96);
    RECT { left: r.left + p(30), top: r.top + p(6), right: r.right - p(12), bottom: r.bottom - p(5) }
}

fn user_pill(ch: i32, dpi: i32) -> RECT {
    let p = |v: i32| v * dpi / 96;
    RECT { left: p(16), top: ch - p(46), right: p(SIDE - 16), bottom: ch - p(14) }
}

/// What is under (x, y) (device px).
pub(super) fn at(a: &App, x: i32, y: i32, ch: i32) -> Option<Nav> {
    let p = |v: i32| v * a.dpi / 96;
    let within = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    if let Some(nav) = header_at(a.dpi, mini::button_visible(), x, y) { return Some(nav); }
    if within(search_pill(a.dpi)) {
        return Some(Nav::Search);
    }
    if within(user_pill(ch, a.dpi)) {
        return Some(Nav::User);
    }
    if x < p(12) || x >= p(SIDE - 12) || y < p(NAV_TOP) || y >= ch - p(FOOT) {
        return None;
    }
    let list = entries(&a.pages, &a.nav_query);
    let tops = entry_tops(&list);
    let scroll = p(a.nav_scroll.clamp(0, max_scroll(&list, ch * 96 / a.dpi.max(1))));
    (0..list.len())
        .find(|&i| y >= p(NAV_TOP + tops[i]) - scroll && y < p(NAV_TOP + tops[i + 1]) - scroll)
        .filter(|&i| list[i].is_item())
        .map(Nav::Item)
}

/// Opens line `i` of the list; a row the search found is scrolled to and marked.
pub(super) unsafe fn open(hwnd: HWND, i: usize) {
    let Some(Entry::Item(e)) = APP.with_borrow(|a| entries(&a.pages, &a.nav_query).into_iter().nth(i)) else { return };
    unsafe { find::open(hwnd, e) };
}

/// Keys of the search field: Up and Down pick a line, Enter opens the picked one, or the first; Enter and Esc end the search.
pub(super) unsafe fn key(hwnd: HWND, k: VIRTUAL_KEY) {
    let picked = APP.with_borrow(|a| if let Some(Nav::Item(i)) = a.nav_hover { Some(i) } else { None });
    unsafe {
        if matches!(k, VK_UP | VK_DOWN) {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            APP.with_borrow_mut(|a| {
                let list = entries(&a.pages, &a.nav_query);
                let Some(to) = step_item(&list, picked, k == VK_UP) else { return };
                (a.nav_hover, a.nav_scroll) = (Some(Nav::Item(to)), scroll_to(&list, to, a.nav_scroll, rc.bottom * 96 / a.dpi.max(1)));
            });
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        if k == VK_RETURN {
            if let Some(i) = APP.with_borrow(|a| resolve_item(&entries(&a.pages, &a.nav_query), picked)) {
                open(hwnd, i);
            }
        }
        close_search(hwnd);
    }
}

/// Puts the cursor in the search pill.
pub(super) unsafe fn focus_search(hwnd: HWND) {
    unsafe {
        let mut ed = GetDlgItem(hwnd, NAV_SEARCH);
        if ed.is_null() {
            let (dpi, font) = APP.with_borrow(|a| (a.dpi, a.fonts[0]));
            let e = field(dpi);
            ed = CreateWindowExW(0, wide("EDIT").as_ptr(), null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32, e.left, e.top, e.right - e.left, e.bottom - e.top, hwnd, NAV_SEARCH as HMENU, GetModuleHandleW(null()), null());
            if ed.is_null() {
                return;
            }
            SendMessageW(ed, WM_SETFONT, font as usize, 0);
            SendMessageW(ed, EM_LIMITTEXT, 100, 0);
            EDIT_PROC.store(SetWindowLongPtrW(ed, GWLP_WNDPROC, edit_proc as *const () as isize), std::sync::atomic::Ordering::Relaxed);
        }
        SetFocus(ed);
        SendMessageW(ed, EM_SETSEL, 0, -1);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Empties the search and takes its field away: the list shows every page again.
pub(super) unsafe fn close_search(hwnd: HWND) {
    unsafe {
        let ed = GetDlgItem(hwnd, NAV_SEARCH);
        if !ed.is_null() {
            if GetFocus() == ed {
                SetFocus(hwnd);
            }
            DestroyWindow(ed);
        }
        APP.with_borrow_mut(|a| {
            a.nav_query.clear();
            (a.nav_scroll, a.nav_hover) = (0, None);
        });
        InvalidateRect(hwnd, null(), 0);
    }
}

fn user_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

pub(super) unsafe fn paint(mem: HDC, a: &App, t: &Theme, ch: i32, searching: bool, ink: &mut Ink) {
    let p = |v: i32| v * a.dpi / 96;
    let rd = |v: i32| if t.square { 0 } else { p(v) };
    let list = entries(&a.pages, &a.nav_query);
    let tops = entry_tops(&list);
    let scroll = p(a.nav_scroll.clamp(0, max_scroll(&list, ch * 96 / a.dpi.max(1))));
    let hot = |n: Nav| if a.nav_hover == Some(n) { 1.0 } else { 0.0 };
    let (lg, mini) = header(a.dpi, mini::button_visible());
    let (sp, us, foot) = (search_pill(a.dpi), user_pill(ch, a.dpi), ch - p(FOOT));
    let tint = |c: u32| if t.themed { mix(t.fg, t.accent, 0.22) } else if t.square { t.accent } else if t.light { c } else { mix(c, rgb(255, 255, 255), 0.3) };
    let row = |i: usize| RECT { left: p(16), top: p(NAV_TOP + tops[i]) - scroll, right: p(SIDE - 16), bottom: p(NAV_TOP + tops[i + 1] - 3) - scroll };
    let shown = |r: &RECT| r.bottom > p(NAV_TOP) && r.top < foot;
    let current = |e: &find::Hit| !a.home && e.page == a.page && e.name.is_empty();
    unsafe {
        let badges: Vec<(usize, overview::Badge, i32)> = list.iter().enumerate().filter_map(|(i, entry)| {
            let Entry::Item(e) = entry else { return None };
            if !e.name.is_empty() || !shown(&row(i)) { return None; }
            let b = overview::badge(e.page)?;
            let w = match &b {
                overview::Badge::Good(s) | overview::Badge::Plain(s) => text_width(mem, a.fonts[3], s) + p(16),
                _ => p(18),
            };
            Some((i, b, w))
        }).collect();
        let pill = |i: usize, w: i32| {
            let r = row(i);
            RECT { left: r.right - p(8) - w, top: r.top + p(6), right: r.right - p(8), bottom: r.bottom - p(6) }
        };
        glass::with_canvas(mem, |g| {
            if let Some(mini) = mini {
                glass::card(g, mini, t, rd(22));
                glass::fill_rounded_on(g, mini, t.accent, 0.1 + 0.14 * hot(Nav::Mini), rd(22));
            }
            glass::card(g, lg, t, rd(24));
            if a.home {
                glass::chosen(g, lg, t, rd(24));
            } else {
                glass::fill_rounded_on(g, lg, t.fg, 0.05 * hot(Nav::Logo), rd(24));
            }
            let mark = RECT { left: lg.left + p(10), top: lg.top + p(12), right: lg.left + p(42), bottom: lg.top + p(44) };
            glass::fill_rounded_on(g, mark, if t.light || t.themed { t.accent } else { mix(t.accent, rgb(255, 255, 255), 0.25) }, if t.square || t.themed { 1.0 } else { 0.75 }, rd(16));
            glass::field(g, sp, t, rd(30), hot(Nav::Search));
            if searching {
                let r = RECT { left: sp.left + 1, top: sp.top + 1, right: sp.right - 1, bottom: sp.bottom - 1 };
                glass::fill_rounded_on(g, r, t.card, 1.0, rd(30) - 2); // the solid colour of the edit control in it
            }
            glass::fill_rounded_on(g, RECT { left: p(16), top: foot, right: p(SIDE - 16), bottom: foot + 1 }, t.fg, 0.13, 0);
            glass::field(g, us, t, rd(16), hot(Nav::User));
        });
        header::labels(ink, lg, mini, a.dpi, t);
        ink.icon(14.0, "\u{E721}", RECT { right: sp.left + p(30), ..sp }, t.dim, DT_CENTER);
        if !searching {
            ink.body(13.5, search_placeholder_for(lang!()), search_placeholder_rect(a.dpi), t.dim, DT_LEFT);
            ink.body(12.0, "Ctrl+K", search_hint_rect(a.dpi), t.dim, DT_RIGHT);
        }
        let user = user_name();
        let face = RECT { left: us.left + p(6), top: us.top + p(5), right: us.left + p(28), bottom: us.top + p(27) };
        glass::with_canvas(mem, |g| glass::fill_rounded_on(g, face, if t.square || t.themed { t.accent } else { rgb(132, 120, 226) }, 1.0, rd(22)));
        ink.bold(12.0, &user.chars().next().map_or(String::new(), |c| c.to_uppercase().to_string()), face, t.on_accent, DT_CENTER);
        ink.body(13.5, &user, RECT { left: face.right + p(9), right: us.right - p(10), ..us }, t.fg, DT_LEFT);

        // the list, cut at its top and at the user's strip
        let whole = std::mem::replace(&mut ink.clip, RECT { left: 0, top: p(NAV_TOP - 4), right: p(SIDE), bottom: foot });
        let saved = SaveDC(mem);
        IntersectClipRect(mem, 0, p(NAV_TOP - 4), p(SIDE), foot);
        glass::with_canvas(mem, |g| {
            for (i, entry) in list.iter().enumerate().filter(|(i, _)| shown(&row(*i))) {
                let Entry::Item(e) = entry else { continue };
                if current(e) {
                    glass::chosen(g, row(i), t, rd(16));
                } else {
                    glass::fill_rounded_on(g, row(i), t.fg, 0.07 * hot(Nav::Item(i)), rd(16));
                }
            }
            for (i, b, w) in &badges {
                match b {
                    overview::Badge::Good(_) => glass::fill_rounded_on(g, pill(*i, *w), t.online.unwrap_or(t.good), if t.themed { winrust_common::style::atmos::ONLINE_TINT } else { 0.18 }, rd(20)),
                    overview::Badge::Plain(_) => glass::fill_rounded_on(g, pill(*i, *w), t.fg, 0.12, rd(20)),
                    _ => {}
                }
            }
        });
        for (i, entry) in list.iter().enumerate().filter(|(i, _)| shown(&row(*i))) {
            let r = row(i);
            match entry {
                Entry::Group(g) => {
                    let top = r.top + if i == 0 { p(2) } else { p(GROUP_GAP + 2) };
                    ink.bold(11.0, g.title(), RECT { left: r.left + p(8), top, right: r.right - p(8), bottom: p(NAV_TOP + tops[i + 1]) - scroll }, t.dim, DT_LEFT);
                }
                Entry::Item(e) => {
                    let (glyph, color) = ICONS[e.page];
                    let on = current(e);
                    ink.icon(16.0, glyph, RECT { left: r.left + p(8), right: r.left + p(28), ..r }, tint(color), DT_CENTER);
                    let room = badges.iter().find(|b| b.0 == i).map_or(0, |b| b.2 + p(6));
                    ink.body(13.5, &line_text(e, &list, &a.pages), RECT { left: r.left + p(36), right: r.right - p(8) - room, ..r }, if on || t.square { t.fg } else { mix(t.dim, t.fg, 0.8) }, DT_LEFT);
                }
            }
        }
        for (i, b, w) in &badges {
            let r = pill(*i, *w);
            match b {
                overview::Badge::Good(s) => ink.body(12.0, s, r, t.online.unwrap_or_else(|| good(t)), DT_CENTER),
                overview::Badge::Plain(s) => ink.body(12.0, s, r, mix(t.dim, t.fg, 0.5), DT_CENTER),
                overview::Badge::Ok => ink.icon(14.0, "\u{E73E}", r, good(t), DT_CENTER),
                overview::Badge::Warn => ink.icon(14.0, "\u{E7BA}", r, warn(t), DT_CENTER),
            }
        }
        if list.is_empty() {
            ink.body(13.5, t!("Ничего не найдено", "Nothing found", ar: "لم يتم العثور على شيء", ja: "見つかりませんでした", pt: "Nada encontrado", zh: "未找到结果", cs: "Nic nenalezeno", es: "Sin resultados", de: "Nichts gefunden", fr: "Aucun résultat", tr: "Sonuç yok", tw: "找不到結果", ko: "결과 없음", uk: "Нічого не знайдено", pl: "Nic nie znaleziono"), RECT { left: p(24), top: p(NAV_TOP), right: p(SIDE - 16), bottom: p(NAV_TOP + NAV_H) }, t.dim, DT_LEFT);
        }
        ink.clip = whole;
        RestoreDC(mem, saved);
    }
}

/// The green of "all is well" as text: darker on a light background.
pub(super) fn good(t: &Theme) -> u32 {
    if t.themed { t.good } else if t.light { rgb(20, 128, 54) } else { mix(winrust_common::style::GOOD, rgb(255, 255, 255), 0.25) }
}

/// The yellow of "look at this", on a light background the amber that shows there.
pub(super) fn warn(t: &Theme) -> u32 {
    if t.light { rgb(176, 104, 0) } else { t.warn }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages() -> Vec<Page> {
        let info = |s: &str| Row::Info(s.into(), String::new());
        let mut v: Vec<Page> = (0..PAGE_KEYS.len()).map(|i| Page { title: format!("Page {i}"), rows: vec![] }).collect();
        v[0] = Page { title: "Экран".into(), rows: vec![Row::Header("Цвет".into()), info("Ночной свет"), info("Ночной свет")] };
        v[1] = Page { title: "Звук".into(), rows: (0..9).map(|i| info(&format!("Громкость {i}"))).collect() };
        v[APPS_PAGE].rows = vec![info("Ночной браузер")];
        v
    }

    #[test]
    fn an_empty_search_groups_every_page_and_search_results_have_no_groups() {
        let mut p = pages();
        for i in 0..PAGE_KEYS.len() {
            assert!(page_group(i).is_some(), "page {i} missing sidebar group");
        }
        let all = entries_with(&p, "  ", |_| true);
        assert_eq!(all.iter().filter(|e| e.is_item()).count(), p.len());
        assert_eq!(all.iter().filter(|e| !e.is_item()).count(), 5);
        assert!(matches!(all[0], Entry::Group(groups::Group::System)));
        let no_bar = entries_with(&p, "  ", |i| page_visible_with(i, false));
        assert_eq!(no_bar.iter().filter(|e| e.is_item()).count(), p.len() - 1);
        assert_eq!(no_bar.iter().filter(|e| !e.is_item()).count(), 5);
        p[1].rows = ["Вывод", "Ввод"].iter().flat_map(|h| [Row::Header((*h).into()), Row::Info("Громкость".into(), String::new())]).collect();
        let list = entries_with(&p, "громк", |i| i != TOPBAR_PAGE);
        assert!(list.iter().all(Entry::is_item), "search results must not contain group lines");
        let texts: Vec<_> = list.iter().filter_map(|e| match e { Entry::Item(h) => Some(line_text(h, &list, &p)), _ => None }).collect();
        assert_eq!(texts, ["Громкость · Вывод", "Громкость · Ввод"]);
        let one = entries_with(&p, "цвет", |_| true);
        assert!(one.iter().all(Entry::is_item));
        let Entry::Item(first) = &one[0] else { panic!("expected item") };
        assert_eq!(line_text(first, &one, &p), "Цвет");
    }

    #[test]
    fn a_picked_line_is_scrolled_into_view_and_keys_skip_group_captions() {
        let flat: Vec<Entry> = (0..20).map(|page| Entry::Item(find::Hit { page: page % PAGE_KEYS.len(), card: String::new(), section: String::new(), name: String::new() })).collect();
        assert_eq!((scroll_to(&flat, 2, 0, 700), scroll_to(&flat, 1, 500, 700)), (0, NAV_H));
        assert_eq!(scroll_to(&flat, 19, 0, 500), max_scroll(&flat, 500));

        let grouped = entries_with(&pages(), "", |_| true);
        assert_eq!(first_item(&grouped), Some(1));
        assert_eq!(step_item(&grouped, None, false), Some(1));
        assert_eq!(step_item(&grouped, Some(1), true), Some(1));
        // index 5 is Bluetooth (last in System), index 6 is Group(AppsUpdates), index 7 is Apps
        assert!(matches!(grouped[6], Entry::Group(groups::Group::AppsUpdates)));
        assert_eq!(step_item(&grouped, Some(5), false), Some(7));
        assert_eq!(step_item(&grouped, Some(7), true), Some(5));
        assert_eq!(scroll_to(&grouped, 1, 200, 500), 0);
        assert_eq!(scroll_to(&grouped, grouped.len() - 1, 0, 440), max_scroll(&grouped, 440));
    }

    #[test]
    fn hiding_mini_extends_the_overview_across_the_button_and_gap() {
        for dpi in [96, 120, 144, 192, 240] {
            let (logo, visible) = header(dpi, true);
            let button = visible.unwrap();
            let (wide, hidden) = header(dpi, false);
            assert!(hidden.is_none());
            assert_eq!(wide.right, search_pill(dpi).right);
            assert_eq!(header_at(dpi, true, logo.right, logo.top), None);
            assert_eq!(header_at(dpi, true, button.left, logo.top), Some(Nav::Mini));
            for x in logo.right..button.right {
                assert_eq!(header_at(dpi, false, x, logo.top), Some(Nav::Logo));
            }
            assert_eq!(header_at(dpi, false, button.right, logo.top), None);
        }
    }

    #[test]
    fn the_sidebar_is_hit_where_it_is_drawn_at_every_scale() {
        for dpi in [96, 120, 144, 192] {
            let p = |v: i32| v * dpi / 96;
            let a = App { pages: pages(), dpi, ..App::default() };
            let list = entries(&a.pages, &a.nav_query);
            let tops = entry_tops(&list);
            let tall = NAV_TOP + total_height(&list) + 6 + FOOT;
            let ch = p(tall);
            let hit = |y: i32| at(&a, p(SIDE / 2), y, ch);
            assert_eq!(at(&a, p(SIDE - 38), p(44), ch), Some(Nav::Mini));
            let (logo, button) = header(dpi, true);
            assert!(logo.right < button.unwrap().left);
            assert!(button.unwrap().bottom < search_pill(dpi).top);
            assert_eq!((hit(p(40)), hit(p(100)), hit(ch - p(30))), (Some(Nav::Logo), Some(Nav::Search), Some(Nav::User)));
            for (i, entry) in list.iter().enumerate() {
                let mid = p(NAV_TOP + (tops[i] + tops[i + 1]) / 2);
                let expected = entry.is_item().then_some(Nav::Item(i));
                assert_eq!(hit(mid), expected, "entry {i} at dpi={dpi}");
            }
            assert_eq!(at(&a, p(SIDE), p(NAV_TOP + 5), ch), None);
            assert_eq!(max_scroll(&list, tall), 0);
            // a short window: the last line comes into view at the end of the scroll
            let a = App { nav_scroll: max_scroll(&list, 440), ..a };
            assert!(a.nav_scroll > 0);
            assert_eq!(at(&a, p(SIDE / 2), p(440 - FOOT - 10), p(440)), Some(Nav::Item(list.len() - 1)));
        }
    }

    #[test]
    fn sidebar_search_placeholder_fits_all_locales_without_clipping_across_dpi() {
        use winrust_common::Lang::*;
        let langs = [En, Ru, Ja, Pt, Zh, Cs, Es, De, Fr, Tr, ZhTw, Ko, Uk];
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            for dpi in [96, 120, 144, 192] {
                let pr = search_placeholder_rect(dpi);
                let hr = search_hint_rect(dpi);
                assert!(pr.right <= hr.left, "placeholder overlaps Ctrl+K at dpi={dpi}");
                let body_px = (13.5 * dpi as f32 / 96.0).round() as i32;
                let hint_px = (12.0 * dpi as f32 / 96.0).round() as i32;
                let body_font = CreateFontW(-body_px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr()) as isize;
                let hint_font = CreateFontW(-hint_px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr()) as isize;
                let hint_w = text_width(dc, hint_font, "Ctrl+K");
                assert!(hint_w <= hr.right - hr.left, "Ctrl+K clipped at dpi={dpi}: {hint_w} > {}", hr.right - hr.left);
                for l in langs {
                    let s = search_placeholder_for(l);
                    let w = text_width(dc, body_font, s);
                    let avail = pr.right - pr.left;
                    assert!(w <= avail, "{l:?} ({s:?}) clipped at dpi={dpi}: {w}px > {avail}px");
                }
                DeleteObject(body_font as _);
                DeleteObject(hint_font as _);
            }
            DeleteDC(dc);
        }
    }
}
