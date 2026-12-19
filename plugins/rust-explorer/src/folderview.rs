//! Per-folder sort memory (Arke's folder memory, the sort half): a folder remembers how it was sorted; an
//! unset folder inherits from the nearest configured ancestor; with no ancestor anywhere the global sort.txt
//! stays in charge. One line per folder in %APPDATA%\rust-explorer\folder-views.txt — `col asc <path>`,
//! newest last, capped, paths matched case-insensitively like the file system does.
#![allow(dead_code)]
use std::{fs, path::{Path, PathBuf}};

pub const CAP: usize = 500;
const SEP: char = '\u{1f}'; // paths can legally hold a tab; a unit separator they cannot realistically hold

/// The remembered sort of one folder: a column of `sort_rows` and its direction.
pub struct View { pub col: usize, pub asc: bool }

/// The store, created on demand.
pub fn file() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\folder-views.txt")
}

fn parse_line(line: &str) -> Option<(PathBuf, View)> {
    let mut it = line.splitn(3, SEP);
    let col = it.next()?.parse().ok()?;
    let asc = it.next()?.parse::<u8>().ok()? != 0; // stored as 1 / 0
    let path = it.next()?;
    (!path.is_empty()).then(|| (PathBuf::from(path), View { col, asc }))
}

/// Every entry, oldest first (a later line wins a case-insensitive tie).
fn read_all(f: &Path) -> Vec<(PathBuf, View)> {
    fs::read_to_string(f).unwrap_or_default().lines().filter_map(parse_line).collect()
}

/// The same path by Windows rules: case-insensitive comparison of the whole text.
fn same(a: &Path, b: &Path) -> bool { a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()) }

/// Remembers `dir`'s sort. The entry moves to the end (newest); past the cap the oldest go.
pub fn record(f: &Path, dir: &Path, v: View) {
    let mut all: Vec<(PathBuf, View)> = read_all(f).into_iter().filter(|(p, _)| !same(p, dir)).collect();
    all.push((dir.to_path_buf(), v));
    if all.len() > CAP {
        all.drain(..all.len() - CAP);
    }
    let body: String = all.iter().map(|(p, v)| format!("{}{}{}{}{}{}", v.col, SEP, v.asc as u8, SEP, p.to_string_lossy(), '\n')).collect();
    if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
    let _ = fs::write(f, body);
}

/// The nearest configured ancestor (the folder itself included): walking up the components until something
/// has an entry. None = nothing up there: the caller falls back to the global sort.
pub fn inherited(f: &Path, dir: &Path) -> Option<View> {
    let all = read_all(f);
    let mut cur = Some(dir.to_path_buf());
    while let Some(p) = cur {
        if let Some((_, v)) = all.iter().rev().find(|(q, _)| same(q, &p)) {
            return Some(View { col: v.col, asc: v.asc });
        }
        cur = p.parent().map(Path::to_path_buf);
    }
    None
}

/// The lookup the listing uses: the folder's remembered sort, or none for the global default.
pub fn for_dir(dir: &Path) -> Option<View> { inherited(&file(), dir) }

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf { std::env::temp_dir().join(format!("rx-folderview-{tag}-{}", std::process::id())) }

    #[test]
    fn record_upserts_and_the_last_line_wins() {
        let f = tmp("upsert");
        let d = Path::new(r"C:\Users\me\Docs");
        record(&f, d, View { col: 1, asc: true });
        record(&f, d, View { col: 3, asc: false });
        let all = read_all(&f);
        assert_eq!(all.len(), 1); // the old entry was replaced, not appended
        let v = inherited(&f, d).unwrap();
        assert_eq!((v.col, v.asc), (3, false));
        let _ = fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn paths_match_case_insensitively_like_the_file_system() {
        let f = tmp("case");
        record(&f, Path::new(r"C:\Users\me\Docs"), View { col: 2, asc: false });
        let v = inherited(&f, Path::new(r"c:\USERS\ME\docs")).unwrap();
        assert_eq!((v.col, v.asc), (2, false));
        let _ = fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn unset_folders_inherit_from_the_nearest_configured_ancestor() {
        let f = tmp("inherit");
        record(&f, Path::new(r"C:\Users\me\Docs"), View { col: 1, asc: false });
        // a subfolder with nothing of its own takes the parent's sort
        let v = inherited(&f, Path::new(r"C:\Users\me\Docs\Projects\wx")).unwrap();
        assert_eq!((v.col, v.asc), (1, false));
        // a sibling branch of the tree finds nothing (Users was never configured)
        assert!(inherited(&f, Path::new(r"C:\Users\other")).is_none());
        assert!(inherited(&f, Path::new(r"C:\")).is_none());
        let _ = fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn the_store_is_capped_and_keeps_the_newest() {
        let f = tmp("cap");
        for i in 0..(CAP + 40) {
            record(&f, Path::new(format!(r"C:\d{i}").as_str()), View { col: i % 4, asc: true });
        }
        assert_eq!(read_all(&f).len(), CAP);
        assert!(inherited(&f, Path::new(r"C:\d0")).is_none()); // the oldest went
        assert!(inherited(&f, Path::new(format!(r"C:\d{}", CAP + 39).as_str())).is_some()); // the newest stayed
        let _ = fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn junk_lines_are_skipped() {
        let f = tmp("junk");
        let _ = fs::create_dir_all(f.parent().unwrap());
        fs::write(&f, format!("not-a-line\n1{}1{}C:\\ok\n", SEP, SEP)).unwrap();
        let v = inherited(&f, Path::new(r"C:\ok")).unwrap();
        assert_eq!((v.col, v.asc), (1, true));
        let _ = fs::remove_dir_all(f.parent().unwrap());
    }
}
