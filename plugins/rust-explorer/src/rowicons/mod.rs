//! rust-explorer: the icons of the file list. Both per-file disk icons (programs, shortcuts, customized folders)
//! and unseen file-extension type icons are read on background threads and delivered through a coalesced inbox
//! drained in short UI slices with single-pass batch application (#3040).

mod queue;

use super::*;
use queue::{Ask, Found, FoundRow, WorkQueue, clear_wake_posted, enqueue_found, finish_slice, pop_found};
pub(crate) use queue::{clear_inbox, has_pending};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use wm::{MAX_TRACKED_WAITERS, TakenWaiters, WaiterMap};

pub(super) const WM_ICON: u32 = WM_APP + 15; // worker -> window: coalesced wakeup for ICON_INBOX
pub(crate) const DRAIN_TIMER: usize = 21;
/// `Row.icon` of a row whose icon the worker is reading (-1 = nobody asked yet).
pub(super) const ICON_ASKED: i32 = -2;
const READERS: usize = 3;
const MAX_PER_SLICE: usize = 64;
const SLICE_BUDGET: Duration = Duration::from_millis(6);

/// Refreshes invalidate both extension and per-file icons, even when a failed read leaves the listing era unchanged.
static TYPE_GEN: AtomicU32 = AtomicU32::new(0);
fn type_gen() -> u32 { TYPE_GEN.load(Relaxed) }

thread_local! {
    static BY_TYPE: RefCell<HashMap<String, i32>> = RefCell::new(HashMap::new()); // ".txt" -> icon, "\\" -> folder, "" -> plain file
    static TYPE_ASKED: RefCell<HashSet<String>> = RefCell::new(HashSet::new()); // extensions already queued on workers
    /// Deduplicated visible rows waiting for an unresolved extension (shared bounded WaiterMap).
    static TYPE_WAITERS: RefCell<WaiterMap<String>> = RefCell::new(WaiterMap::default());
    static BEFORE: RefCell<HashMap<String, i32>> = RefCell::new(HashMap::new()); // the folder's icons before a reload, by row name
}

pub(crate) fn clear_waiters() { TYPE_WAITERS.with_borrow_mut(WaiterMap::clear); }

/// The part of a file name its type icon depends on, as the shell sees it: ".gitignore" is all extension.
fn suffix(name: &str) -> String {
    let file = name.rsplit('\\').next().unwrap_or(name);
    file.rfind('.').map_or_else(String::new, |i| file[i..].to_lowercase())
}

/// Whether the icon may differ from the general one of its type, so that the disk has to be asked.
fn needs_disk(name: &str, is_dir: bool) -> bool {
    if is_dir { return true; }
    let file = name.rsplit('\\').next().unwrap_or(name);
    let Some(dot) = file.rfind('.') else { return false };
    navigate::own_icon_type(&file[dot + 1..])
}

/// The plain folder (`"\\"`) or generic file (`""`) system icon, cached once until `refresh_types()`.
fn base_icon(is_dir: bool) -> i32 {
    let key = if is_dir { "\\" } else { "" };
    if let Some(i) = BY_TYPE.with_borrow(|m| m.get(key).copied()) { return i; }
    let icon = general_icon("x", is_dir);
    BY_TYPE.with_borrow_mut(|m| m.insert(key.to_string(), icon));
    icon
}

/// Cache-only lookup of the plain folder or generic file system icon (never calls `SHGetFileInfoW`).
pub(crate) fn cached_base_icon(is_dir: bool) -> Option<i32> {
    let key = if is_dir { "\\" } else { "" };
    BY_TYPE.with_borrow(|m| m.get(key).copied())
}

/// Cache-only lookup of the icon currently standing in for `(name, is_dir)` (never calls `SHGetFileInfoW`).
pub(crate) fn cached_fallback(name: &str, is_dir: bool) -> Option<i32> {
    if let Some(i) = BEFORE.with_borrow(|m| m.get(name).copied()) { return Some(i); }
    let key = if is_dir { "\\".to_string() } else { suffix(name) };
    BY_TYPE.with_borrow(|m| m.get(&key).copied().or_else(|| m.get(if is_dir { "\\" } else { "" }).copied()))
}

/// Non-blocking type icon lookup: returns `(sys_icon, exact)`. Unseen extensions return the generic file icon
/// immediately, record `row` in `TYPE_WAITERS`, and resolve asynchronously on `rowicons` workers (deduplicated per extension).
fn type_icon_async(h: HWND, row: usize, name: &str, is_dir: bool) -> (i32, bool) {
    if is_dir { return (base_icon(true), true); }
    let key = suffix(name);
    if key.is_empty() { return (base_icon(false), true); }
    if let Some(i) = BY_TYPE.with_borrow(|m| m.get(&key).copied()) { return (i, true); }
    if !h.is_null() {
        TYPE_WAITERS.with_borrow_mut(|m| m.note(key.clone(), row));
        let newly_asked = TYPE_ASKED.with_borrow_mut(|s| s.insert(key.clone()));
        if newly_asked && !ask(Ask::Type { epoch: type_gen(), hwnd: h as isize, key: key.clone() }) {
            TYPE_ASKED.with_borrow_mut(|s| { s.remove(&key); });
            TYPE_WAITERS.with_borrow_mut(|m| { m.remove(&key); });
            let icon = general_icon(&format!("x{key}"), false);
            BY_TYPE.with_borrow_mut(|m| m.insert(key, icon));
            return (icon, true);
        }
        return (base_icon(false), false);
    }
    let icon = general_icon(&format!("x{key}"), false);
    BY_TYPE.with_borrow_mut(|m| m.insert(key, icon));
    (icon, true)
}

/// What to draw for row `i` (its icon is not known yet) right now. Call without ST borrowed (#722).
pub(super) fn icon_soon(h: HWND, dir: &Path, i: usize, name: &str, is_dir: bool) -> i32 {
    let (general, exact) = type_icon_async(h, i, name, is_dir);
    if !needs_disk(name, is_dir) {
        if exact { store_row_icon(dir, i, name, is_dir, general); }
        return general;
    }
    if mark_asked(dir, i, name) && !ask(Ask::Row { era: wm::LISTING.current(), epoch: type_gen(), hwnd: h as isize, dir: dir.to_path_buf(), i, name: name.to_string(), is_dir }) {
        let icon = icon_of(&dir.join(name), is_dir);
        store_row_icon(dir, i, name, is_dir, icon);
        return icon;
    }
    BEFORE.with_borrow(|m| m.get(name).copied()).unwrap_or(general)
}

fn mark_asked(dir: &Path, i: usize, name: &str) -> bool {
    ST.with(|c| c.try_borrow_mut().is_ok_and(|mut st| {
        if st.dir != dir { return false; }
        st.rows.get_mut(i).filter(|r| r.name == name && r.icon == -1).map(|r| r.icon = ICON_ASKED).is_some()
    }))
}

fn ask(a: Ask) -> bool {
    let hwnd = match &a { Ask::Type { hwnd, .. } | Ask::Row { hwnd, .. } | Ask::Overlay { hwnd, .. } => *hwnd };
    if hwnd == 0 { return false; }
    static WORK: WorkQueue = WorkQueue::new();
    static READING: OnceLock<bool> = OnceLock::new();
    let reading = *READING.get_or_init(|| (0..READERS).filter(|_| std::thread::Builder::new().spawn(|| unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        loop {
            match WORK.next(|| wm::LISTING.current(), type_gen) {
                Ask::Type { epoch, hwnd, key } => {
                    let icon = general_icon(&format!("x{key}"), false);
                    if epoch == type_gen() {
                        enqueue_found(hwnd, WM_ICON, Found::Type { epoch, key, icon });
                    }
                }
                Ask::Row { era, epoch, hwnd, dir, i, name, is_dir } => {
                    let icon = icon_of(&dir.join(&name), is_dir);
                    if wm::LISTING.is_live(era) && epoch == type_gen() {
                        enqueue_found(hwnd, WM_ICON, Found::Row(FoundRow { era, epoch, dir, i, name, is_dir, icon }));
                    }
                }
                Ask::Overlay { era, epoch, generation, hwnd, dir, i, name, path } => {
                    if !wm::LISTING.is_live(era) || epoch != type_gen() || generation != crate::shell_badges::generation() { continue; }
                    let index = crate::shell_badges::query(&path);
                    if wm::LISTING.is_live(era) && epoch == type_gen() && generation == crate::shell_badges::generation() {
                        enqueue_found(hwnd, WM_ICON, Found::Overlay { era, epoch, generation, dir, i, name, path, index });
                    }
                }
            }
        }
    }).is_ok()).count() > 0);
    if reading { WORK.push(a); }
    reading
}

/// Queues one registered shell-overlay lookup for a painted row. The result is valid across navigation
/// because the badge cache is keyed by path; only an explicit icon refresh invalidates it.
pub(crate) fn request_overlay(h: HWND, dir: PathBuf, i: usize, name: String, path: PathBuf, generation: u64) -> bool {
    ask(Ask::Overlay { era: wm::LISTING.current(), epoch: type_gen(), generation, hwnd: h as isize, dir, i, name, path })
}

fn place(st: &mut State, f: &FoundRow) -> Option<usize> {
    if st.dir != f.dir { return None; }
    let is = |r: &Row| !r.hdr && r.dir == f.is_dir && r.name == f.name;
    let at = if st.rows.get(f.i).is_some_and(is) { Some(f.i) } else { st.rows.iter().position(is) };
    let row = match at { Some(i) => &mut st.rows[i], None => st.hidden.iter_mut().flatten().find(|r| is(r))? };
    if row.icon < 0 { row.icon = f.icon; }
    at
}

/// Updates ONLY the deduplicated visible waiting rows recorded in `TYPE_WAITERS` for one resolved extension.
fn apply_type_waiters(st: &mut State, key: &str, icon: i32, rows: Vec<usize>, base: i32, before: &HashMap<String, i32>, dirty: &mut Vec<usize>) {
    let thumbs_active = st.thumbs && !viewmode::compact_icon() && !icons_only::on();
    for i in rows {
        let Some(r) = st.rows.get_mut(i) else { continue };
        if r.hdr || r.dir || suffix(&r.name) != key { continue; }
        let disk = needs_disk(&r.name, false);
        if !disk && r.icon < 0 { r.icon = icon; }
        if icon == base || (thumbs_active && r.thumb >= 0) { continue; }
        let uses_type = (!disk && r.icon == icon) || (disk && r.icon < 0 && !before.contains_key(&r.name));
        if uses_type { dirty.push(i); }
    }
}

/// `WM_ICON` / `rowicons::DRAIN_TIMER`: drains and applies coalesced icon completions inside one 6 ms UI budget.
pub(super) unsafe fn drain(h: HWND) {
    let start = Instant::now();
    let cur_gen = type_gen();
    let base = cached_base_icon(false).unwrap_or(-1);
    let mut dirty = Vec::new();
    let mut full_repaint = false;
    let mut processed = 0usize;

    while processed < MAX_PER_SLICE && start.elapsed() < SLICE_BUDGET {
        let Some(found) = pop_found() else { break };
        match found {
            Found::Type { epoch, key, icon } => {
                if epoch != cur_gen { continue; }
                TYPE_ASKED.with_borrow_mut(|s| { s.remove(&key); });
                BY_TYPE.with_borrow_mut(|m| { m.insert(key.clone(), icon); });
                if let Some(waiters) = TYPE_WAITERS.with_borrow_mut(|m| m.remove(&key)) {
                    match waiters {
                        TakenWaiters::All => if icon != base { full_repaint = true; },
                        TakenWaiters::Rows(rows) if dirty.len().saturating_add(rows.len()) > MAX_TRACKED_WAITERS * 2 || start.elapsed() >= SLICE_BUDGET => {
                            if icon != base { full_repaint = true; }
                        }
                        TakenWaiters::Rows(rows) => {
                            ST.with_borrow_mut(|st| BEFORE.with_borrow(|b| apply_type_waiters(st, &key, icon, rows, base, b, &mut dirty)));
                        }
                    }
                }
                processed += 1;
            }
            Found::Row(f) => {
                if !wm::LISTING.is_live(f.era) || f.epoch != cur_gen { continue; }
                ST.with_borrow_mut(|st| {
                    let thumbs_active = st.thumbs && !viewmode::compact_icon() && !icons_only::on();
                    if let Some(i) = place(st, &f) && !(thumbs_active && st.rows[i].thumb >= 0) {
                        if cached_fallback(&f.name, f.is_dir).unwrap_or(-1) != f.icon { dirty.push(i); }
                    }
                });
                processed += 1;
            }
            Found::Overlay { era, epoch, generation, dir, i, name, path, index } => {
                if !wm::LISTING.is_live(era) || epoch != cur_gen || generation != crate::shell_badges::generation() { continue; }
                if crate::shell_badges::store(&path, index) {
                    ST.with_borrow(|st| {
                        if st.dir != dir { return; }
                        let at = if st.rows.get(i).is_some_and(|r| !r.hdr && r.name == name) {
                            Some(i)
                        } else {
                            st.rows.iter().position(|r| !r.hdr && r.name == name)
                        };
                        if let Some(at) = at { dirty.push(at); }
                    });
                }
                processed += 1;
            }
        }
    }

    if finish_slice() {
        if unsafe { SetTimer(h, DRAIN_TIMER, 15, None) } == 0
            && (h.is_null() || unsafe { PostMessageW(h, WM_ICON, 0, 0) } == 0)
        {
            clear_wake_posted();
        }
    } else if !h.is_null() {
        unsafe { KillTimer(h, DRAIN_TIMER); }
    }

    let list = ST.with_borrow(|st| st.list);
    if crate::desk() {
        if !list.is_null() && (full_repaint || !dirty.is_empty()) { unsafe { crate::desk_alpha::request_render(list); } }
    } else if full_repaint {
        if !list.is_null() { unsafe { InvalidateRect(list, ptr::null(), 0); } }
    } else {
        unsafe { listing::pictures::redraw_rows(list, &dirty); }
    }
}

/// Drops cached extension icons so newly changed file associations are picked up (F5 refresh / setting change).
pub(super) fn refresh_types() {
    TYPE_GEN.fetch_add(1, Relaxed);
    crate::shell_badges::invalidate();
    BY_TYPE.with_borrow_mut(HashMap::clear);
    TYPE_ASKED.with_borrow_mut(HashSet::clear);
    TYPE_WAITERS.with_borrow_mut(WaiterMap::clear);
    clear_inbox();
    forget_asked();
}

pub(super) fn before_load(same: bool) {
    TYPE_WAITERS.with_borrow_mut(WaiterMap::clear);
    crate::shell_badges::forget_answers();
    let old = BEFORE.take();
    if same { BEFORE.set(ST.with_borrow(|st| icons_by_name(st, &old))); }
}

fn icons_by_name(st: &State, old: &HashMap<String, i32>) -> HashMap<String, i32> {
    st.rows.iter().chain(st.hidden.iter().flatten()).filter(|r| !r.hdr && needs_disk(&r.name, r.dir))
        .filter_map(|r| Some((r.name.clone(), if r.icon >= 0 { r.icon } else { *old.get(&r.name)? }))).collect()
}

pub(super) fn forget_asked() {
    ST.with_borrow_mut(|st| {
        let State { rows, hidden, .. } = st;
        rows.iter_mut().chain(hidden.iter_mut().flatten()).filter(|r| r.icon == ICON_ASKED).for_each(|r| r.icon = -1);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_named(name: &str, icon: i32) -> Row { Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 0, time: 0, icon, thumb: -2, hdr: false, grp: -1 } }
    fn found(dir: &str, i: usize, name: &str) -> FoundRow { FoundRow { era: 0, epoch: 0, dir: dir.into(), i, name: name.into(), is_dir: false, icon: 7 } }

    #[test]
    fn only_types_with_their_own_icon_need_the_disk() {
        assert!(needs_disk("setup.EXE", false) && needs_disk("a.lnk", false) && needs_disk("folder", true));
        assert!(!needs_disk("a.txt", false) && !needs_disk("exe", false) && !needs_disk("a.exe.txt", false));
        assert_eq!(suffix(r"C:\a.b\README"), "");
        assert_eq!(suffix(".gitignore"), ".gitignore");
    }

    #[test]
    fn before_load_keeps_type_cache_until_explicit_refresh() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        refresh_types();
        BY_TYPE.with_borrow_mut(|m| { m.insert(".custom".into(), 99); });
        before_load(false);
        assert_eq!(BY_TYPE.with_borrow(|m| m.get(".custom").copied()), Some(99));
        refresh_types();
        assert_eq!(BY_TYPE.with_borrow(|m| m.get(".custom").copied()), None);
    }

    #[test]
    fn type_lookups_run_before_rows_and_stale_items_are_dropped() {
        let q = WorkQueue::new();
        for (era, epoch, i) in [(2, 5, 0), (2, 5, 1), (1, 5, 2), (2, 5, 3), (1, 5, 4), (2, 4, 5)] {
            q.push(Ask::Row { era, epoch, hwnd: 1, dir: PathBuf::new(), i, name: String::new(), is_dir: false });
        }
        q.push(Ask::Type { epoch: 4, hwnd: 1, key: ".old".into() });
        q.push(Ask::Type { epoch: 5, hwnd: 1, key: ".pdf".into() });
        match q.next(|| 2, || 5) {
            Ask::Type { key, .. } => assert_eq!(key, ".pdf"),
            _ => panic!("expected live type lookup first"),
        }
        let rows: Vec<usize> = (0..3).map(|_| match q.next(|| 2, || 5) {
            Ask::Row { i, .. } => i,
            _ => panic!("expected row lookup"),
        }).collect();
        assert_eq!(rows, [3, 1, 0]);
    }

    #[test]
    fn type_disk_and_overlay_lookups_are_ordered_and_stale_badges_are_dropped() {
        let q = WorkQueue::new();
        q.push(Ask::Row { era: 2, epoch: 5, hwnd: 1, dir: PathBuf::new(), i: 7, name: String::new(), is_dir: false });
        let overlay = |era, epoch| Ask::Overlay {
            era, epoch, generation: 7, hwnd: 1, dir: PathBuf::new(), i: 0, name: "a.txt".into(), path: "C:\\a.txt".into(),
        };
        q.push(overlay(2, 5));
        q.push(overlay(1, 5));
        q.push(overlay(2, 4));
        q.push(Ask::Type { epoch: 5, hwnd: 1, key: ".txt".into() });
        assert!(matches!(q.next(|| 2, || 5), Ask::Type { .. }), "view types first");
        assert!(matches!(q.next(|| 2, || 5), Ask::Row { i: 7, .. }), "disk icons next");
        assert!(matches!(q.next(|| 2, || 5), Ask::Overlay { era: 2, epoch: 5, .. }), "then a live-listing badge; stale ones are skipped");
    }

    #[test]
    fn failed_refresh_rejects_late_disk_icons_in_the_same_listing() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let era = wm::LISTING.bump();
        let old = type_gen();
        let names = ["setup.exe", "app.lnk", "folder"];
        let mut st = sample_state(r"C:\Icons", &names).into_inner();
        st.rows[2].dir = true;
        for r in &mut st.rows { r.icon = ICON_ASKED; }
        let prev = ST.replace(st);
        refresh_types();
        assert_ne!(type_gen(), old);
        assert!(wm::LISTING.is_live(era));

        // Simulate completions racing with the inbox clear, before and after the fresh requests.
        let complete = |epoch, icon| {
            for (i, name) in names.iter().enumerate() {
                queue::push_test_found(Found::Row(FoundRow { era, epoch, icon, is_dir: i == 2, ..found(r"C:\Icons", i, name) }));
            }
            unsafe { drain(ptr::null_mut()); }
        };
        complete(old, 37);
        ST.with_borrow(|st| assert!(st.rows.iter().all(|r| r.icon == -1)));
        for (i, name) in names.iter().enumerate() { assert!(mark_asked(Path::new(r"C:\Icons"), i, name)); }
        complete(old, 38);
        ST.with_borrow(|st| assert!(st.rows.iter().all(|r| r.icon == ICON_ASKED)));
        complete(type_gen(), 39);
        ST.with_borrow(|st| assert!(st.rows.iter().all(|r| r.icon == 39)));
        ST.set(prev);
    }

    #[test]
    fn a_found_icon_follows_its_row() {
        let cell = sample_state(r"C:\D", &["a.exe", "b.exe"]);
        let st = &mut *cell.borrow_mut();
        st.rows.iter_mut().for_each(|r| r.icon = ICON_ASKED);
        assert_eq!(place(st, &found(r"C:\Other", 0, "a.exe")), None, "another folder");
        assert_eq!(place(st, &found(r"C:\D", 0, "gone.exe")), None);
        assert_eq!(st.rows[0].icon, ICON_ASKED);
        assert_eq!(place(st, &found(r"C:\D", 0, "b.exe")), Some(1), "rows moved");
        assert_eq!(st.rows[1].icon, 7);
        st.hidden = vec![vec![], vec![row_named("c.exe", ICON_ASKED)]];
        assert_eq!(place(st, &found(r"C:\D", 0, "c.exe")), None, "folded: nothing to repaint");
        assert_eq!(st.hidden[1][0].icon, 7);
    }

    #[test]
    fn overlay_answers_ignore_stale_deliveries_and_renumbering_requests_them_again() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        refresh_types();
        let era = wm::LISTING.bump();
        let epoch = type_gen();
        let dir = PathBuf::from(r"C:\Overlay");
        let path = dir.join("a.txt");
        let prev = ST.replace(sample_state(r"C:\Overlay", &["a.txt", "b.txt"]).into_inner());
        crate::shell_badges::test_seed_pending(&path);
        let generation = crate::shell_badges::generation();
        let answer = (2 << 24) | 10;
        let overlay = |era, epoch, generation, index| Found::Overlay {
            era, epoch, generation, dir: dir.clone(), i: 0, name: "a.txt".into(), path: path.clone(), index,
        };
        queue::push_test_found(overlay(era.wrapping_sub(1), epoch, generation, 99));
        queue::push_test_found(overlay(era, epoch.wrapping_sub(1), generation, 99));
        queue::push_test_found(overlay(era, epoch, generation.wrapping_sub(1), 99));
        queue::push_test_found(overlay(era, epoch, generation, answer));
        unsafe { drain(ptr::null_mut()); }
        assert_eq!(crate::shell_badges::test_answer(&path), Some(answer));
        crate::listing::pictures::renumber();
        assert_eq!(crate::shell_badges::test_answer(&path), None, "rows must ask again after an era bump");
        ST.set(prev);
        refresh_types();
    }

    #[test]
    fn batched_type_waiters_update_only_waiting_rows_and_skip_ready_thumbnails() {
        let _off = icons_only::force_for_test(false);
        let cell = sample_state(r"C:\D", &["a.pdf", "b.PDF", "c.txt", "d.pdf", "e.rs"]);
        let st = &mut *cell.borrow_mut();
        st.thumbs = true;
        st.rows[3].thumb = 5;
        let mut dirty = Vec::new();
        apply_type_waiters(st, ".pdf", 42, [0, 1, 3].into(), 1, &HashMap::new(), &mut dirty);
        apply_type_waiters(st, ".rs", 77, [4].into(), 1, &HashMap::new(), &mut dirty);
        dirty.sort_unstable();
        assert_eq!(dirty, [0, 1, 4]);
        assert_eq!([0, 1, 2, 3, 4].map(|i| st.rows[i].icon), [42, 42, -1, 42, 77]);
    }

    #[test]
    fn a_reload_remembers_the_icons_it_had() {
        let cell = sample_state(r"C:\D", &[]);
        let st = &mut *cell.borrow_mut();
        st.rows = vec![row_named("a.exe", 5), row_named("b.exe", ICON_ASKED), row_named("new.exe", -1), row_named("c.txt", 9)];
        let old = HashMap::from([("b.exe".to_string(), 6), ("deleted.exe".to_string(), 8)]);
        assert_eq!(icons_by_name(st, &old), HashMap::from([("a.exe".to_string(), 5), ("b.exe".to_string(), 6)]));
    }

    #[test]
    fn drain_coalesces_multiple_type_and_row_completions_in_one_batch_without_scanning_offscreen_rows() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        refresh_types();
        let era = wm::LISTING.bump();
        let epoch = type_gen();
        let dir = PathBuf::from(r"C:\BatchIcons");
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), std::mem::take(&mut st.hidden), st.list);
            st.dir = dir.clone();
            st.list = ptr::null_mut();
            let mut rows = Vec::with_capacity(50_003);
            rows.push(row_named("a.pdf", -1));
            rows.push(row_named("b.rs", -1));
            rows.push(row_named("c.exe", ICON_ASKED));
            for i in 0..50_000 { rows.push(row_named(&format!("off_{i}.pdf"), -1)); }
            st.rows = rows;
            st.hidden = vec![];
            old
        });
        TYPE_WAITERS.with_borrow_mut(|m| {
            m.note(".pdf".into(), 0);
            m.note(".rs".into(), 1);
        });
        queue::push_test_found(Found::Type { epoch, key: ".pdf".into(), icon: 41 });
        queue::push_test_found(Found::Type { epoch, key: ".rs".into(), icon: 42 });
        queue::push_test_found(Found::Type { epoch: epoch.wrapping_sub(1), key: ".stale".into(), icon: 99 });
        queue::push_test_found(Found::Row(FoundRow { era, epoch, dir: dir.clone(), i: 2, name: "c.exe".into(), is_dir: false, icon: 55 }));
        queue::push_test_found(Found::Row(FoundRow { era: era.wrapping_sub(1), epoch, dir, i: 2, name: "c.exe".into(), is_dir: false, icon: 88 }));
        let t0 = Instant::now();
        unsafe { drain(ptr::null_mut()); }
        assert!(t0.elapsed() < Duration::from_millis(50), "waiter-based drain must stay O(waiters) even with 50k offscreen rows");
        ST.with_borrow(|st| {
            assert_eq!([0, 1, 2].map(|i| st.rows[i].icon), [41, 42, 55]);
            assert_eq!(st.rows[3].icon, -1, "offscreen rows stay lazy and resolve from BY_TYPE on scroll");
        });
        assert_eq!(BY_TYPE.with_borrow(|m| (m.get(".pdf").copied(), m.get(".rs").copied(), m.get(".stale").copied())), (Some(41), Some(42), None));
        ST.with_borrow_mut(|st| { st.dir = prev.0; st.rows = prev.1; st.hidden = prev.2; st.list = prev.3; });
        refresh_types();
    }

    #[test]
    fn scrolling_past_many_waiters_collapses_to_all_and_drains_in_o1_time() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        refresh_types();
        let epoch = type_gen();
        TYPE_WAITERS.with_borrow_mut(|m| for i in 0..5_000 { m.note(".pdf".into(), i); });
        queue::push_test_found(Found::Type { epoch, key: ".pdf".into(), icon: 42 });
        let t0 = Instant::now();
        unsafe { drain(ptr::null_mut()); }
        assert!(t0.elapsed() < Duration::from_millis(20), "Waiters::All drain must be O(1)");
        assert_eq!(BY_TYPE.with_borrow(|m| m.get(".pdf").copied()), Some(42));
        refresh_types();
    }
}
