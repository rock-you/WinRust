//! rust-explorer: what is remembered about each folder: its sort order, view and how often it is opened.
//! %APPDATA%\rust-explorer\folders.txt, one folder per line: `column ascending` (or `-`), view (`-`, `d` or `t<size>`),
//! score, day of the last visit and path, tab-separated. The old 4-column format (without the view) is still read.
//! A cache in memory avoids re-reading the whole file on every navigation; only a changed file stamp reloads it.

use std::{collections::HashMap, sync::{Mutex, MutexGuard, OnceLock, atomic::{AtomicBool, Ordering::{AcqRel, Release}}}, time::{Duration, SystemTime, UNIX_EPOCH}};

use super::*;

const LIMIT: usize = 400; // folders without a sort order or view of their own; the least used ones are forgotten
const VIEW_LIMIT: usize = 5000; // folders with a saved view: much larger, still bounded
const HALF_LIFE: f32 = 30.0; // days after which a visit counts half
const FLUSH_MS: u64 = 300; // visit-only changes are written after a short pause

#[derive(Clone, Debug, PartialEq)]
struct Folder { sort: Option<(usize, bool)>, view: Option<(bool, i32)>, score: f32, day: u32, path: String }

impl Folder {
    fn score_on(&self, today: u32) -> f32 { self.score * 0.5f32.powf(today.saturating_sub(self.day) as f32 / HALF_LIFE) }
}

fn parse_view(s: &str) -> Option<(bool, i32)> {
    if s == "d" { return Some((false, 0)); }
    let size: i32 = s.strip_prefix('t')?.parse().ok()?;
    THUMB_SIZES.contains(&size).then_some((true, size))
}

fn format_view(v: Option<(bool, i32)>) -> String {
    match v {
        None => "-".to_string(),
        Some((false, _)) => "d".to_string(),
        Some((true, size)) => format!("t{size}"),
    }
}

fn parse_line(l: &str) -> Option<Folder> {
    let mut f = l.splitn(5, '\t');
    let sort = parse_sort(f.next()?);
    let b = f.next()?;
    // The second column is the view in the 5-column format, or the score in the old 4-column one.
    let (view, score) = if b == "-" || b == "d" || b.starts_with('t') {
        (parse_view(b), f.next()?)
    } else {
        (None, b)
    };
    let score: f32 = score.parse().ok().filter(|s: &f32| s.is_finite() && *s >= 0.0)?;
    let day = f.next()?.parse().ok()?;
    let path = f.next()?.to_string();
    Some(Folder { sort, view, score, day, path })
}

fn parse(text: &str) -> Vec<Folder> { text.lines().filter_map(parse_line).collect() }

fn format(v: &[Folder]) -> String {
    v.iter().map(|f| {
        let sort = f.sort.map_or_else(|| "-".to_string(), |(c, a)| format!("{c} {}", a as u8));
        format!("{sort}\t{}\t{:.3}\t{}\t{}\n", format_view(f.view), f.score, f.day, f.path)
    }).collect()
}

fn norm(path: &str) -> String {
    path.trim_end_matches(['\\', '/']).chars().map(|c| if c.is_ascii_uppercase() { c.to_ascii_lowercase() } else { c }).collect()
}

#[cfg(test)]
fn find<'a>(v: &'a [Folder], path: &str) -> Option<&'a Folder> { v.iter().find(|f| same_path(&f.path, path)) }

#[cfg(test)]
fn entry<'a>(v: &'a mut Vec<Folder>, path: &str, today: u32) -> &'a mut Folder {
    let i = v.iter().position(|f| same_path(&f.path, path)).unwrap_or_else(|| {
        v.push(Folder { sort: None, view: None, score: 0.0, day: today, path: path.to_string() });
        v.len() - 1
    });
    &mut v[i]
}

fn prune(v: &mut Vec<Folder>, keep: &str, today: u32) {
    while v.iter().filter(|f| f.sort.is_none() && f.view.is_none()).count() > LIMIT {
        let least = v.iter().enumerate().filter(|(_, f)| f.sort.is_none() && f.view.is_none() && !same_path(&f.path, keep))
            .min_by(|a, b| a.1.score_on(today).total_cmp(&b.1.score_on(today))).map(|(i, _)| i);
        let Some(i) = least else { break };
        v.remove(i);
    }
    while v.iter().filter(|f| f.view.is_some()).count() > VIEW_LIMIT {
        let least = v.iter().enumerate().filter(|(_, f)| f.view.is_some() && !same_path(&f.path, keep))
            .min_by(|a, b| a.1.score_on(today).total_cmp(&b.1.score_on(today))).map(|(i, _)| i);
        let Some(i) = least else { break };
        v.remove(i);
    }
}

/// One point per visit, halved every month: the least used folders are forgotten first.
#[cfg(test)]
fn visit(v: &mut Vec<Folder>, path: &str, today: u32) {
    let f = entry(v, path, today);
    (f.score, f.day) = (f.score_on(today) + 1.0, today);
    prune(v, path, today);
}

fn file() -> PathBuf { place_file().with_file_name("folders.txt") }

fn today() -> u32 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| (d.as_secs() / 86_400) as u32) }

struct Cache {
    v: Vec<Folder>,
    index: HashMap<String, usize>, // normalized path -> position in v
    stamp: Option<(u64, u64)>,     // (len, mtime) of folders.txt at the last read/write
    dirty: bool,                   // visits not yet written back
}

static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
static FLUSHING: AtomicBool = AtomicBool::new(false);
static LAST_CHANGED: Mutex<Option<String>> = Mutex::new(None);

fn cache() -> &'static Mutex<Cache> {
    CACHE.get_or_init(|| Mutex::new(Cache { v: Vec::new(), index: HashMap::new(), stamp: None, dirty: false }))
}

fn reindex(c: &mut Cache) { c.index = c.v.iter().enumerate().map(|(i, f)| (norm(&f.path), i)).collect(); }

fn stamp(f: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(f).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos() as u64))
}

/// None = the file is there but cannot be read now: it must not be replaced by an empty one.
fn read() -> Option<Vec<Folder>> {
    match fs::read(file()) {
        Ok(b) => Some(parse(&String::from_utf8_lossy(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

fn write(v: &[Folder]) -> std::io::Result<()> {
    let f = file();
    let tmp = f.with_file_name(format!("folders.{}.tmp", std::process::id()));
    fs::create_dir_all(f.parent().unwrap_or(&f))?;
    fs::write(&tmp, format(v)).and_then(|_| fs::rename(&tmp, &f))
        .inspect_err(|_| { let _ = fs::remove_file(&tmp); })
}

/// Locks the cache and reloads it from disk only when the file's stamp changed.
fn synced() -> MutexGuard<'static, Cache> {
    let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
    let s = stamp(&file());
    if c.stamp != s {
        if let Some(v) = read() {
            c.v = v;
            reindex(&mut c);
            c.stamp = s;
            c.dirty = false;
        }
    }
    c
}

fn flush_dirty() {
    let mut c = synced();
    if !c.dirty { return; }
    prune(&mut c.v, &cur_dir().to_string_lossy(), today());
    reindex(&mut c);
    if write(&c.v).is_ok() {
        c.stamp = stamp(&file());
        c.dirty = false;
    }
}

fn schedule_flush() {
    if FLUSHING.swap(true, AcqRel) { return; }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(FLUSH_MS));
        FLUSHING.store(false, Release);
        flush_dirty();
    });
}

/// Re-reads the file before each change: other windows write it too.
fn edit_entry(from: HWND, dir: &Path, today: u32, edit: impl FnOnce(&mut Folder)) {
    let mut c = synced();
    let key = norm(&dir.to_string_lossy());
    let i = match c.index.get(&key) {
        Some(&i) => i,
        None => {
            c.v.push(Folder { sort: None, view: None, score: 0.0, day: today, path: dir.to_string_lossy().into_owned() });
            let i = c.v.len() - 1;
            c.index.insert(key.clone(), i);
            i
        }
    };
    edit(&mut c.v[i]);
    (c.v[i].score, c.v[i].day) = (c.v[i].score_on(today) + 1.0, today);
    prune(&mut c.v, &dir.to_string_lossy(), today);
    reindex(&mut c);
    if write(&c.v).is_ok() {
        c.stamp = stamp(&file());
        c.dirty = false;
    } else {
        c.dirty = true;
    }
    *LAST_CHANGED.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
    drop(c);
    broadcast(from);
}

pub(super) fn changed_msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(crate::w("WinRustFoldersChanged").as_ptr()) })
}

fn broadcast(from: HWND) {
    let m = changed_msg();
    if m != 0 { unsafe { PostMessageW(HWND_BROADCAST, m, from as usize, 0); } }
}

pub(super) fn changed_path_is(dir: &Path) -> bool {
    let p = LAST_CHANGED.lock().unwrap_or_else(|e| e.into_inner());
    p.as_deref().is_some_and(|s| same_path(s, &dir.to_string_lossy()))
}

/// The view for folders with no entry of their own: the global value before the per-folder migration.
pub(super) fn default_view() -> (bool, i32) {
    static DEFAULT: OnceLock<(bool, i32)> = OnceLock::new();
    *DEFAULT.get_or_init(|| (thumbs_marker().exists(), saved_thumb_size()))
}

/// The order and view `dir` is shown in, in one cache lookup.
/// Sort defaults to Downloads newest first and the rest by name; view defaults to `default_view()`.
pub(super) fn for_dir(dir: &Path) -> ((usize, bool), (bool, i32)) {
    let default_sort = if is_downloads(dir) { (1, false) } else { (0, true) };
    let c = synced();
    match c.index.get(&norm(&dir.to_string_lossy())) {
        Some(&i) => {
            let f = &c.v[i];
            (f.sort.unwrap_or(default_sort), f.view.unwrap_or_else(default_view))
        }
        None => (default_sort, default_view()),
    }
}

/// The user picked the order shown now for `dir`.
pub(super) fn remember_sort(from: HWND, dir: &Path) {
    if ui::recent() { return; } // the order of the recent files, not of the folder behind them
    let sort = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
    edit_entry(from, dir, today(), |f| f.sort = Some(sort));
}

/// The user picked the view `(thumbs, logical size)` shown now for `dir`.
pub(super) fn remember_view(from: HWND, dir: &Path, view: (bool, i32)) {
    edit_entry(from, dir, today(), |f| f.view = Some(view));
}

/// `dir` was opened: score it in memory and write back after a pause.
pub(super) fn visited(dir: &Path) {
    if this_pc(dir) { return; }
    let mut c = synced();
    let key = norm(&dir.to_string_lossy());
    let i = match c.index.get(&key) {
        Some(&i) => i,
        None => {
            c.v.push(Folder { sort: None, view: None, score: 0.0, day: today(), path: dir.to_string_lossy().into_owned() });
            let i = c.v.len() - 1;
            c.index.insert(key, i);
            i
        }
    };
    let day = today();
    (c.v[i].score, c.v[i].day) = (c.v[i].score_on(day) + 1.0, day);
    c.dirty = true;
    drop(c);
    schedule_flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_keeps_sort_view_and_visits() {
        let mut v = Vec::new();
        visit(&mut v, r"C:\Users\me\Downloads", 100);
        entry(&mut v, r"c:\users\me\downloads\", 100).sort = Some((1, false));
        entry(&mut v, r"c:\users\me\downloads\", 100).view = Some((true, 96));
        visit(&mut v, r"D:\a b", 100);
        assert_eq!(v.len(), 2, "one entry whatever the case and the last backslash");
        assert_eq!(format(&v), "1 0\tt96\t1.000\t100\tC:\\Users\\me\\Downloads\n-\t-\t1.000\t100\tD:\\a b\n");
        assert_eq!(parse(&format(&v)), v);
        assert_eq!(parse("junk\n9 1\tx\tx\t1\tC:\\\n-\t-\tNaN\t1\tC:\\\n-\t-\t1\t2\n"), []);
    }

    #[test]
    fn old_four_column_rows_are_read_without_a_view() {
        let v = parse("1 0\t1.000\t100\tC:\\Users\\me\\Downloads\n");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].sort, Some((1, false)));
        assert_eq!(v[0].view, None);
        assert_eq!(v[0].score, 1.0);
        assert_eq!(v[0].path, r"C:\Users\me\Downloads");
    }

    #[test]
    fn view_field_accepts_details_and_known_sizes_only() {
        assert_eq!(parse_view("d"), Some((false, 0)));
        assert_eq!(parse_view("t256"), Some((true, 256)));
        assert_eq!(parse_view("t16"), Some((true, viewmode::SMALL)));
        assert_eq!(parse_view("t999"), None);
        assert_eq!(parse_view("-"), None);
        assert_eq!(format_view(Some((false, 96))), "d");
        assert_eq!(format_view(Some((true, 96))), "t96");
    }

    #[test]
    fn normalized_keys_match_same_path() {
        assert_eq!(norm(r"C:\Users\Me\Downloads\"), norm(r"c:\users\me\downloads"));
        assert_eq!(norm(r"\\Server\Share\Dir"), norm(r"\\server\share\dir\"));
    }

    #[test]
    fn old_visits_count_less() {
        let mut v = Vec::new();
        for _ in 0..4 { visit(&mut v, "old", 0); }
        for _ in 0..3 { visit(&mut v, "new", 60); }
        assert_eq!(find(&v, "old").unwrap().score_on(60), 1.0);
        assert_eq!(find(&v, "new").unwrap().score_on(60), 3.0);
    }

    #[test]
    fn rarely_used_folders_are_forgotten_but_not_a_picked_sort_or_view() {
        let mut v = Vec::new();
        visit(&mut v, "sorted", 0);
        entry(&mut v, "sorted", 0).sort = Some((3, false));
        visit(&mut v, "viewed", 0);
        entry(&mut v, "viewed", 0).view = Some((true, 96));
        for _ in 0..2 { visit(&mut v, "often", 0); }
        for i in 0..LIMIT + 5 { visit(&mut v, &i.to_string(), 0); }
        assert_eq!(v.len(), LIMIT + 2);
        assert!(find(&v, "sorted").is_some() && find(&v, "viewed").is_some() && find(&v, "often").is_some() && find(&v, "0").is_none());
        assert!(find(&v, &(LIMIT + 4).to_string()).is_some(), "the folder just opened stays");
    }
}
