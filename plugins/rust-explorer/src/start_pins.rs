//! WinRust Start pins shared with topbar: `%APPDATA%\topbar-start.txt`, one path per line; `[Group]` headers at
//! column 0 hold two-space indented members (the format topbar's `start_pins::PinLayout` parses). The bar reloads
//! this file every time its Start panel opens, so no IPC is needed after a change here.

use std::path::{Path, PathBuf};

fn pin_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("topbar-start.txt"))
}

fn same_path(a: &str, b: &str) -> bool {
    a.trim().replace('/', "\\").eq_ignore_ascii_case(&b.trim().replace('/', "\\"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    App(String),
    Group { name: String, apps: Vec<String> },
}

impl Item {
    fn contains_path(&self, path: &str) -> bool {
        match self {
            Self::App(p) => same_path(p, path),
            Self::Group { apps, .. } => apps.iter().any(|p| same_path(p, path)),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Pins {
    items: Vec<Item>,
}

impl Pins {
    fn parse(text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut items: Vec<Item> = Vec::new();
        let mut pending: Option<(String, Vec<String>)> = None;
        fn flush(items: &mut Vec<Item>, pending: &mut Option<(String, Vec<String>)>) {
            let Some((name, mut apps)) = pending.take() else { return };
            match apps.len() {
                0 => {}
                1 => items.push(Item::App(apps.remove(0))),
                _ => items.push(Item::Group { name, apps }),
            }
        }
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() { continue; }
            if !line.starts_with([' ', '\t']) {
                flush(&mut items, &mut pending);
                if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                    pending = Some((inner.to_string(), Vec::new()));
                } else if !items.iter().any(|i| i.contains_path(trimmed)) {
                    items.push(Item::App(trimmed.to_string()));
                }
            } else if let Some((_, apps)) = &mut pending {
                if !apps.iter().any(|p| same_path(p, trimmed)) {
                    apps.push(trimmed.to_string());
                }
            } else if !items.iter().any(|i| i.contains_path(trimmed)) {
                items.push(Item::App(trimmed.to_string()));
            }
        }
        flush(&mut items, &mut pending);
        Pins { items }
    }

    fn serialize(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        for item in &self.items {
            match item {
                Item::App(p) => lines.push(p.trim().to_string()),
                Item::Group { name, apps } => match apps.len() {
                    0 => {}
                    1 => lines.push(apps[0].trim().to_string()),
                    _ => {
                        lines.push(format!("[{}]", name.trim()));
                        for app in apps { lines.push(format!("  {}", app.trim())); }
                    }
                },
            }
        }
        lines.join("\n")
    }

    fn contains(&self, path: &str) -> bool {
        self.items.iter().any(|i| i.contains_path(path))
    }

    fn pin(&mut self, path: &str) {
        let path = path.trim();
        if !path.is_empty() && !self.contains(path) {
            self.items.push(Item::App(path.to_string()));
        }
    }

    fn unpin(&mut self, path: &str) -> bool {
        let mut removed = false;
        let mut i = 0;
        while i < self.items.len() {
            match &mut self.items[i] {
                Item::App(p) => {
                    if same_path(p, path) {
                        self.items.remove(i);
                        removed = true;
                        continue;
                    }
                }
                Item::Group { apps, .. } => {
                    let before = apps.len();
                    apps.retain(|p| !same_path(p, path));
                    if apps.len() != before { removed = true; }
                    match apps.len() {
                        0 => {
                            self.items.remove(i);
                            continue;
                        }
                        1 => {
                            let sole = apps.remove(0);
                            self.items[i] = Item::App(sole);
                        }
                        _ => {}
                    }
                }
            }
            i += 1;
        }
        removed
    }
}

fn load() -> Result<Pins, String> {
    let Some(file) = pin_file() else { return Err("APPDATA is not set".into()); };
    match std::fs::read_to_string(&file) {
        Ok(text) => Ok(Pins::parse(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Pins::default()),
        Err(e) => Err(e.to_string()),
    }
}

fn save(pins: &Pins) -> Result<(), String> {
    let Some(file) = pin_file() else { return Err("APPDATA is not set".into()); };
    winrust_common::style::write_atomic_bytes(&file, pins.serialize().as_bytes()).map_err(|e| e.to_string())
}

/// Whether `path` is one of WinRust's Start pins.
pub(crate) fn is_pinned(path: &Path) -> bool {
    let p = path.to_string_lossy();
    load().is_ok_and(|pins| pins.contains(&p))
}

/// Adds or removes `path` from WinRust's Start pins; returns whether it is pinned afterwards.
pub(crate) fn toggle(path: &Path) -> Result<bool, String> {
    let p = path.to_string_lossy();
    let mut pins = load()?;
    let pinned = if pins.contains(&p) {
        pins.unpin(&p);
        false
    } else {
        pins.pin(&p);
        true
    };
    save(&pins)?;
    Ok(pinned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_and_unpin_keep_groups_and_order() {
        let mut pins = Pins::parse("A.lnk\n[Dev]\n  B.lnk\n  C.lnk\nD.exe\n");
        assert!(pins.contains("b.lnk"));
        pins.pin(r"C:\work\new.lnk");
        assert!(pins.contains(r"c:/work/new.lnk"));
        assert_eq!(pins.serialize(), "A.lnk\n[Dev]\n  B.lnk\n  C.lnk\nD.exe\nC:\\work\\new.lnk");
        // one member left: the group becomes a top-level app; the removed member is gone
        assert!(pins.unpin("b.lnk"));
        assert_eq!(pins.serialize(), "A.lnk\nC.lnk\nD.exe\nC:\\work\\new.lnk");
        assert!(pins.unpin("c.lnk"));
        assert!(!pins.unpin("c.lnk"));
        assert_eq!(pins.serialize(), "A.lnk\nD.exe\nC:\\work\\new.lnk");
    }

    #[test]
    fn empty_group_and_bom_are_dropped() {
        let pins = Pins::parse("\u{feff}[Empty]\nA.lnk\n\n");
        assert_eq!(pins.serialize(), "A.lnk");
    }
}