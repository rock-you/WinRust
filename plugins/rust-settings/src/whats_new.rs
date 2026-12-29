//! Versioned list of recently added/changed settings and last-seen version persistence.
//! Surfaces a "New in this update" card on the overview and small "New" chips on those rows
//! until the user dismisses the notice (persisted under `%APPDATA%\WinRust\settings-seen-version.txt`).

use super::*;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// Identifies a settings row highlighted in the "New in this update" catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    AdaptiveBrightness,
    MoreSound,
    DnsServer,
    DevChannel,
}

/// One entry in the versioned "New in this update" catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) since: &'static str,
    pub(crate) page: usize,
    pub(crate) target: Target,
}

/// Recently added or updated settings, tagged by the WinRust release that introduced them.
/// Page indices match `state::PAGE_KEYS` and must not alter existing page ordering.
pub(crate) const CATALOG: &[Entry] = &[
    Entry { since: "0.9.0", page: 0, target: Target::AdaptiveBrightness },
    Entry { since: "0.9.0", page: 1, target: Target::MoreSound },
    Entry { since: "0.9.0", page: NET_PAGE, target: Target::DnsServer },
    Entry { since: "0.9.0", page: WINRUST_UPDATE_PAGE, target: Target::DevChannel },
];

const SEEN_FILE_NAME: &str = "settings-seen-version.txt";
const MAX_SEEN_FILE_BYTES: u64 = 4096;

#[derive(Default)]
struct State {
    installed: Option<String>,
    active: Vec<Entry>,
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State { installed: None, active: Vec::new() }) };
}

/// Parses a version string such as `"v0.9.0"` or `"0.9.0-dev.1"` into its numeric core parts.
pub(crate) fn parse_version(raw: &str) -> Option<Vec<u32>> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}').trim();
    let stripped = trimmed.strip_prefix('v').or_else(|| trimmed.strip_prefix('V')).unwrap_or(trimmed);
    let core = stripped.split(['-', '+']).next()?;
    if core.is_empty() {
        return None;
    }
    let mut parts = Vec::with_capacity(4);
    for seg in core.split('.') {
        if seg.is_empty() || parts.len() >= 8 {
            return None;
        }
        parts.push(seg.parse::<u32>().ok()?);
    }
    Some(parts)
}

/// Compares two version strings numerically, padding shorter tuples with trailing zeros (`0.9 == 0.9.0`).
pub(crate) fn cmp_version(a: &str, b: &str) -> Option<Ordering> {
    let (va, vb) = (parse_version(a)?, parse_version(b)?);
    let len = va.len().max(vb.len());
    for i in 0..len {
        let ord = va.get(i).copied().unwrap_or(0).cmp(&vb.get(i).copied().unwrap_or(0));
        if ord != Ordering::Equal {
            return Some(ord);
        }
    }
    Some(Ordering::Equal)
}

/// Returns `true` when `installed` is strictly newer than `last_seen`.
pub(crate) fn is_newer(installed: &str, last_seen: &str) -> bool {
    cmp_version(installed, last_seen) == Some(Ordering::Greater)
}

/// Filters `catalog` to entries that should be surfaced for `(installed, last_seen)`.
/// - When `installed` is `None` or unparseable, nothing is shown.
/// - When `last_seen` is a valid version `>= installed`, nothing is shown.
/// - When `last_seen` is a valid version `< installed`, entries with `last_seen < since <= installed` are shown.
/// - When `last_seen` is missing or corrupt, entries introduced in `installed` (`since == installed`) are shown once.
pub(crate) fn unseen_entries<'a>(catalog: &'a [Entry], installed: Option<&str>, last_seen: Option<&str>) -> Vec<&'a Entry> {
    let Some(cur) = installed.filter(|s| parse_version(s).is_some()) else {
        return Vec::new();
    };
    let valid_seen = last_seen.map(str::trim).filter(|s| parse_version(s).is_some());
    match valid_seen {
        Some(seen) => {
            if !is_newer(cur, seen) {
                return Vec::new();
            }
            catalog
                .iter()
                .filter(|e| cmp_version(e.since, seen) == Some(Ordering::Greater) && cmp_version(e.since, cur) != Some(Ordering::Greater))
                .collect()
        }
        None => catalog.iter().filter(|e| cmp_version(e.since, cur) == Some(Ordering::Equal)).collect(),
    }
}

fn seen_file_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("WinRust").join(SEEN_FILE_NAME))
}

/// Reads the persisted last-seen version from `path`, returning `None` if absent, oversized, or invalid.
pub(crate) fn read_seen_at(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_SEEN_FILE_BYTES {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim().trim_start_matches('\u{feff}').trim();
    parse_version(trimmed)?;
    Some(trimmed.to_string())
}

/// Atomically persists `version` as the last-seen version at `path`.
pub(crate) fn write_seen_at(path: &Path, version: &str) -> std::io::Result<()> {
    let trimmed = version.trim();
    if parse_version(trimmed).is_none() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid version"));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let payload = format!("{trimmed}\n");
    winrust_common::style::write_atomic_bytes(path, payload.as_bytes())
}

/// Loads installed and last-seen versions into thread-local state at startup.
pub(crate) fn load() {
    let installed = winrust_common::install::installed_version();
    let last_seen = seen_file_path().and_then(|p| read_seen_at(&p));
    let active = unseen_entries(CATALOG, installed.as_deref(), last_seen.as_deref()).into_iter().copied().collect();
    STATE.with_borrow_mut(|s| {
        s.installed = installed;
        s.active = active;
    });
}

/// Hides the "New in this update" card and row chips immediately, persisting the current installed version.
pub(crate) fn dismiss() {
    let installed = STATE.with_borrow_mut(|s| {
        s.active.clear();
        s.installed.clone()
    });
    if let (Some(ver), Some(path)) = (installed, seen_file_path()) {
        let _ = write_seen_at(&path, &ver);
    }
}

/// Number of currently active (unseen) catalog items.
pub(crate) fn active_count() -> usize {
    STATE.with_borrow(|s| s.active.len())
}

/// Returns the `index`-th active catalog entry.
pub(crate) fn active_entry(index: usize) -> Option<Entry> {
    STATE.with_borrow(|s| s.active.get(index).copied())
}

/// Returns the installed version string (e.g. `"v0.9.0"`) while the notice is active.
pub(crate) fn active_version() -> Option<String> {
    STATE.with_borrow(|s| (!s.active.is_empty()).then(|| s.installed.clone()).flatten())
}

/// Returns `true` when `row` corresponds to `entry`.
pub(crate) fn matches_row(entry: Entry, row: &Row) -> bool {
    let row = match row { Row::Hint(inner, _) => inner.as_ref(), r => r };
    match entry.target {
        Target::AdaptiveBrightness => matches!(row, Row::Switch(_, _, Op::AdaptiveBrightness)),
        Target::MoreSound => matches!(row, Row::Item(_, _, Cmd::ControlApplet("mmsys.cpl"))),
        Target::DnsServer => matches!(row, Row::Cycle(_, _, Op::DnsPreset)),
        Target::DevChannel => matches!(row, Row::Switch(_, _, Op::WinRustDevChannel)),
    }
}

/// Returns `true` when `row` on `page` should display the "New" chip.
pub(crate) fn is_row_new(page: usize, row: &Row) -> bool {
    STATE.with_borrow(|s| s.active.iter().any(|&e| e.page == page && matches_row(e, row)))
}

pub(crate) fn card_title() -> String {
    if let Some(ver) = active_version() {
        tf!("Новое в обновлении {}", "New in this update ({})", ar: "الجديد في هذا التحديث ({})", ja: "このアップデートの最新情報 ({})", pt: "Novidades desta atualização ({})", zh: "本次更新新增 ({})", cs: "Novinky v této aktualizaci ({})", es: "Novedades de esta actualización ({})", de: "Neu in diesem Update ({})", fr: "Nouveautés de cette mise à jour ({})", tr: "Bu güncellemedeki yenilikler ({})", tw: "本次更新內容 ({})", ko: "이번 업데이트의 새 기능 ({})", uk: "Нове в цьому оновленні ({})", pl: "Nowości w tej aktualizacji ({})", ver)
    } else {
        t!("Новое в этом обновлении", "New in this update", ar: "الجديد في هذا التحديث", ja: "このアップデートの最新情報", pt: "Novidades desta atualização", zh: "本次更新新增", cs: "Novinky v této aktualizaci", es: "Novedades de esta actualización", de: "Neu in diesem Update", fr: "Nouveautés de cette mise à jour", tr: "Bu güncellemedeki yenilikler", tw: "本次更新內容", ko: "이번 업데이트의 새 기능", uk: "Нове в цьому оновленні", pl: "Nowości w tej aktualizacji").into()
    }
}

pub(crate) fn dismiss_label() -> &'static str {
    t!("Скрыть", "Dismiss", ar: "إغلاق", ja: "閉じる", pt: "Dispensar", zh: "关闭", cs: "Zavřít", es: "Descartar", de: "Ausblenden", fr: "Masquer", tr: "Kapat", tw: "關閉", ko: "닫기", uk: "Приховати", pl: "Ukryj")
}

pub(crate) fn new_chip_label() -> &'static str {
    t!("Новое", "New", ar: "جديد", ja: "新着", pt: "Novo", zh: "新功能", cs: "Nové", es: "Nuevo", de: "Neu", fr: "Nouveau", tr: "Yeni", tw: "新功能", ko: "새 기능", uk: "Нове", pl: "Nowe")
}

pub(crate) fn entry_title(target: Target) -> &'static str {
    match target {
        Target::AdaptiveBrightness => t!("Адаптивная яркость", "Adaptive brightness", ar: "السطوع التكيفي", ja: "自動明るさ調整", pt: "Brilho adaptável", zh: "自适应亮度", cs: "Adaptivní jas", es: "Brillo adaptable", de: "Adaptive Helligkeit", fr: "Luminosité adaptative", tr: "Uyarlanabilir parlaklık", tw: "自動調整亮度", ko: "적응형 밝기", uk: "Адаптивна яскравість", pl: "Jasność adaptacyjna"),
        Target::MoreSound => t!("Дополнительные параметры звука", "More sound settings", ar: "المزيد من إعدادات الصوت", ja: "サウンドの詳細設定", pt: "Mais configurações de som", zh: "更多声音设置", cs: "Další nastavení zvuku", es: "Más opciones de sonido", de: "Weitere Soundeinstellungen", fr: "Autres paramètres audio", tr: "Diğer ses ayarları", tw: "更多音效設定", ko: "추가 소리 설정", uk: "Додаткові параметри звуку", pl: "Więcej ustawień dźwięku"),
        Target::DnsServer => t!("DNS-сервер", "DNS server", ar: "خادم DNS", ja: "DNS サーバー", pt: "Servidor DNS", zh: "DNS 服务器", cs: "Server DNS", es: "Servidor DNS", de: "DNS-Server", fr: "Serveur DNS", tr: "DNS sunucusu", tw: "DNS 伺服器", ko: "DNS 서버", uk: "DNS-сервер", pl: "Serwer DNS"),
        Target::DevChannel => t!("Канал разработчика", "Developer channel", ar: "قناة المطورين", ja: "開発者チャネル", pt: "Canal de desenvolvedor", zh: "开发者频道", cs: "Vývojářský kanál", es: "Canal de desarrolladores", de: "Entwicklerkanal", fr: "Canal développeur", tr: "Geliştirici kanalı", tw: "開發者頻道", ko: "개발자 채널", uk: "Канал розробника", pl: "Kanał deweloperski"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_compare_versions_handles_prefixes_padding_and_invalid() {
        assert_eq!(parse_version("v0.9.0"), Some(vec![0, 9, 0]));
        assert_eq!(parse_version("  V1.10.2-dev.1 "), Some(vec![1, 10, 2]));
        assert_eq!(parse_version("\u{feff}0.9"), Some(vec![0, 9]));
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("v"), None);
        assert_eq!(parse_version("0..9"), None);
        assert_eq!(parse_version("0.9.x"), None);

        assert_eq!(cmp_version("0.9", "v0.9.0"), Some(Ordering::Equal));
        assert_eq!(cmp_version("v0.10.0", "v0.9.9"), Some(Ordering::Greater));
        assert_eq!(cmp_version("v0.8.9", "v0.9.0"), Some(Ordering::Less));
        assert!(is_newer("v0.9.0", "v0.8.9"));
        assert!(!is_newer("v0.9.0", "0.9.0"));
        assert!(!is_newer("v0.8.0", "v0.9.0"));
    }

    #[test]
    fn unseen_entries_filters_across_upgrade_and_dismiss_states() {
        const SAMPLE: &[Entry] = &[
            Entry { since: "0.8.0", page: 0, target: Target::AdaptiveBrightness },
            Entry { since: "0.9.0", page: 1, target: Target::MoreSound },
            Entry { since: "0.10.0", page: NET_PAGE, target: Target::DnsServer },
        ];
        // Not installed or invalid -> hidden
        assert!(unseen_entries(SAMPLE, None, None).is_empty());
        assert!(unseen_entries(SAMPLE, Some("invalid"), None).is_empty());
        // Already seen same or newer version -> hidden
        assert!(unseen_entries(SAMPLE, Some("v0.9.0"), Some("0.9.0")).is_empty());
        assert!(unseen_entries(SAMPLE, Some("v0.9.0"), Some("v0.10.0")).is_empty());
        // Upgraded from 0.8.0 to 0.9.0 -> shows 0.9.0 items only
        let got: Vec<_> = unseen_entries(SAMPLE, Some("v0.9.0"), Some("v0.8.0")).into_iter().map(|e| e.target).collect();
        assert_eq!(got, vec![Target::MoreSound]);
        // Multi-version jump 0.7.0 -> 0.9.0 -> shows 0.8.0 and 0.9.0, not future 0.10.0
        let jump: Vec<_> = unseen_entries(SAMPLE, Some("v0.9.0"), Some("0.7.0")).into_iter().map(|e| e.target).collect();
        assert_eq!(jump, vec![Target::AdaptiveBrightness, Target::MoreSound]);
        // First time after pre-tracking upgrade (no seen file) -> shows current version's entries
        let first: Vec<_> = unseen_entries(SAMPLE, Some("v0.9.0"), None).into_iter().map(|e| e.target).collect();
        assert_eq!(first, vec![Target::MoreSound]);
        // Corrupt seen file falls back cleanly to current version's entries
        let corrupt: Vec<_> = unseen_entries(SAMPLE, Some("v0.9.0"), Some("not-a-version")).into_iter().map(|e| e.target).collect();
        assert_eq!(corrupt, vec![Target::MoreSound]);
    }

    #[test]
    fn catalog_entries_reference_valid_pages_and_match_expected_rows() {
        assert!(!CATALOG.is_empty());
        for entry in CATALOG {
            assert!(entry.page < PAGE_KEYS.len(), "entry page {} out of bounds", entry.page);
            assert!(parse_version(entry.since).is_some(), "invalid since {}", entry.since);
        }
        let ab = Row::Switch("Adaptive".into(), || Some(true), Op::AdaptiveBrightness);
        let ab_hint = Row::Hint(Box::new(Row::Switch("Adaptive".into(), || None, Op::AdaptiveBrightness)), "hint".into());
        assert!(matches_row(CATALOG[0], &ab));
        assert!(matches_row(CATALOG[0], &ab_hint));
        assert!(!matches_row(CATALOG[1], &ab));
        let sound = Row::Item("More".into(), "mmsys.cpl".into(), Cmd::ControlApplet("mmsys.cpl"));
        assert!(matches_row(CATALOG[1], &sound));
        let dns = Row::Cycle("DNS".into(), String::new, Op::DnsPreset);
        assert!(matches_row(CATALOG[2], &dns));
        let dev = Row::Switch("Dev".into(), || Some(false), Op::WinRustDevChannel);
        assert!(matches_row(CATALOG[3], &dev));
    }

    #[test]
    fn read_and_write_seen_version_round_trips_and_rejects_corrupt_or_oversized() {
        let dir = std::env::temp_dir().join(format!("winrust-whats-new-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings-seen-version.txt");
        assert_eq!(read_seen_at(&path), None);

        write_seen_at(&path, "v0.9.0").expect("write seen version");
        assert_eq!(read_seen_at(&path).as_deref(), Some("v0.9.0"));

        // Reject invalid writes
        assert!(write_seen_at(&path, "garbage").is_err());

        // Reject oversized files
        let big = dir.join("big.txt");
        std::fs::write(&big, vec![b'1'; (MAX_SEEN_FILE_BYTES as usize) + 16]).unwrap();
        assert_eq!(read_seen_at(&big), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
