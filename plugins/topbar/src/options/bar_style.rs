//! Style-dependent bar flags, Start layout choices and bar metrics.

use super::*;

/// Windows 7 look family: every taskbar button is a wide pane with the app's name on it, a two-column Start menu and a
/// taskbar with its tools behind one dropdown.
pub(crate) fn win7() -> bool {
    style().is_win7()
}

/// The Aero look of the Windows 7 style: a glass bar, a round Start orb and a tile under each running app. The
/// Win7 dark style has the same taskbar and Start menu without them.
pub(crate) fn win7_aero() -> bool {
    style() == Style::Win7
}

/// Windows 7 two-column Start menu: always on in the Windows 7 style, or opt-in on any other style.
pub(crate) fn start_win7() -> bool { start_win7_of(win7(), opt(Opt::StartWin7)) }
pub(crate) fn start_win7_of(style_win7: bool, opt_val: u32) -> bool { style_win7 || opt_val != 0 }
/// macOS Start layout: active in the macOS style unless the Windows 7 Start menu is enabled.
pub(crate) fn start_mac() -> bool { start_mac_of(mac(), start_win7()) }
pub(crate) fn start_mac_of(is_mac: bool, is_win7: bool) -> bool { is_mac && !is_win7 }

/// Whether the Settings gear shows at the bar's left end. The Windows 7 style keeps it in the tools dropdown.
pub(crate) fn gear_on_bar() -> bool {
    opt(Opt::NoGear) == 0 && !win7()
}

/// Bar button width limits in bar pixels for the current style and bar size: (smallest compact, largest compact,
/// largest labeled). The Windows 7 style is slimmer, so more of the taskbar fits on one row.
pub(crate) fn bar_button_limits() -> (i32, i32, i32) {
    let s = i18n::style::bar_size() as usize % 4;
    if win7() {
        (sc(14), sc(36 + [-4, 0, 6, -8][s]), sc(124 + [-12, 0, 16, -20][s]))
    } else {
        (sc(16), sc(44 + [-6, 0, 8, -12][s] + spacing_delta()), sc(160 + [-12, 0, 20, -24][s]))
    }
}

/// Gap between the bar's app buttons.
pub(crate) fn bar_gap() -> i32 {
    sc(if side_titles() { 2 } else if win7() { 3 } else { 4 })
}

/// Whether app buttons draw their title. `Titles` always does (vertical bars of the second monitors too),
/// `Icons` never does, `Combined` follows the style: Windows 7 labels every button, and the wide side bar is
/// all titles.
pub(crate) fn labels_of(mode: ButtonMode, style_win7: bool, side_titles: bool, vertical: bool) -> bool {
    match mode {
        ButtonMode::Titles => true,
        ButtonMode::Icons => false,
        ButtonMode::Combined => style_win7 || (side_titles && vertical),
    }
}

/// Whether the main bar's buttons get a label and a wide slot: the never-combine option on any style, and
/// always in Win7, where grouped icons are the one thing Windows 7's own taskbar never showed.
pub(crate) fn show_labels() -> bool {
    !vert() && labels_of(button_mode(), win7(), side_titles(), false)
}

/// The same for a bar on the second monitors, which draws vertical rows too: `Titles` and the wide side bar
/// keep their labels there, `Icons` stays icon-only.
pub(crate) fn bar_labels() -> bool {
    labels_of(button_mode(), win7(), side_titles(), vert())
}

/// The width the show-desktop strip at the bar's right end takes in logical px (12 like Windows 7's own).
pub(crate) fn showdesk_w() -> i32 {
    12
}

/// Effective Search state for the current bar style: `(shown, wide_pill)`.
pub(crate) fn search_state() -> (bool, bool) {
    if mac_dock() {
        let s = i18n::style::glass_cfg().search;
        (s != 0, s == 1)
    } else {
        (opt(Opt::NoSearch) == 0, opt(Opt::SearchPill) != 0)
    }
}

/// Effective Task View button visibility for the current bar style.
pub(crate) fn taskview_shown() -> bool {
    if mac_dock() { i18n::style::glass_cfg().taskview } else { opt(Opt::NoTaskView) == 0 }
}

/// Effective Mod store banner visibility in Start for the current bar style.
pub(crate) fn store_shown() -> bool {
    if mac() { i18n::style::glass_cfg().store } else { opt(Opt::NoStore) == 0 }
}

/// Applies a bar-option change to Oxid's `GlassCfg` for settings shared with `glass.txt`.
pub(crate) fn apply_glass_opt(cfg: &mut i18n::style::GlassCfg, o: Opt, v: u32, search_pill: bool, no_search: bool) -> bool {
    match o {
        Opt::NoSearch => {
            let next = if v != 0 { 0 } else if search_pill { 1 } else { 2 };
            if cfg.search == next { return false; }
            cfg.search = next;
            true
        }
        Opt::SearchPill => {
            if no_search { return false; }
            let next = if v != 0 { 1 } else { 2 };
            if cfg.search == next { return false; }
            cfg.search = next;
            true
        }
        Opt::NoTaskView => {
            let next = v == 0;
            if cfg.taskview == next { return false; }
            cfg.taskview = next;
            true
        }
        Opt::NoStore => {
            let next = v == 0;
            if cfg.store == next { return false; }
            cfg.store = next;
            true
        }
        _ => false,
    }
}

/// Mirrors `Opt::*` updates into `glass.txt` when the active style reads those fields from `GlassCfg`.
pub(crate) fn sync_glass_opt(o: Opt, v: u32) {
    let active = match o {
        Opt::NoSearch | Opt::SearchPill | Opt::NoTaskView => mac_dock(),
        Opt::NoStore => mac(),
        _ => false,
    };
    if !active { return; }
    let mut cfg = i18n::style::shared_cfg();
    if apply_glass_opt(&mut cfg, o, v, opt(Opt::SearchPill) != 0, opt(Opt::NoSearch) != 0) {
        let _ = i18n::style::save_glass(&cfg);
    }
}

pub(crate) fn sync_glass_diffs(old: &[u32; OPTS.len()], next: &[u32; OPTS.len()]) {
    for o in [Opt::NoSearch, Opt::SearchPill, Opt::NoTaskView, Opt::NoStore] {
        let i = o as usize;
        if old[i] != next[i] { sync_glass_opt(o, next[i]); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_the_button_mode_and_the_side_bar() {
        use ButtonMode::*;
        // Combined: the Windows 7 style and the wide side bar label, the plain styles do not.
        assert!(!labels_of(Combined, false, false, false));
        assert!(labels_of(Combined, true, false, false));
        assert!(!labels_of(Combined, false, true, false)); // the side-title option means nothing on a horizontal bar
        assert!(labels_of(Combined, false, true, true));
        // Titles label on either orientation; Icons nowhere, and the icon-only choice wins over Win7's labels.
        assert!(labels_of(Titles, false, false, false));
        assert!(labels_of(Titles, false, false, true));
        assert!(!labels_of(Icons, false, false, false));
        assert!(!labels_of(Icons, false, true, true));
        assert!(!labels_of(Icons, true, false, false));
    }

    #[test]
    fn start_win7_is_on_for_win7_style_or_opt() {
        assert!(!start_win7_of(false, 0));
        assert!(start_win7_of(false, 1));
        assert!(start_win7_of(true, 0));
        assert!(start_win7_of(true, 1));
    }

    #[test]
    fn start_mac_yields_to_win7_start() {
        assert!(!start_mac_of(false, false));
        assert!(!start_mac_of(false, true));
        assert!(start_mac_of(true, false));
        assert!(!start_mac_of(true, true));
    }

    #[test]
    fn glass_opt_syncs_search_taskview_and_store() {
        let mut cfg = i18n::style::GLASS_DEFAULT;
        assert!(apply_glass_opt(&mut cfg, Opt::NoSearch, 1, false, false));
        assert_eq!(cfg.search, 0);
        assert!(!apply_glass_opt(&mut cfg, Opt::NoSearch, 1, false, false));
        assert!(!apply_glass_opt(&mut cfg, Opt::SearchPill, 1, true, true));
        assert_eq!(cfg.search, 0);
        assert!(apply_glass_opt(&mut cfg, Opt::NoSearch, 0, true, false));
        assert_eq!(cfg.search, 1);
        assert!(apply_glass_opt(&mut cfg, Opt::SearchPill, 0, false, false));
        assert_eq!(cfg.search, 2);
        assert!(apply_glass_opt(&mut cfg, Opt::NoTaskView, 1, false, false));
        assert!(!cfg.taskview);
        assert!(apply_glass_opt(&mut cfg, Opt::NoStore, 0, false, false));
        assert!(cfg.store);
    }
}
