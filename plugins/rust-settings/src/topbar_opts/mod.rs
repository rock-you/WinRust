//! Topbar %APPDATA% option files (`topbar-*.txt` and `bar-clock.txt`) read/written directly by rust-settings.
//! `%APPDATA%` is user-writable even when topbar runs elevated, so no ACL changes are needed.

use super::*;
use std::path::PathBuf;

pub(crate) mod barmenu_ui; pub(crate) mod cards; pub(crate) mod editors;
pub(crate) mod position_ui;
pub(crate) mod preview;
mod preview_buttons;
pub(crate) mod enhancements;
pub(crate) mod tiler;
pub(crate) mod sections;
mod sections_more;

pub(crate) use cards::{card_at, card_count, card_rect, click_card, close_view, go_cards, home_max_scroll, is_home, open_view, page_title, paint_home, refresh_index, subtitle, with_index};

/// Toggle descriptors for `Op::BarFlag(id)`: `(file, inverted)`.
/// Special IDs handled explicitly: 0 (Island), 1 (IslandHud), 47 (PrtScRegion), 49/50 (ShotClip/File), 53..=57 (clock).
const FLAGS: &[(usize, &str, bool)] = &[
    (2, "topbar-island-stats.txt", false),
    (3, "topbar-island-fullscreen.txt", false),
    (4, "topbar-side-titles.txt", false),
    (5, "topbar-fit-content.txt", false),
    (6, "topbar-no-icon-contrast.txt", true),
    (7, "topbar-no-charge-animation.txt", true),
    (8, "topbar-float-dock.txt", false),
    (9, "topbar-dock-space.txt", false),
    (10, "topbar-start-first.txt", false),
    (11, "topbar-never-combine.txt", false),
    (12, "topbar-no-start-search.txt", false),
    (13, "topbar-no-start-pins.txt", true),
    (14, "topbar-no-search.txt", true),
    (15, "topbar-search-pill.txt", false),
    (16, "topbar-no-taskview.txt", true),
    (17, "topbar-no-store.txt", true),
    (18, "topbar-start-grid.txt", false),
    (19, "topbar-start-all-shortcuts.txt", true),
    (20, "topbar-no-discord-count.txt", true),
    (21, "topbar-keyboard.txt", false),
    (22, "topbar-no-lang.txt", true),
    (23, "topbar-no-network.txt", true),
    (24, "topbar-no-gear.txt", true),
    (25, "topbar-recycle-bin.txt", false),
    (26, "topbar-no-menu-hints.txt", true),
    (27, "topbar-widget-memory.txt", false),
    (28, "topbar-widget-gpu.txt", false),
    (30, "topbar-compact-stats.txt", false),
    (31, "topbar-no-drag-snap.txt", true),
    (32, "topbar-own-monitor.txt", false),
    (33, "topbar-second-no-start.txt", true),
    (34, "topbar-second-no-pins.txt", true),
    (35, "topbar-second-no-tray.txt", true),
    (36, "topbar-second-no-clock.txt", true),
    (37, "topbar-menu-click.txt", true),
    (38, "topbar-wheel-window.txt", false),
    (39, "topbar-no-kill.txt", true),
    (40, "topbar-big-alttab.txt", false),
    (41, "topbar-no-alttab-hover.txt", true),
    (42, "topbar-no-toasts.txt", true),
    (43, "topbar-no-low-battery.txt", true),
    (44, "topbar-no-snip.txt", true),
    (45, "topbar-shot-lens.txt", false),
    (46, "topbar-shot-always.txt", false),
    (48, "topbar-prtsc-windows.txt", false),
    (51, "topbar-record-no-sound.txt", true),
    (52, "topbar-shot-upload.txt", false),
    (58, "topbar-no-sound.txt", true),
    (59, "topbar-no-clock.txt", true),
    (78, "topbar-no-emoji.txt", true),
    (79, "topbar-no-device-battery.txt", true),
];

fn appdata_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

fn read_opt_in(dir: &std::path::Path, name: &str) -> Option<u32> {
    std::fs::read_to_string(dir.join(name)).ok().and_then(|s| s.trim().parse().ok())
}

fn write_opt_in(dir: &std::path::Path, name: &str, v: u32) {
    let f = dir.join(name);
    let _ = if v == 0 { std::fs::remove_file(f) } else { std::fs::write(f, v.to_string()) };
}

pub(super) fn read_opt(name: &str) -> u32 {
    appdata_dir().and_then(|d| read_opt_in(&d, name)).unwrap_or(0)
}

pub(super) fn write_opt(name: &str, v: u32, hint: usize) {
    if let Some(d) = appdata_dir() {
        write_opt_in(&d, name, v);
    }
    reload_topbar(hint);
}

pub(crate) fn reload_topbar(hint: usize) {
    let hw = look::topbar_hwnd();
    if hw.is_null() {
        return;
    }
    unsafe {
        let msg = RegisterWindowMessageW(wide("WinRustReloadBarOpts").as_ptr());
        if msg != 0 {
            PostMessageW(hw, msg, hint, 0);
        }
    }
}

pub(super) fn resolve_island_rest(rest: Option<u32>, slim: Option<u32>, keep_open: Option<u32>) -> u32 {
    if let Some(v) = rest { return v; }
    if slim.is_some_and(|v| v != 0) { return 0; }
    if keep_open.is_some_and(|v| v != 0) { return 2; }
    0
}

pub(super) fn alerts_enabled(setting: u32, island: bool) -> bool {
    setting == 2 || (setting == 0 && island)
}

pub(super) fn island_rest() -> u32 {
    let Some(d) = appdata_dir() else { return 0 };
    resolve_island_rest(
        read_opt_in(&d, "topbar-island-rest.txt"),
        read_opt_in(&d, "topbar-island-slim.txt"),
        read_opt_in(&d, "topbar-island-keep-open.txt"),
    ).min(2)
}

pub(super) fn island_hud_on() -> bool {
    alerts_enabled(read_opt("topbar-island-quiet.txt"), read_opt("topbar-island.txt") != 0)
}

/// Binary 4-byte clock format shared with `topbar/src/settings/clock_format.rs`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ClockFormat {
    pub(super) hour: u8,
    pub(super) date: u8,
    pub(super) seconds: bool,
    pub(super) weekday: bool,
    pub(super) inline: bool,
    pub(super) date_first: bool,
    pub(super) week: bool,
}

impl ClockFormat {
    pub(super) fn decode(raw: &[u8]) -> Self {
        match raw {
            [1, hour @ (0 | 12 | 24), date @ 0..=3, flags @ 0..=31] => Self {
                hour: *hour, date: *date, seconds: flags & 1 != 0, weekday: flags & 2 != 0,
                inline: flags & 4 != 0, date_first: flags & 8 != 0, week: flags & 16 != 0,
            },
            _ => Self::default(),
        }
    }
    pub(super) fn encode(self) -> [u8; 4] {
        let flags = self.seconds as u8 | (self.weekday as u8) << 1 | (self.inline as u8) << 2
            | (self.date_first as u8) << 3 | (self.week as u8) << 4;
        [1, self.hour, self.date, flags]
    }
}

pub(super) fn clock_format() -> ClockFormat {
    appdata_dir().and_then(|d| std::fs::read(d.join("bar-clock.txt")).ok()).map_or_else(ClockFormat::default, |b| ClockFormat::decode(&b))
}

pub(super) fn set_clock_format(f: ClockFormat) {
    if let Some(d) = appdata_dir() {
        let _ = std::fs::write(d.join("bar-clock.txt"), f.encode());
    }
    reload_topbar(0);
}

pub(super) const HIDE_START_POWER_FILE: &str = "topbar-hide-start-power.txt";
pub(super) const START_POWER_FLAG_BASE: u8 = 90;

pub(super) fn start_power_shown_in(dir: &std::path::Path, power_id: u8) -> bool {
    let mask = read_opt_in(dir, HIDE_START_POWER_FILE).unwrap_or(0);
    power_id >= 32 || (mask & (1u32 << power_id)) == 0
}

pub(super) fn toggle_start_power_in(dir: &std::path::Path, power_id: u8) -> u32 {
    let mask = read_opt_in(dir, HIDE_START_POWER_FILE).unwrap_or(0);
    let next = if power_id < 32 { mask ^ (1u32 << power_id) } else { mask };
    write_opt_in(dir, HIDE_START_POWER_FILE, next);
    next
}

pub(super) fn flag_state(id: u8) -> Option<bool> {
    let on = match id {
        0 => read_opt("topbar-island.txt") != 0,
        1 => island_hud_on(),
        47 => read_opt("topbar-prtsc-region.txt") == 1,
        49 => read_opt("topbar-shot-no-clipboard.txt") == 0,
        50 => read_opt("topbar-shot-no-file.txt") == 0,
        53 => clock_format().seconds,
        54 => clock_format().weekday,
        55 => clock_format().week,
        56 => clock_format().date_first,
        57 => clock_format().inline,
        70..=77 => return enhancements::flag(id),
        60..=69 => return editors::extra_flag_state(id),
        START_POWER_FLAG_BASE..=96 => appdata_dir().is_none_or(|d| start_power_shown_in(&d, id - START_POWER_FLAG_BASE)),
        _ => {
            let &(_, file, inv) = FLAGS.iter().find(|f| f.0 == id as usize)?;
            let v = read_opt(file);
            if inv { v == 0 } else { v != 0 }
        }
    };
    Some(on)
}

pub(crate) fn toggle_flag(id: u8) {
    match id {
        tiler::FLAG => tiler::toggle(),
        0 => {
            // Preserve the legacy link when IslandQuiet has never been set explicitly.
            if read_opt("topbar-island-quiet.txt") == 0 {
                write_opt("topbar-island-quiet.txt", if island_hud_on() { 2 } else { 1 }, 0);
            }
            write_opt("topbar-island.txt", (read_opt("topbar-island.txt") == 0) as u32, 0);
        }
        1 => write_opt("topbar-island-quiet.txt", if island_hud_on() { 1 } else { 2 }, 0),
        47 => write_opt("topbar-prtsc-region.txt", if read_opt("topbar-prtsc-region.txt") == 1 { 2 } else { 1 }, 0),
        49 => {
            let next = (read_opt("topbar-shot-no-clipboard.txt") == 0) as u32;
            write_opt("topbar-shot-no-clipboard.txt", next, 0);
            if next != 0 { write_opt("topbar-shot-no-file.txt", 0, 0); }
        }
        50 => {
            let next = (read_opt("topbar-shot-no-file.txt") == 0) as u32;
            write_opt("topbar-shot-no-file.txt", next, 0);
            if next != 0 { write_opt("topbar-shot-no-clipboard.txt", 0, 0); }
        }
        53..=57 => {
            let mut f = clock_format();
            match id {
                53 => f.seconds = !f.seconds,
                54 => f.weekday = !f.weekday,
                55 => f.week = !f.week,
                56 => f.date_first = !f.date_first,
                _ => f.inline = !f.inline,
            }
            set_clock_format(f);
        }
        70..=77 => enhancements::toggle(id),
        60..=69 => editors::extra_toggle_flag(id),
        START_POWER_FLAG_BASE..=96 => {
            if let Some(d) = appdata_dir() {
                toggle_start_power_in(&d, id - START_POWER_FLAG_BASE);
            }
            reload_topbar(0);
        }
        _ => {
            let Some(&(_, file, _)) = FLAGS.iter().find(|f| f.0 == id as usize) else { return };
            write_opt(file, (read_opt(file) == 0) as u32, 0);
        }
    }
}

pub(super) fn flag_fn<const ID: u8>() -> Option<bool> {
    flag_state(ID)
}

pub(crate) fn choice_value<const ID: u8>() -> String {
    let (mut list, cur) = choices(ID);
    cur.filter(|&i| i < list.len()).map(|i| list.swap_remove(i)).unwrap_or_default()
}

pub(crate) fn choices(id: u8) -> (Vec<String>, Option<usize>) {
    if matches!(id, 80..=84) { return enhancements::choices(id); }
    sections::choices(id)
}

pub(crate) fn choose(id: u8, i: usize) {
    if matches!(id, 80..=84) { return enhancements::choose(id, i); }
    sections::choose(id, i);
}

pub(crate) fn rows() -> Vec<Row> {
    sections::rows_for(cards::current_view())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn island_legacy_rules_match_topbar() {
        assert_eq!(resolve_island_rest(Some(1), Some(1), Some(1)), 1);
        assert_eq!(resolve_island_rest(None, Some(1), Some(1)), 0);
        assert_eq!(resolve_island_rest(None, None, Some(1)), 2);
        assert_eq!(resolve_island_rest(None, None, None), 0);
        assert!(alerts_enabled(0, true));
        assert!(!alerts_enabled(0, false));
        assert!(!alerts_enabled(1, true));
        assert!(alerts_enabled(2, false));
    }

    #[test]
    fn clock_format_round_trips_and_rejects_bad_bytes() {
        let f = ClockFormat { hour: 24, date: 2, seconds: true, weekday: true, inline: false, date_first: true, week: true };
        assert_eq!(ClockFormat::decode(&f.encode()), f);
        assert_eq!(ClockFormat::decode(&[0, 12, 1, 0]), ClockFormat::default());
        assert_eq!(ClockFormat::decode(&[1, 99, 1, 0]), ClockFormat::default());
    }

    #[test]
    fn opt_file_zero_deletes_and_nonzero_writes() {
        let dir = std::env::temp_dir().join(format!("wr_opt_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        write_opt_in(&dir, "topbar-island.txt", 1);
        assert_eq!(read_opt_in(&dir, "topbar-island.txt"), Some(1));
        write_opt_in(&dir, "topbar-island.txt", 0);
        assert_eq!(read_opt_in(&dir, "topbar-island.txt"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn topbar_grid_fits_all_cards() {
        assert_eq!(cards::grid_cols(360), 1);
        assert_eq!(cards::grid_cols(460), 2);
        assert_eq!(cards::grid_cols(680), 2);
        assert_eq!(cards::grid_cols(860), 2);
        assert_eq!(card_count(), 9);
    }

    #[test]
    fn start_power_bitmask_persists_and_toggles_cleanly() {
        let dir = std::env::temp_dir().join(format!("wr_start_power_opt_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Absent file means every Start power/session button is shown.
        for id in 0..=6u8 {
            assert!(start_power_shown_in(&dir, id));
        }
        // Hide Lock (0), Sign out (5), and Sleep (1).
        assert_eq!(toggle_start_power_in(&dir, 0), 1 << 0);
        assert_eq!(toggle_start_power_in(&dir, 5), (1 << 0) | (1 << 5));
        assert_eq!(toggle_start_power_in(&dir, 1), (1 << 0) | (1 << 5) | (1 << 1));
        assert!(!start_power_shown_in(&dir, 0));
        assert!(!start_power_shown_in(&dir, 5));
        assert!(!start_power_shown_in(&dir, 1));
        assert!(start_power_shown_in(&dir, 2));
        assert!(start_power_shown_in(&dir, 3));
        assert_eq!(read_opt_in(&dir, HIDE_START_POWER_FILE), Some((1 << 0) | (1 << 5) | (1 << 1)));
        // Toggling them back on restores mask 0 and removes the file.
        assert_eq!(toggle_start_power_in(&dir, 5), (1 << 0) | (1 << 1));
        assert!(start_power_shown_in(&dir, 5));
        assert_eq!(toggle_start_power_in(&dir, 0), 1 << 1);
        assert_eq!(toggle_start_power_in(&dir, 1), 0);
        assert_eq!(read_opt_in(&dir, HIDE_START_POWER_FILE), None);
        assert!(!dir.join(HIDE_START_POWER_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
