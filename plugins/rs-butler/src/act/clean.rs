//! What the butler may delete by itself: files in the user's %TEMP% that nothing has written or created for a week (what
//! Windows' Storage Sense does by default). Links are never followed; a file in use stays (Windows refuses to delete it); a run
//! stops at its budget. Started elevated, `clean` runs the disk cleaner (rs-du) instead, whose green items are the same idea
//! with the system's own folders added, and whose quarantine keeps what it moves instead of deleting.
use super::run;
use crate::{rules::Scope, sample::volumes};
use std::{
    fs::{self, Metadata},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub const DEFAULT_DAYS: u64 = 7;
pub const MAX_FILES: usize = 5_000;
pub const MAX_MB: u64 = 2_048;
const MAX_DEPTH: usize = 32;

/// Neither written nor created within `min`; an unknown time means not ripe (an installer that extracts files with old
/// stamps is writing right now: the creation time is what protects its files).
pub fn ripe(modified_age: Option<Duration>, created_age: Option<Duration>, min: Duration) -> bool {
    matches!((modified_age, created_age), (Some(m), Some(c)) if m >= min && c >= min)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub tool: &'static str,
    pub ok: bool,
    pub files: usize,
    pub freed_mb: u64,
    pub line: String,
}

#[derive(Clone)]
pub struct TempCleaner {
    pub root: PathBuf,
    pub min_age: Duration,
    pub max_files: usize,
    pub max_mb: u64,
}

impl TempCleaner {
    /// The user's %TEMP%, when it is a folder of its own: no drive root, no profile, nothing shallower than a user's own
    /// subfolder (a `TEMP=C:\` from a broken environment must not turn the butler loose on a drive).
    pub fn user(min_age: Duration) -> Option<Self> {
        let root = PathBuf::from(std::env::var_os("TEMP")?);
        let depth = root.components().filter(|c| !matches!(c, std::path::Component::Prefix(_) | std::path::Component::RootDir)).count();
        (depth >= 3 && root.is_dir() && !is_link(&root)).then_some(Self { root, min_age, max_files: MAX_FILES, max_mb: MAX_MB })
    }

    /// The files that would go, and their bytes.
    pub fn plan(&self) -> Vec<(PathBuf, u64)> {
        self.plan_with(&|m| age(m.modified()).zip(age(m.created())).is_some_and(|(w, c)| ripe(Some(w), Some(c), self.min_age)))
    }

    pub fn plan_with(&self, ripe: &impl Fn(&Metadata) -> bool) -> Vec<(PathBuf, u64)> {
        let mut out = Vec::new();
        walk(&self.root, ripe, self.max_files, self.max_mb << 20, &mut out, 0);
        out
    }

    /// Deletes the planned files; one in use is left alone and counted.
    pub fn apply(&self, files: &[(PathBuf, u64)]) -> Outcome {
        let mut o = Outcome { tool: "temp", ok: true, files: 0, freed_mb: 0, line: String::new() };
        let mut failed = 0usize;
        for (p, len) in files {
            match fs::remove_file(p) {
                Ok(()) => {
                    o.files += 1;
                    o.freed_mb += len >> 20;
                }
                Err(_) => failed += 1, // in use, or gone: not ours to force
            }
        }
        if failed > 0 {
            o.line = format!("{failed} in use or not deletable, left alone");
        }
        o
    }
}

fn age(t: std::io::Result<SystemTime>) -> Option<Duration> {
    t.ok().and_then(|t| t.elapsed().ok())
}

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// Files under `dir`, never through a link, within `max_files` files and `max_bytes` bytes in all.
fn walk(dir: &Path, ripe: &impl Fn(&Metadata) -> bool, max_files: usize, max_bytes: u64, out: &mut Vec<(PathBuf, u64)>, depth: usize) {
    // The byte budget is checked after a file, never before the first: a budget of zero still takes one file.
    let full = |out: &[(PathBuf, u64)]| out.len() >= max_files || out.iter().map(|f| f.1).sum::<u64>() >= max_bytes;
    if depth > MAX_DEPTH || out.len() >= max_files {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_symlink() {
            continue; // a junction or a link to somewhere else is not ours to follow
        }
        let p = e.path();
        if kind.is_dir() {
            walk(&p, ripe, max_files, max_bytes, out, depth + 1);
        } else if kind.is_file() {
            let Ok(m) = e.metadata() else { continue };
            if ripe(&m) {
                out.push((p, m.len()));
                if full(out) {
                    return;
                }
            }
        }
    }
}

/// Where the disk cleaner lives (`rtaskmgr` and `topbar` both ship it there).
pub fn cleaner() -> Option<PathBuf> {
    let exe = PathBuf::from(winrust_common::launch::program_files_dir()).join(r"rtaskmgr\rs-du.exe");
    exe.is_file().then_some(exe)
}

fn last(text: &str, n: usize) -> String {
    text.chars().rev().take(n).collect::<Vec<_>>().into_iter().rev().collect()
}

fn free_mb(d: char) -> u64 {
    volumes().get(&d).map_or(0, |v| v.free >> 20)
}

/// rs-du's green items (`Safe`) or its green and yellow ones (`More`) on a drive. Needs administrator rights: without them
/// rs-du cannot read the MFT and exits at once, which `ok` reports.
pub fn rs_du(exe: &Path, drive: Option<char>, scope: Scope) -> Outcome {
    let mut args: Vec<String> = Vec::new();
    if let Some(d) = drive {
        args.push(format!("{d}:"));
    }
    args.extend(["--clean".into(), "--apply".into()]);
    if scope == Scope::Safe {
        args.push("--safe".into());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let before = drive.map(free_mb);
    match run::wait(exe, &refs, Duration::from_secs(600)) {
        Ok(r) => Outcome {
            tool: "rs-du",
            ok: r.ok,
            files: 0,
            freed_mb: before.map_or(0, |b| free_mb(drive.unwrap_or('C')).saturating_sub(b)),
            line: last(&r.out, 400),
        },
        Err(e) => Outcome { tool: "rs-du", ok: false, files: 0, freed_mb: 0, line: e },
    }
}

/// What the cleaner quarantined thirty days ago goes for good (`--purge-old`).
pub fn purge_old(exe: &Path) -> Outcome {
    match run::wait(exe, &["--purge-old"], Duration::from_secs(120)) {
        Ok(r) => Outcome { tool: "rs-du purge", ok: r.ok, files: 0, freed_mb: 0, line: last(&r.out, 400) },
        Err(e) => Outcome { tool: "rs-du purge", ok: false, files: 0, freed_mb: 0, line: e },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("rs-butler-clean-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("sub/deep")).unwrap();
        p
    }

    fn names(plan: &[(PathBuf, u64)]) -> Vec<String> {
        let mut v: Vec<String> = plan.iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn ripe_means_both_times_old() {
        let d = Duration::from_secs(100);
        assert!(ripe(Some(d), Some(d), d));
        assert!(!ripe(Some(d), Some(Duration::from_secs(99)), d), "created a moment ago: an installer may be writing it");
        assert!(!ripe(Some(Duration::from_secs(99)), Some(d), d));
        assert!(!ripe(None, Some(d), d));
        assert!(!ripe(Some(d), None, d));
    }

    #[test]
    fn the_plan_walks_the_tree_and_stops_at_the_budget() {
        let root = temp("plan");
        for (rel, len) in [("a.tmp", 10), ("sub/b.tmp", 20), ("sub/deep/c.tmp", 30)] {
            fs::write(root.join(rel), vec![0u8; len as usize]).unwrap();
        }
        fs::write(root.join("new.tmp"), b"x").unwrap();
        let all = TempCleaner { root: root.clone(), min_age: Duration::from_secs(7 * 86_400), max_files: 100, max_mb: 100 };
        assert_eq!(names(&all.plan_with(&|_: &Metadata| true)), ["a.tmp", "b.tmp", "c.tmp", "new.tmp"].map(String::from));
        assert!(all.plan().is_empty(), "nothing there is a week old");
        assert_eq!(TempCleaner { min_age: Duration::ZERO, ..all.clone() }.plan().len(), 4, "no minimum: everything goes");
        assert_eq!(TempCleaner { max_files: 2, ..all.clone() }.plan_with(&|_: &Metadata| true).len(), 2);
        assert_eq!(TempCleaner { max_mb: 0, ..all.clone() }.plan_with(&|_: &Metadata| true).len(), 1, "the byte budget is checked after a file");
        assert!(TempCleaner { max_files: 0, ..all }.plan_with(&|_: &Metadata| true).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn applying_deletes_the_planned_files_and_leaves_the_rest() {
        let root = temp("apply");
        fs::write(root.join("a.tmp"), vec![0u8; 2 << 20]).unwrap();
        fs::write(root.join("keep.tmp"), b"k").unwrap();
        let c = TempCleaner { root: root.clone(), min_age: Duration::ZERO, max_files: 100, max_mb: 100 };
        let o = c.apply(&c.plan_with(&|m| m.len() > 100));
        assert_eq!((o.ok, o.files, o.freed_mb), (true, 1, 2));
        assert!(!root.join("a.tmp").exists() && root.join("keep.tmp").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_users_temp_is_a_folder_of_their_own() {
        match std::env::var_os("TEMP") {
            Some(t) if Path::new(&t).is_dir() => {
                let c = TempCleaner::user(Duration::from_secs(7 * 86_400)).expect("a normal %TEMP% is accepted");
                assert_eq!(c.root, PathBuf::from(t));
                assert_eq!((c.max_files, c.max_mb), (MAX_FILES, MAX_MB));
            }
            _ => {}
        }
        let pf = winrust_common::launch::program_files_dir();
        assert_eq!(cleaner().is_some(), !pf.is_empty() && PathBuf::from(&pf).join("rtaskmgr").join("rs-du.exe").is_file());
    }
}
