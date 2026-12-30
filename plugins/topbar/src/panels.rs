//! Multi-panel profile model and persistence (`%APPDATA%\topbar-panels.txt`).
//! Pure parsing, formatting, and edge-conflict logic is host-testable without Win32.

use crate::workarea::Edge;
use std::cell::RefCell;
use std::path::PathBuf;

/// Maximum simultaneous extra panels (all three edges not occupied by the main bar).
pub(crate) const MAX_EXTRA_PANELS: usize = 3;

/// Per-panel module visibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PanelModules {
    pub(crate) start: bool,
    pub(crate) pins: bool,
    pub(crate) windows: bool,
    pub(crate) search: bool,
    pub(crate) tray: bool,
    pub(crate) clock: bool,
    pub(crate) widgets: bool,
}

impl PanelModules {
    /// Default for a new extra panel: system tray, clock, and widgets (complementing a main taskbar).
    pub(crate) const fn companion() -> Self {
        Self { start: false, pins: false, windows: false, search: false, tray: true, clock: true, widgets: true }
    }
}

/// Configuration for one extra panel instance on the main bar's monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Panel {
    pub(crate) enabled: bool,
    pub(crate) edge: Edge,
    pub(crate) modules: PanelModules,
}

impl Panel {
    pub(crate) const fn new(edge: Edge) -> Self {
        Self { enabled: true, edge, modules: PanelModules::companion() }
    }
}

pub(crate) fn edge_key(edge: Edge) -> &'static str {
    match edge {
        Edge::Left => "left",
        Edge::Right => "right",
        Edge::Top => "top",
        Edge::Bottom => "bottom",
    }
}

pub(crate) fn parse_edge(s: &str) -> Option<Edge> {
    match s.trim().to_ascii_lowercase().as_str() {
        "left" => Some(Edge::Left),
        "right" => Some(Edge::Right),
        "top" => Some(Edge::Top),
        "bottom" => Some(Edge::Bottom),
        _ => None,
    }
}

pub(crate) fn opposite_edge(edge: Edge) -> Edge {
    match edge {
        Edge::Left => Edge::Right,
        Edge::Right => Edge::Left,
        Edge::Top => Edge::Bottom,
        Edge::Bottom => Edge::Top,
    }
}

/// Picks the best unused edge for a new extra panel, preferring the edge opposite `main_edge`.
pub(crate) fn next_free_edge(panels: &[Panel], main_edge: Edge) -> Option<Edge> {
    let order = [
        opposite_edge(main_edge),
        Edge::Right,
        Edge::Left,
        Edge::Top,
        Edge::Bottom,
    ];
    order.into_iter().find(|&e| e != main_edge && !panels.iter().any(|p| p.edge == e))
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Parses `topbar-panels.txt` (one `key=value ...` panel definition per non-comment line).
pub(crate) fn parse(text: &str) -> Vec<Panel> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        let mut edge = None;
        let mut enabled = true;
        let mut modules = PanelModules::companion();
        for tok in line.split_whitespace() {
            let Some((k, v)) = tok.split_once('=') else { continue };
            match k.to_ascii_lowercase().as_str() {
                "edge" => edge = parse_edge(v),
                "enabled" => if let Some(b) = parse_bool(v) { enabled = b; },
                "start" => if let Some(b) = parse_bool(v) { modules.start = b; },
                "pins" => if let Some(b) = parse_bool(v) { modules.pins = b; },
                "windows" => if let Some(b) = parse_bool(v) { modules.windows = b; },
                "search" => if let Some(b) = parse_bool(v) { modules.search = b; },
                "tray" => if let Some(b) = parse_bool(v) { modules.tray = b; },
                "clock" => if let Some(b) = parse_bool(v) { modules.clock = b; },
                "widgets" => if let Some(b) = parse_bool(v) { modules.widgets = b; },
                _ => {}
            }
        }
        if let Some(edge) = edge {
            if !out.iter().any(|p: &Panel| p.edge == edge) && out.len() < MAX_EXTRA_PANELS {
                out.push(Panel { enabled, edge, modules });
            }
        }
    }
    out
}

/// Formats panels back into the stable line-based `topbar-panels.txt` representation.
pub(crate) fn format(panels: &[Panel]) -> String {
    let mut s = String::new();
    for p in panels.iter().take(MAX_EXTRA_PANELS) {
        let b = |v: bool| u8::from(v);
        let m = p.modules;
        s.push_str(&format!(
            "edge={} enabled={} start={} pins={} windows={} search={} tray={} clock={} widgets={}\n",
            edge_key(p.edge), b(p.enabled), b(m.start), b(m.pins), b(m.windows), b(m.search), b(m.tray), b(m.clock), b(m.widgets),
        ));
    }
    s
}

/// Enabled panels whose edge does not collide with `main_edge`, deduplicated by edge.
pub(crate) fn active_for_main(panels: &[Panel], main_edge: Edge) -> Vec<Panel> {
    let mut out = Vec::new();
    for &p in panels {
        if p.enabled && p.edge != main_edge && !out.iter().any(|x: &Panel| x.edge == p.edge) {
            out.push(p);
        }
    }
    out
}

thread_local! {
    static CACHE: RefCell<Option<Vec<Panel>>> = const { RefCell::new(None) };
}

fn config_path() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("topbar-panels.txt")
}

/// Current configured panels (cached per thread; refreshed on save).
pub(crate) fn list() -> Vec<Panel> {
    CACHE.with_borrow_mut(|slot| {
        slot.get_or_insert_with(|| {
            std::fs::read_to_string(config_path()).map(|s| parse(&s)).unwrap_or_default()
        }).clone()
    })
}

/// Active extra panels that coexist with a main bar on `main_edge`.
pub(crate) fn active(main_edge: Edge) -> Vec<Panel> {
    active_for_main(&list(), main_edge)
}

/// Persists `panels` to `%APPDATA%\topbar-panels.txt` (removing the file when empty) and refreshes the cache.
pub(crate) fn save(panels: &[Panel]) {
    let trimmed: Vec<Panel> = panels.iter().copied().take(MAX_EXTRA_PANELS).collect();
    let path = config_path();
    if trimmed.is_empty() {
        let _ = std::fs::remove_file(path);
    } else {
        let _ = std::fs::write(path, format(&trimmed));
    }
    CACHE.set(Some(trimmed));
}

/// Clears all configured extra panels (used by settings reset).
pub(crate) fn clear() {
    save(&[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format_round_trip() {
        let input = "\
# simultaneous right sidebar with tray + clock + widgets
edge=right start=0 pins=0 windows=0 search=0 tray=1 clock=1 widgets=1
edge=top enabled=0 start=1 pins=1 windows=1 search=1 tray=0 clock=0 widgets=0
";
        let parsed = parse(input);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], Panel::new(Edge::Right));
        assert!(!parsed[1].enabled);
        assert!(parsed[1].modules.start && parsed[1].modules.windows && !parsed[1].modules.clock);
        assert_eq!(parse(&format(&parsed)), parsed);
    }

    #[test]
    fn parse_deduplicates_edges_and_caps_at_three() {
        let input = "edge=right\nedge=right start=1\nedge=top\nedge=bottom\nedge=left\n";
        let parsed = parse(input);
        assert_eq!(parsed.len(), MAX_EXTRA_PANELS);
        assert_eq!(parsed.iter().map(|p| p.edge).collect::<Vec<_>>(), [Edge::Right, Edge::Top, Edge::Bottom]);
    }

    #[test]
    fn active_for_main_skips_disabled_and_main_edge_collision() {
        let panels = vec![
            Panel::new(Edge::Left),
            Panel::new(Edge::Right),
            Panel { enabled: false, ..Panel::new(Edge::Top) },
        ];
        let active = active_for_main(&panels, Edge::Left);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].edge, Edge::Right);
    }

    #[test]
    fn next_free_edge_prefers_opposite_edge() {
        assert_eq!(next_free_edge(&[], Edge::Left), Some(Edge::Right));
        assert_eq!(next_free_edge(&[], Edge::Top), Some(Edge::Bottom));
        let full = vec![Panel::new(Edge::Right), Panel::new(Edge::Top), Panel::new(Edge::Bottom)];
        assert_eq!(next_free_edge(&full, Edge::Left), None);
    }
}
