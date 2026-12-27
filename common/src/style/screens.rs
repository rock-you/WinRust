//! The Oxid dock's own settings on one monitor: %ProgramData%\WinRust\glass-screens.txt has a `[monitor key]` section for
//! each display whose dock was set apart, with `glass.txt`'s names and the parts of the dock below. A display without a
//! section (or with `own=0`) has the main bar's dock.

use super::{glass::parse_glass_over, *};
use std::{cell::Cell, path::PathBuf};

/// What one dock can have of its own; the rest of `glass.txt` (Start, the font, the seconds) is one for all.
const NAMES: [&str; 13] = ["liquid", "tint", "clarity", "appearance", "search", "taskview", "bell", "fill", "icon", "dock", "dots", "round", "look"];

/// The parts of another monitor's dock, and how it hides.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Parts {
    pub start: bool,
    /// Pinned apps that are not running.
    pub pins: bool,
    pub tray: bool,
    pub clock: bool,
    /// Processor, memory and the mods' widgets.
    pub widgets: bool,
    pub hide: AutoHide,
}

/// A display's section.
#[derive(Clone, PartialEq, Debug)]
pub struct ScreenDock {
    pub key: String,
    /// Off: the display has the main bar's dock, what is here is kept for later.
    pub own: bool,
    pub cfg: GlassCfg,
    pub parts: Parts,
}

static FILE: Cached<String> = Cached::new("glass-screens.txt", String::new());

pub(super) fn invalidate() {
    FILE.invalidate();
}

/// Every section, on top of the main dock's settings. Re-read once a second.
pub fn screen_docks() -> Vec<ScreenDock> {
    parse(&FILE.get(|t| t.unwrap_or_default().to_string()), &lend(None, glass_cfg))
}

/// The settings of the display `key`, None when it has the main bar's.
pub fn screen_dock(key: &str) -> Option<ScreenDock> {
    screen_docks().into_iter().find(|s| s.own && s.key.eq_ignore_ascii_case(key))
}

/// Writes the section of a display and leaves the others as they are.
pub fn save_screen_dock(s: &ScreenDock) -> io::Result<()> {
    let mut all = screen_docks();
    all.retain(|x| !x.key.eq_ignore_ascii_case(&s.key));
    all.push(s.clone());
    let text: String = all.iter().map(text).collect();
    write_file("glass-screens.txt", &text)?;
    FILE.store(text);
    Ok(())
}

fn parse(text: &str, main: &GlassCfg) -> Vec<ScreenDock> {
    let mut out: Vec<ScreenDock> = Vec::new();
    let parts = Parts { start: true, pins: true, tray: true, clock: true, widgets: true, hide: AutoHide::Off };
    for l in text.lines().map(str::trim) {
        if let Some(key) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push(ScreenDock { key: key.to_string(), own: true, cfg: *main, parts });
            continue;
        }
        let (Some(s), Some((name, value))) = (out.last_mut(), l.split_once('=')) else { continue };
        let on = value.trim() != "0";
        match name.trim() {
            "own" => s.own = on,
            "start" => s.parts.start = on,
            "pins" => s.parts.pins = on,
            "tray" => s.parts.tray = on,
            "clock" => s.parts.clock = on,
            "widgets" => s.parts.widgets = on,
            "hide" => s.parts.hide = AutoHide::from_file(value.trim().parse().unwrap_or(0)),
            n if NAMES.contains(&n) => s.cfg = parse_glass_over(s.cfg, l),
            _ => {}
        }
    }
    out
}

fn text(s: &ScreenDock) -> String {
    let p = &s.parts;
    let glass = glass_text(&s.cfg);
    let mine: String = glass.lines().filter(|l| l.split_once('=').is_some_and(|(n, _)| NAMES.contains(&n))).map(|l| format!("{l}\n")).collect();
    let head = format!("[{}]\nown={}\nstart={}\npins={}\ntray={}\nclock={}\nwidgets={}\nhide={}\n", s.key, s.own as u8, p.start as u8, p.pins as u8, p.tray as u8, p.clock as u8, p.widgets as u8, p.hide as u8);
    head + &mine
}

thread_local! {
    static LENT: Cell<Option<(GlassCfg, AutoHide)>> = const { Cell::new(None) };
}

/// Runs `f` with `own` in place of the main dock's settings on this thread: `glass_cfg` and `autohide_mode` return it.
/// None: the main dock's.
pub fn lend<R>(own: Option<(GlassCfg, AutoHide)>, f: impl FnOnce() -> R) -> R {
    let was = LENT.replace(own);
    let out = f();
    LENT.set(was);
    out
}

pub(super) fn lent() -> Option<(GlassCfg, AutoHide)> {
    LENT.get()
}

/// The file `name` of the bar's own settings, None when it is not there.
fn bar_file(name: &str) -> Option<String> {
    std::fs::read_to_string(PathBuf::from(std::env::var_os("APPDATA")?).join(name)).ok()
}

/// Whether "Several monitors" in the bar's settings leaves `part` on the docks without settings of their own.
fn has(part: &str) -> bool {
    bar_file(&format!("topbar-second-no-{part}.txt")).is_none_or(|t| matches!(t.trim(), "" | "0"))
}

/// The settings of the docks without settings of their own: the main one's, without Search when it is off for them.
pub fn shared_cfg() -> GlassCfg {
    let main = lend(None, glass_cfg);
    GlassCfg { search: if has("search") { main.search } else { 0 }, ..main }
}

/// What the docks without settings of their own show and how they hide.
pub fn shared_parts() -> Parts {
    Parts { start: has("start"), pins: has("pins"), tray: has("tray"), clock: has("clock"), widgets: has("widgets"), hide: lend(None, autohide_mode) }
}

/// The displays that have a bar beside the main one: their number, as WinRust Settings counts them, and their key.
pub fn bar_screens() -> Vec<(usize, String)> {
    if bar_file("topbar-primary-only.txt").is_some() {
        return Vec::new();
    }
    let chosen = bar_file("topbar-bar-monitor.txt").unwrap_or_default();
    let name: Vec<u16> = chosen.trim().encode_utf16().chain([0]).collect();
    let main = if name.len() > 1 { crate::bar_displays::monitor_key(&name) } else { None };
    let all: Vec<_> = crate::live_wallpaper::displays().into_iter().map(|d| (d.key, d.rect)).collect();
    others(all, main.as_deref(), &crate::bar_displays::list())
}

/// `all` (key, rectangle) without the main bar's display (`main`, else the primary one: it starts at 0, 0) and the
/// `hidden` ones.
fn others(all: Vec<(String, (i32, i32, i32, i32))>, main: Option<&str>, hidden: &str) -> Vec<(usize, String)> {
    let main = main.filter(|m| all.iter().any(|d| d.0 == *m)).map(str::to_string);
    let other = |(key, r): &(String, (i32, i32, i32, i32))| {
        let hosts = match &main {
            Some(m) => key == m,
            None => (r.0, r.1) == (0, 0),
        };
        !hosts && !key.is_empty() && !crate::bar_displays::listed(hidden, key)
    };
    all.into_iter().enumerate().filter(|(_, d)| other(d)).map(|(i, d)| (i + 1, d.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = r"\\?\DISPLAY#SAM0F9E#5&2a7c&0&UID4353#{e6f0}";
    const B: &str = r"\\?\DISPLAY#DEL4321#5&1b2c&0&UID4354#{e6f0}";

    #[test]
    fn a_display_keeps_its_own_settings_and_shares_the_rest() {
        let parts = Parts { start: false, pins: true, tray: false, clock: true, widgets: false, hide: AutoHide::Smart };
        let a = ScreenDock { key: A.into(), own: true, cfg: GlassCfg { tint: 80, dock: 34, seconds: true, ..GLASS_DEFAULT }, parts };
        let b = ScreenDock { key: B.into(), own: false, cfg: GLASS_DEFAULT, parts: Parts { hide: AutoHide::Always, ..parts } };
        let file = text(&a) + &text(&b);
        let main = GlassCfg { tint: 10, font: 2, ..GLASS_DEFAULT };
        let read = parse(&file, &main);
        assert_eq!(read[0].cfg, GlassCfg { tint: 80, dock: 34, seconds: false, font: 2, ..GLASS_DEFAULT }); // the seconds are the main bar's
        assert_eq!((read[0].key.as_str(), read[0].own, read[0].parts), (A, true, parts));
        assert_eq!((read[1].key.as_str(), read[1].own, read[1].parts.hide), (B, false, AutoHide::Always));
    }

    #[test]
    fn a_section_says_only_what_differs() {
        let main = GlassCfg { round: 5, ..GLASS_DEFAULT };
        let read = parse("tint=1\n[k]\ntint=90\nfavorites=0\njunk\n", &main);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].cfg, GlassCfg { tint: 90, ..main });
        assert!(read[0].own && read[0].parts.start && read[0].parts.widgets);
        assert!(parse("", &main).is_empty());
    }

    #[test]
    fn lent_settings_end_with_the_call() {
        let own = GlassCfg { tint: 77, ..GLASS_DEFAULT };
        lend(Some((own, AutoHide::Always)), || {
            assert_eq!((glass_cfg(), autohide()), (own, true));
            lend(None, || assert_eq!(lent(), None));
            assert_eq!(glass_cfg(), own);
        });
        assert_eq!(lent(), None);
    }

    #[test]
    fn every_display_but_the_main_bars_can_be_set_apart() {
        let all = vec![("p".to_string(), (0, 0, 1920, 1080)), ("r".into(), (1920, 0, 3840, 1080)), ("l".into(), (-1920, 0, 0, 1080))];
        let (p, r, l) = ((1, "p".to_string()), (2, "r".to_string()), (3, "l".to_string()));
        assert_eq!(others(all.clone(), None, ""), [r.clone(), l.clone()]);
        assert_eq!(others(all.clone(), Some("r"), ""), [p, l.clone()]);
        assert_eq!(others(all.clone(), Some("gone"), ""), [r.clone(), l]); // unplugged: the bar is on the primary one
        assert_eq!(others(all, None, "l\n"), [r]);
    }
}
