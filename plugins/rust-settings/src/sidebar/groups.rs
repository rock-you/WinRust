//! Sidebar section groups and variable-height list geometry.

use super::*;

const GROUP_H: i32 = 22;
pub(super) const GROUP_GAP: i32 = 6;

/// Non-clickable section captions grouping the sidebar pages when search is empty.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Group {
    System,
    AppsUpdates,
    WinRust,
    SecurityShortcuts,
    UpdatesAbout,
}

impl Group {
    pub(super) fn title(self) -> &'static str {
        match self {
            Group::System => t!("Система", "System", ar: "النظام", ja: "システム", pt: "Sistema", zh: "系统", cs: "Systém", es: "Sistema", de: "System", fr: "Système", tr: "Sistem", tw: "系統", ko: "시스템", uk: "Система", pl: "System"),
            Group::AppsUpdates => t!("Приложения и обновления", "Apps & updates", ar: "التطبيقات والتحديثات", ja: "アプリと更新", pt: "Apps e atualizações", zh: "应用与更新", cs: "Aplikace a aktualizace", es: "Aplicaciones y actualizaciones", de: "Apps & Updates", fr: "Applications et mises à jour", tr: "Uygulamalar ve güncellemeler", tw: "應用程式與更新", ko: "앱 및 업데이트", uk: "Програми та оновлення", pl: "Aplikacje i aktualizacje"),
            Group::WinRust => "WinRust",
            Group::SecurityShortcuts => t!("Безопасность и клавиши", "Security & shortcuts", ar: "الأمان والاختصارات", ja: "セキュリティとショートカット", pt: "Segurança e atalhos", zh: "安全与快捷键", cs: "Zabezpečení a zkratky", es: "Seguridad y atajos", de: "Sicherheit & Tastenkürzel", fr: "Sécurité et raccourcis", tr: "Güvenlik ve kısayollar", tw: "安全性與快速鍵", ko: "보안 및 단축키", uk: "Безпека та гарячі клавіші", pl: "Bezpieczeństwo i skróty"),
            Group::UpdatesAbout => t!("Обновления и о системе", "Updates & about", ar: "التحديثات وحول", ja: "更新とバージョン情報", pt: "Atualizações e sobre", zh: "更新与关于", cs: "Aktualizace a o systému", es: "Actualizaciones y acerca de", de: "Updates & Info", fr: "Mises à jour et à propos", tr: "Güncellemeler ve hakkında", tw: "更新與關於", ko: "업데이트 및 정보", uk: "Оновлення та про систему", pl: "Aktualizacje i informacje"),
        }
    }
}

/// Which sidebar section a page belongs to, keeping `PAGE_KEYS` / `ICONS` indices intact.
pub(super) fn page_group(page: usize) -> Option<Group> {
    match page {
        0..=BT_PAGE => Some(Group::System),
        APPS_PAGE..=WU_PAGE => Some(Group::AppsUpdates),
        PERSONAL_PAGE..=MENU_PAGE => Some(Group::WinRust),
        SECURITY_PAGE..=SHORTCUTS_PAGE => Some(Group::SecurityShortcuts),
        WINRUST_UPDATE_PAGE..=ABOUT_PAGE => Some(Group::UpdatesAbout),
        _ => None,
    }
}

/// One line in the sidebar list: either a non-clickable section caption or a clickable page/search hit.
#[derive(Debug, PartialEq)]
pub(crate) enum Entry {
    Group(Group),
    Item(find::Hit),
}

impl Entry {
    pub(super) fn is_item(&self) -> bool {
        matches!(self, Entry::Item(_))
    }
}

/// Height of sidebar entry `i` in logical px.
fn entry_h(entries: &[Entry], i: usize) -> i32 {
    match entries[i] {
        Entry::Group(_) => if i == 0 { GROUP_H } else { GROUP_H + GROUP_GAP },
        Entry::Item(_) => NAV_H,
    }
}

/// Cumulative logical y offsets from `NAV_TOP` (`len() == entries.len() + 1`).
pub(super) fn entry_tops(entries: &[Entry]) -> Vec<i32> {
    let mut tops = Vec::with_capacity(entries.len() + 1);
    let mut y = 0;
    for i in 0..entries.len() {
        tops.push(y);
        y += entry_h(entries, i);
    }
    tops.push(y);
    tops
}

pub(super) fn total_height(entries: &[Entry]) -> i32 {
    (0..entries.len()).map(|i| entry_h(entries, i)).sum()
}

pub(super) fn first_item(entries: &[Entry]) -> Option<usize> {
    entries.iter().position(Entry::is_item)
}

pub(super) fn resolve_item(entries: &[Entry], picked: Option<usize>) -> Option<usize> {
    picked.filter(|&i| entries.get(i).is_some_and(Entry::is_item)).or_else(|| first_item(entries))
}

/// Next clickable item index when moving up or down, skipping group captions.
pub(super) fn step_item(entries: &[Entry], picked: Option<usize>, up: bool) -> Option<usize> {
    let Some(cur) = picked.filter(|&i| i < entries.len()) else {
        return first_item(entries);
    };
    if up {
        entries[..cur.min(entries.len())].iter().rposition(Entry::is_item).or_else(|| first_item(entries))
    } else {
        entries.iter().enumerate().skip(cur.saturating_add(1)).find(|(_, e)| e.is_item()).map(|(i, _)| i)
            .or_else(|| entries.iter().rposition(Entry::is_item))
    }
}

/// The lines for `query`: every visible page grouped under section captions when empty, else search hits only.
pub(super) fn entries_with(pages: &[Page], query: &str, visible: impl Fn(usize) -> bool) -> Vec<Entry> {
    if query.trim().is_empty() {
        let mut out = Vec::with_capacity(pages.len() + 5);
        let mut last = None;
        for page in (0..pages.len()).filter(|&i| visible(i)) {
            if let Some(g) = page_group(page).filter(|&g| last != Some(g)) {
                out.push(Entry::Group(g));
                last = Some(g);
            }
            out.push(Entry::Item(find::Hit { page, card: String::new(), section: String::new(), name: String::new() }));
        }
        return out;
    }
    find::hits_with(pages, query, visible).into_iter().map(Entry::Item).collect()
}

pub(crate) fn entries(pages: &[Page], query: &str) -> Vec<Entry> {
    entries_with(pages, query, page_visible)
}

/// How far the list can be scrolled (logical px) for `list` in a client area `ch` (logical px) high.
pub(crate) fn max_scroll(list: &[Entry], ch: i32) -> i32 {
    (NAV_TOP + total_height(list) + 6 + FOOT - ch).max(0)
}

/// The scroll position (logical px) nearest to `scroll` that shows line `i` whole in a client area `ch` high.
pub(super) fn scroll_to(list: &[Entry], i: usize, scroll: i32, ch: i32) -> i32 {
    let tops = entry_tops(list);
    if i >= list.len() {
        return scroll.clamp(0, max_scroll(list, ch));
    }
    let top = if i > 0 && matches!(list[i - 1], Entry::Group(_)) { tops[i - 1] } else { tops[i] };
    scroll.max(NAV_TOP + tops[i + 1] + 6 + FOOT - ch).min(top).clamp(0, max_scroll(list, ch))
}
