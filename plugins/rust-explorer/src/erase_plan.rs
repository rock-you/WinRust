//! The plan for a parallel permanent delete. Selected top-level items become disjoint units (an item inside
//! another selection is covered by the outer one), each unit's contents are ordered children before parents
//! (a directory comes down in one pass), and workers take whole units, so two threads never share an
//! ancestor chain and cannot race a parent against its own child.
#![allow(dead_code)]
use std::{fs, os::windows::fs::MetadataExt, path::{Path, PathBuf}};

pub const MAX_WORKERS: usize = 8;
const REPARSE: u32 = 0x400; // FILE_ATTRIBUTE_REPARSE_POINT: a junction is deleted as a link, never followed

/// One deletion unit: `order` lists every path to remove, children before their parents, the root last.
pub struct Unit { pub root: PathBuf, pub order: Vec<PathBuf> }

/// Is every path a plain local one (`C:\...`)? Those are ours to erase in parallel; a phone, the Recycle
/// Bin, a share or a path inside a .zip still goes through the shell.
pub fn all_local(paths: &[PathBuf]) -> bool {
    paths.iter().all(|p| {
        let s = p.to_string_lossy();
        let b = s.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    })
}

/// Overlapping selections collapse into the outer one (`A` and `A\sub` delete as one `A`); the remaining
/// roots walk bottom-up.
pub fn build(paths: &[PathBuf]) -> Vec<Unit> {
    let mut sorted: Vec<&PathBuf> = paths.iter().collect();
    sorted.sort_by(|a, b| a.as_path().cmp(b.as_path()));
    sorted.dedup();
    let mut roots: Vec<&PathBuf> = Vec::with_capacity(sorted.len());
    for p in sorted {
        if roots.last().is_some_and(|o| p.starts_with(o)) {
            continue;
        }
        roots.push(p);
    }
    roots.into_iter().map(|r| {
        let mut order = vec![];
        bottom_up(r, &mut order);
        Unit { root: r.clone(), order }
    }).collect()
}

/// Everything under `p`, then `p` itself. A junction's contents are somebody else's — the link is the file.
fn bottom_up(p: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            let c = e.path();
            let m = e.metadata().ok();
            let dir = m.as_ref().is_some_and(|m| m.is_dir()) && !m.as_ref().is_some_and(|m| m.file_attributes() & REPARSE != 0);
            if dir { bottom_up(&c, out); } else { out.push(c); }
        }
    }
    out.push(p.to_path_buf());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    fn tree_no() -> usize { TEST_NO.fetch_add(1, Relaxed) }
    static TEST_NO: AtomicUsize = AtomicUsize::new(0);

    /// A real little tree, because the ordering must survive read_dir's arbitrary order:
    /// root/a.txt, root/sub/b.txt, root/sub/deep/c.txt
    fn tree() -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("rx-erase-{}-{}", std::process::id(), tree_no()));
        let root = base.join("root");
        let sub = root.join("sub");
        let deep = sub.join("deep");
        let _ = fs::create_dir_all(&deep);
        fs::write(root.join("a.txt"), "1").unwrap();
        fs::write(sub.join("b.txt"), "2").unwrap();
        fs::write(deep.join("c.txt"), "3").unwrap();
        (root, sub, deep, base)
    }

    fn names(p: &Path) -> String { p.file_name().unwrap().to_string_lossy().into_owned() }

    #[test]
    fn children_come_before_parents_and_the_root_is_last() {
        let (root, sub, deep, base) = tree();
        let units = build(std::slice::from_ref(&root));
        assert_eq!(units.len(), 1);
        let o = &units[0].order;
        let pos = |p: &Path| o.iter().position(|x| x == p).unwrap();
        assert!(pos(&deep.join("c.txt")) < pos(&deep));
        assert!(pos(&sub.join("b.txt")) < pos(&sub));
        assert!(pos(&root.join("a.txt")) < pos(&root));
        assert_eq!(o.last().map(|p| names(p)).as_deref(), Some("root"));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn an_item_inside_another_selection_is_covered_by_the_outer_one() {
        let (root, sub, _deep, base) = tree();
        let units = build(&[root.clone(), sub.clone()]);
        assert_eq!(units.len(), 1); // sub vanished: deleting root removes it anyway
        let units = build(&[root.clone(), root.clone()]);
        assert_eq!(units.len(), 1); // the same folder twice is one unit
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn separate_roots_stay_separate_disjoint_units() {
        let (root, _sub, _deep, base) = tree();
        let other = base.join("other");
        fs::create_dir_all(&other).unwrap();
        let units = build(&[root.clone(), other.clone()]);
        assert_eq!(units.len(), 2);
        for (i, u) in units.iter().enumerate() {
            for (j, o) in units.iter().enumerate() {
                if i != j {
                    // nobody deletes into a neighbour's tree
                    assert!(u.order.iter().all(|p| !p.starts_with(&o.root)), "unit {i} reaches into unit {j}");
                }
            }
        }
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn all_local_takes_drive_paths_only() {
        let ok = [PathBuf::from(r"C:\a\b.txt"), PathBuf::from(r"d:\x"), PathBuf::from("Z:/y")];
        assert!(all_local(&ok));
        let no = [PathBuf::from(r"\\srv\share\f"), PathBuf::from(r"Portable devices\Phone"), PathBuf::from(r"::{645FF040-5081-101B-9F08-00AA002F954E}"), PathBuf::from("relative.txt")];
        assert!(!all_local(&no));
    }
}
