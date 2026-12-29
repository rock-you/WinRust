//! Which names one request may show, decided once per folder: thousands of hits share their folders.
use super::*;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

const UNKNOWN: u8 = 0;
/// What is in there is shown.
const OPEN: u8 = 1;
/// Not below the folder asked for, but that one may be further down.
const OUTSIDE: u8 = 2;
/// The user's exclusions hide it with everything in it.
const HIDDEN: u8 = 3;

pub(crate) struct Folders<'a> {
    idx: &'a Index,
    drive: char,
    rules: &'a [Exclude],
    within: Vec<&'a str>,
    seen: Vec<AtomicU8>, // by record; the threads of a search share what they find
}

impl<'a> Folders<'a> {
    /// `folder`: a lowercase path with backslashes; only what lies below it is shown. "" = the whole drive.
    pub(crate) fn new(idx: &'a Index, drive: char, folder: &'a str, rules: &'a [Exclude]) -> Self {
        // without the drive: `C:\Users\Docs` -> ["users", "docs"]
        let within: Vec<&str> = folder.split('\\').skip(1).filter(|c| !c.is_empty()).collect();
        let slots = if rules.is_empty() && within.is_empty() { 0 } else { idx.ents.len() };
        Self { idx, drive, rules, within, seen: (0..slots).map(|_| AtomicU8::new(UNKNOWN)).collect() }
    }

    pub(crate) fn shows(&self, rec: u32) -> bool {
        self.seen.is_empty() || self.idx.get(rec).is_some_and(|(parent, name)| self.folder(parent) == OPEN && !self.hides(rec, name))
    }

    /// A rule that hides `rec` but not its folder ends at its name, which rarely fits: only then the path is looked at.
    fn hides(&self, rec: u32, name: &str) -> bool {
        self.rules.iter().any(|r| r.may_end_at(name)) && excluded(self.idx, self.drive, rec, self.rules)
    }

    fn folder(&self, rec: u32) -> u8 {
        let (mut unknown, mut at) = (Vec::new(), rec);
        let mut state = loop {
            let known = self.seen.get(at as usize).map_or(UNKNOWN, |s| s.load(Relaxed));
            if known != UNKNOWN { break known; }
            let top = if self.within.is_empty() { OPEN } else { OUTSIDE };
            // the root is no record
            let Some((parent, name)) = self.idx.get(at) else { break top };
            unknown.push((at, name));
            at = parent;
            if unknown.len() > 256 { return top; } // a cycle in a corrupt index
        };
        for (rec, name) in unknown.into_iter().rev() {
            if state != HIDDEN && self.hides(rec, name) {
                state = HIDDEN;
            } else if state == OUTSIDE && self.within.last().is_some_and(|w| same_name(name, w)) && below(self.idx, rec, &self.within) {
                state = OPEN;
            }
            if let Some(s) = self.seen.get(rec as usize) { s.store(state, Relaxed); }
        }
        state
    }
}

fn same_name(name: &str, lower: &str) -> bool {
    if name.is_ascii() { name.eq_ignore_ascii_case(lower) } else { name.to_lowercase() == lower }
}

/// Whether record `rec` is the folder with these lowercase names or lies below it; no path is built.
fn below(idx: &Index, rec: u32, folder: &[&str]) -> bool {
    let (mut names, mut at) = (Vec::with_capacity(16), rec);
    while let Some((parent, name)) = idx.get(at) {
        names.push(name);
        at = parent;
        if names.len() > 256 { return false; }
    }
    names.len() >= folder.len() && folder.iter().zip(names.iter().rev()).all(|(f, n)| same_name(n, f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_remembered_with_the_same_answer_as_every_path_checked() {
        let mut idx = Index::new();
        let names = ["Users", "me", "AppData", "Local", "Temp", "node_modules", "Ärger", "a.txt", "temp"];
        // every name in folders up to four deep, a file that names itself like a rule among them
        for rec in 1..2000u64 { idx.insert(rec, if rec < 10 { 0 } else { rec / 9 }, names[(rec % 9) as usize]); }
        idx.add_link(1900, 5, "node_modules");
        idx.add_link(1901, 3, "second.txt");
        idx.sort_links();
        for rules in ["", "node_modules", "local\\temp", "C:\\users\\me", "ärger\na.txt", "D:\\users", "C:", "appdata\nC:\\temp\\temp"] {
            let rules: Vec<Exclude> = parse_excludes(rules).into_iter().filter(|r| r.drive.is_none_or(|d| d == 'C')).collect();
            for folder in ["", "c:", "c:\\users", "c:\\users\\me\\", "c:\\ärger", "c:\\users\\users", "c:\\none"] {
                let folders = Folders::new(&idx, 'C', folder, &rules);
                let shown = idx.par_filter_map(|rec, _| folders.shows(rec).then_some(rec));
                let prefix = if folder.is_empty() { "c:\\".into() } else { format!("{}\\", folder.trim_end_matches('\\')) };
                let want = idx.par_filter_map(|rec, _| (full_path(&idx, 'C', rec).to_lowercase().starts_with(&prefix) && !excluded(&idx, 'C', rec, &rules)).then_some(rec));
                assert_eq!(shown, want, "{folder:?} {rules:?}");
            }
        }
    }

    #[test]
    fn a_folder_that_is_not_on_this_drive_has_no_files_here() {
        let mut idx = Index::new();
        idx.insert(1, 0, "src");
        idx.insert(2, 1, "a.txt");
        for (folder, want) in [("C:\\src", "\u{2}ok\nC:\\src\\a.txt"), ("c:/SRC/", "\u{2}ok\nC:\\src\\a.txt"), ("C:", "\u{2}ok\nC:\\src\\a.txt"), ("D:\\src", "\u{2}ok\n"), ("D:\\", "\u{2}ok\n"), ("src", "\u{2}ok\n"), ("", "\u{2}ok\n")] {
            assert_eq!(list_files(&idx, 'C', &format!("{folder}\u{2}txt"), &[]), want, "{folder:?}");
        }
    }

    #[test]
    fn a_circle_of_folders_ends() {
        let mut idx = Index::new();
        for (rec, parent) in [(1, 2), (2, 1), (3, 1)] { idx.insert(rec, parent, "loop"); }
        assert!(Folders::new(&idx, 'C', "", &parse_excludes("x")).shows(3));
        assert!(!Folders::new(&idx, 'C', "", &parse_excludes("loop")).shows(3));
        assert!(!Folders::new(&idx, 'C', "c:\\loop", &[]).shows(3));
    }
}
