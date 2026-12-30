//! rust-explorer: reading folders away from the UI thread. A folder of 20,000 files takes 0.1 to 0.8 s, and a disk that has
//! to spin up takes seconds: the window must not freeze for it.

use super::{folder_path, locked, refresh};
use super::poll::View;
use super::load::{load_read, show_folder, show_loading};
use super::rows::{rows_from_portable, rows_sorted_res};
use crate::*;
use std::cell::Cell;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};

/// How long the UI thread waits for a folder: most are read by then and open in one step.
const WAIT: std::time::Duration = std::time::Duration::from_millis(60);

/// What the reader sends back in `WM_ROWS`.
pub(crate) enum Answer { Opened(Opened), Again(Again), Changed(refresh::Changed), Gone(View), Recent(finding::Recent), Found(finding::Found) }

/// Where the rows of a folder go: the tab on screen (`trail`: by Back or Forward), a closed tab that comes back, or tab `Tab`,
/// which is shown once they are there. `Start`: the window's first folder, with the row to select; `Front`: the tab in front, whose
/// own rows are not on screen yet.
enum To { Here { trail: bool }, Reopen(Closed), Tab(usize), Start(Option<String>), Front }

/// A folder that was read; `sort`: the order the rows are in. `gone`: there is no such folder any more.
type PortableHydrate = (Vec<(PathBuf, sh::PortablePidl)>, Option<Vec<sh::PortableDevice>>);

struct Read { dir: PathBuf, seen: Option<std::time::SystemTime>, sort: (usize, bool), rows: Result<Vec<Row>, Option<i32>>, gone: bool, portable: Option<PortableHydrate> }

/// The rows of a folder the user goes to.
pub(crate) struct Opened { request: u32, to: To, read: Read }

/// The rows of the folder on screen, asked for by `reload`. `search`: hits were on screen then, the folder takes their place.
pub(crate) struct Again { request: u32, search: bool, read: Read }

type Then = (u32, Box<dyn FnOnce()>);
thread_local! {
    static OPENED: RefCell<Option<Then>> = const { RefCell::new(None) }; // what follows once the folder with this request is shown
    static RELOADED: RefCell<Vec<Then>> = const { RefCell::new(Vec::new()) }; // the same for the reloads still being read
    static RELOADS: Cell<u32> = const { Cell::new(0) };
    static LOADING: Cell<Option<u32>> = const { Cell::new(None) }; // the request whose folder the empty list is waiting for
}

/// The list is empty because its folder is still being read.
pub(crate) fn loading() -> bool { LOADING.get().is_some() }
/// The list shows a folder's rows now.
pub(super) fn loaded() { LOADING.set(None); }

/// Reads a folder after its inherited Windows settings are available.
fn read_on_worker(dir: PathBuf, portable_pidl: Option<sh::PortablePidl>) -> Read {
    if !no_folder(&dir) && !sh::is_portable(&dir) { shellbags::load_on_worker(); }
    read(dir, portable_pidl)
}

/// Reads `dir` in its own order.
fn read(dir: PathBuf, portable_pidl: Option<sh::PortablePidl>) -> Read {
    if sh::is_portable(&dir) {
        let sort = folders::for_dir(&dir).0;
        return match sh::portable_rows_worker(&dir, portable_pidl) {
            Some(listing) => Read {
                dir,
                seen: None,
                sort,
                rows: Ok(rows_from_portable(listing.rows, sort)),
                gone: false,
                portable: Some((listing.items, listing.devices)),
            },
            None => Read { dir, seen: None, sort, rows: Err(None), gone: true, portable: None },
        };
    }
    let (seen, sort) = (changed_at(&dir), folders::for_dir(&dir).0); // the time before the rows: a change in between is not missed
    let rows = rows_sorted_res(&dir, sort);
    let gone = rows.is_err() && refresh::gone(&dir);
    Read { dir, seen, sort, rows, gone, portable: None }
}

fn hydrate_portable(portable: Option<PortableHydrate>) {
    if let Some((items, devices)) = portable {
        sh::hydrate_portable_items(items, devices.as_deref());
    }
}

/// These are read on the UI thread only.
fn ui_only(dir: &PathBuf) -> bool { desk() || this_pc(dir) || unc_server(dir).is_some() }

/// Hands `v` to the waiting `rx`, or to `late` when nobody waits any more. A channel without room: a value is never left in it.
fn hand_over<T>(tx: SyncSender<T>, v: T, late: impl FnOnce(T)) {
    if let Err(e) = tx.send(v) { late(e.0); }
}

/// The value if it comes within `wait`; after that `hand_over` calls its `late`. Err: the worker ended without one.
fn soon<T>(rx: Receiver<T>, wait: std::time::Duration) -> Result<Option<T>, ()> {
    match rx.recv_timeout(wait) {
        Ok(v) => Ok(Some(v)),
        Err(RecvTimeoutError::Timeout) => Ok(None),
        Err(RecvTimeoutError::Disconnected) => Err(()),
    }
}

/// Runs `work` on a worker: its answer if it comes at once, None if it will be posted as WM_ROWS. Err: no worker.
pub(crate) fn on_worker<T: Send + 'static>(h: HWND, work: impl FnOnce() -> T + Send + 'static, answer: fn(T) -> Answer) -> Result<Option<T>, ()> {
    let (hw, (tx, rx)) = (h as isize, sync_channel(0));
    std::thread::Builder::new().spawn(move || hand_over(tx, work(), |v| _ = wm::ROWS.post(hw, answer(v)))).map_err(|_| ())?;
    soon(rx, WAIT)
}

/// Goes to `dir` as the user browses. A plain folder is read on a worker; one that takes long leaves the old folder on screen,
/// usable, until its rows are there. Going elsewhere meanwhile drops it.
pub(crate) fn go(h: HWND, dir: PathBuf) { go_then(h, dir, || ()); }

/// `go`, and `then` once the folder is on screen.
pub(crate) fn go_then(h: HWND, dir: PathBuf, then: impl FnOnce() + 'static) {
    crate::edits::close_if_inactive();
    let dir = folder_path::normalize(dir);
    if is_network(&dir) { return front(h, dir, Box::new(then)); } // Windows looks for computers for seconds: the page says so meanwhile
    let here = |then: Box<dyn FnOnce()>| { load(h, dir.clone()); if cur_dir() == dir { then(); } };
    if dir == cur_dir() && sh::is_portable(&dir) { return reload_then(h, then); }
    if ui_only(&dir) || dir == cur_dir() { return here(Box::new(then)); }
    if open(h, To::Here { trail: NAV.load(Relaxed) }, dir.clone(), Box::new(then)).is_err() { here(Box::new(|| ())); } // no thread to be had
}

/// Shows tab `i`, then runs `then`. The tab on screen stays until the other one's folder is read, and if it cannot be read. A folder
/// that is gone gives its nearest parent.
pub(crate) fn go_tab(h: HWND, i: usize, then: impl FnOnce() + 'static) {
    let Some(dir) = ST.with_borrow(|st| st.tabs.get(i).map(|t| t.dir.clone())) else { return };
    let dir = folder_path::normalize(dir);
    if ui_only(&dir) {
        wm::NETWORK_NAV.bump();
        if navigate::tab_show(i, || { load(h, dir.clone()); cur_dir() == dir }) { then(); }
        return;
    }
    let _ = open(h, To::Tab(i), dir, Box::new(then));
}

/// Shows the folder the window was started with. Even telling a file from a folder asks the disk, so all of it is done on a
/// worker: the window is up at once.
pub(crate) fn start(h: HWND) {
    let request = wm::NETWORK_NAV.bump();
    let work = move || {
        let (dir, pick) = window_target();
        let dir = folder_path::normalize(dir);
        let read = if ui_only(&dir) { Read { dir, seen: None, sort: (0, true), rows: Err(None), gone: false, portable: None } } else { read_on_worker(dir, None) };
        Opened { request, to: To::Start(pick), read }
    };
    match on_worker(h, work, Answer::Opened) {
        Ok(Some(o)) => opened(h, o),
        Ok(None) => { show_loading(h, folder_path::normalize(start_path())); LOADING.set(Some(request)); }
        Err(()) => load(h, window_target().0),
    }
}

/// Shows `dir` in the tab in front, whose own folder went; then runs `then`. If it takes long, the list is empty until its rows
/// are there. A folder that is gone gives its nearest parent, at worst This PC.
pub(crate) fn front(h: HWND, dir: PathBuf, then: Box<dyn FnOnce()>) {
    let dir = folder_path::normalize(dir);
    if !ui_only(&dir) {
        match open(h, To::Front, dir.clone(), then) {
            Ok(true) => {}
            Ok(false) => { show_loading(h, dir); LOADING.set(Some(wm::NETWORK_NAV.current())); }
            Err(()) => load(h, dir), // no thread to be had
        }
        return;
    }
    wm::NETWORK_NAV.bump();
    load(h, dir.clone());
    if cur_dir() == dir { then(); } else if !this_pc(&dir) { front(h, above(&dir), then); }
}

/// Brings a closed tab back once its folder is read, in the same way.
pub(crate) fn reopen(h: HWND, closed: Closed) {
    let dir = folder_path::normalize(closed.tab.dir.clone());
    if ui_only(&dir) { return opened(h, Opened { request: wm::NETWORK_NAV.bump(), to: To::Reopen(closed), read: read(dir, None) }); }
    let _ = open(h, To::Reopen(closed), dir, Box::new(|| ()));
}

/// Reads `dir` on a worker for `opened`: now (true) or as WM_ROWS. Err: no worker.
fn open(h: HWND, to: To, dir: PathBuf, then: Box<dyn FnOnce()>) -> Result<bool, ()> {
    let request = wm::NETWORK_NAV.bump();
    let portable_pidl = sh::marshal_portable_dir(&dir);
    OPENED.set(Some((request, then)));
    if let Some(o) = on_worker(h, move || Opened { request, to, read: read_on_worker(dir, portable_pidl) }, Answer::Opened)? { opened(h, o); return Ok(true); }
    Ok(false)
}

/// Reads the folder on screen again. One that takes long stays on screen as it was until its new rows are there.
pub(crate) fn reload(h: HWND) { reload_then(h, || ()); }

/// `reload` with the chosen items still chosen and in view: a refresh, or the same folder shown in another way.
pub(crate) fn reload_kept(h: HWND) {
    let keep = if desk() { Vec::new() } else { chosen() };
    reload_then(h, move || if !keep.is_empty() { unsafe { select_paths(&keep) } });
}

/// `reload`, and `then` once the new rows are on screen; not at all if the window went to another folder first.
pub(crate) fn reload_then(h: HWND, then: impl FnOnce() + 'static) {
    let dir = cur_dir();
    if ui_only(&dir) { load(h, dir); return then(); }
    let (request, search) = (RELOADS.get().wrapping_add(1), ui::searching());
    RELOADS.set(request);
    RELOADED.with_borrow_mut(|v| v.push((request, Box::new(then))));
    let portable_pidl = sh::marshal_portable_dir(&dir);
    match on_worker(h, { let dir = dir.clone(); move || Again { request, search, read: read_on_worker(dir, portable_pidl) } }, Answer::Again) {
        Ok(Some(a)) => again(h, a),
        Ok(None) => {}
        Err(()) => { load(h, dir); reloaded(); } // no thread to be had
    }
}

/// What the reloads up to now were waited for.
fn reloaded() { for (_, then) in RELOADED.take() { then(); } }

fn again(h: HWND, a: Again) {
    if a.request != RELOADS.get() { return; } // a newer one is on its way, it runs what follows this one too
    if a.read.dir != folder_path::normalize(cur_dir()) || a.search != ui::searching() { RELOADED.take(); return; }
    let Read { dir, seen, sort, rows, portable, .. } = a.read;
    if let Ok(rows) = rows {
        hydrate_portable(portable);
        load_read(h, dir, seen, sort, rows);
    } else {
        super::pictures::reset_pending();
        rowicons::forget_asked();
        let list = ST.with_borrow(|st| st.list);
        if !list.is_null() { unsafe { InvalidateRect(list, ptr::null(), 0); } }
    }
    reloaded();
}

pub(crate) fn answered(h: HWND, a: Answer) {
    match a {
        Answer::Opened(o) => opened(h, o),
        Answer::Again(a) => again(h, a),
        Answer::Changed(c) => unsafe { refresh::changed(h, c) },
        Answer::Gone(view) => unsafe { refresh::leave(h, view) },
        Answer::Recent(r) => finding::recent_answered(h, r),
        Answer::Found(f) => finding::drives_searched(h, f),
    }
}

/// What was to follow once the folder of `request` is shown.
fn then_of(request: u32) -> Box<dyn FnOnce()> {
    OPENED.with_borrow_mut(|t| t.take_if(|t| t.0 == request)).map_or_else(|| Box::new(|| ()) as _, |t| t.1)
}

fn opened(h: HWND, o: Opened) {
    let live = wm::NETWORK_NAV.is_live(o.request) || LOADING.get() == Some(o.request); // an empty list takes its rows in any case
    let Read { dir, seen, sort, rows, gone, portable } = o.read;
    if live && rows.is_ok() { hydrate_portable(portable); }
    match (o.to, rows) {
        (To::Reopen(closed), Ok(rows)) if live => navigate::tab_put_back(closed, || show_folder(h, dir, seen, rows, sort)),
        (To::Reopen(closed), Ok(_)) => tab_insert(h, closed.at, dir, false), // the user went on meanwhile: the tab comes back behind
        (To::Reopen(_), Err(_)) if live => tab_reopen(h), // gone: the tab closed before it
        _ if !live => return,
        (To::Tab(i), Ok(rows)) => {
            // tabs can be moved and closed while the folder is read
            if ST.with_borrow(|st| st.tabs.get(i).is_none_or(|t| folder_path::normalize(t.dir.clone()) != dir)) { return; }
            navigate::tab_show(i, || { show_folder(h, dir, seen, rows, sort); true });
        }
        (To::Tab(i), Err(_)) if gone => {
            let there = ST.with_borrow_mut(|st| match st.tabs.get_mut(i).filter(|t| folder_path::normalize(t.dir.clone()) == dir) {
                Some(tab) => { tab.set_dir(above(&dir)); true }
                None => false,
            });
            if there { go_tab(h, i, then_of(o.request)); }
            return;
        }
        (To::Tab(_) | To::Reopen(_), Err(_)) => return,
        (To::Front, Ok(rows)) => show_folder(h, dir, seen, rows, sort),
        (To::Start(pick), Ok(rows)) => {
            show_folder(h, dir, seen, rows, sort);
            // the list can still be 0x0 here, so scrolling to the row now is lost: select it once the window is shown and sized
            if let Some(name) = pick { let _ = wm::SELECT.post(h as isize, name); }
        }
        (To::Start(_), Err(_)) if ui_only(&dir) => return front(h, dir, Box::new(|| ())),
        (To::Start(_) | To::Front, Err(err)) => {
            front(h, above(&dir), then_of(o.request));
            if locked::is_locked(err) { locked::ask(h, dir, wm::NETWORK_NAV.current()); }
            return;
        }
        (To::Here { trail }, Ok(rows)) => {
            let was = NAV.swap(trail, Relaxed);
            show_folder(h, dir.clone(), seen, rows, sort);
            NAV.store(was, Relaxed);
            if trail { navigate::restore_scroll(&dir); } // back / forward: where the folder was left
        }
        (To::Here { trail }, Err(err)) => { // unreadable: the view stays as it is
            if locked::is_locked(err) {
                locked::ask(h, dir, o.request);
            } else if trail {
                ST.with_borrow_mut(|st| st.hist.skip(&dir, &st.dir));
            } else { // the user asked for this folder: a click that does nothing says less than the reason
                warn(h, &not_opened_text(&dir, &err.map_or_else(String::new, |e| std::io::Error::from_raw_os_error(e).to_string())));
            }
            return;
        }
    }
    then_of(o.request)();
    if !desk() { crate::startup::drain_pending_select(h); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_reaches_the_waiting_window_or_is_posted_late_never_both_or_none() {
        use std::{sync::mpsc::channel, thread, time::Duration};
        let run = |takes: u64, waits: u64| {
            let ((tx, rx), (post, posted)) = (sync_channel(0), channel());
            let t = thread::spawn(move || {
                thread::sleep(Duration::from_millis(takes));
                hand_over(tx, 7, |v| post.send(v).unwrap());
            });
            let got = soon(rx, Duration::from_millis(waits)).unwrap();
            t.join().unwrap();
            (got, posted.try_recv().ok())
        };
        assert_eq!(run(0, 5000), (Some(7), None));
        assert_eq!(run(200, 1), (None, Some(7)));
        let (tx, rx) = sync_channel::<i32>(0);
        drop(tx);
        assert!(soon(rx, Duration::from_millis(1)).is_err());
    }

    #[test]
    fn an_empty_list_takes_its_own_late_folder_only_and_a_gone_one_leads_up() {
        // show_loading changes the directory, bumps LISTING, and cancels in-flight size walks.
        let _list_lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _nav_lock = wm::NAV_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _exclusive = finding::SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let root = env::temp_dir().join(format!("rx-front-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let h = ptr::null_mut();
        let answer = |request, dir: &Path, rows| Opened { request, to: To::Front, read: Read { dir: dir.into(), seen: None, sort: (0, true), rows, gone: false, portable: None } };
        ST.with_borrow_mut(|st| { st.tabs = vec![Tab::new(root.clone())]; st.active = 0; });
        let asked = wm::NETWORK_NAV.bump();
        show_loading(h, root.clone());
        LOADING.set(Some(asked));
        assert!(loading() && cur_dir() == root);
        wm::NETWORK_NAV.bump(); // the user already asked for another folder, which is not there yet either
        opened(h, answer(asked.wrapping_sub(1), Path::new(r"C:\"), Ok(vec![])));
        assert!(loading() && cur_dir() == root, "an answer to something else");
        opened(h, answer(asked, &root, Ok(vec![])));
        assert!(!loading() && cur_dir() == root);
        assert_eq!(above(&root.join("gone")), root);
        assert_eq!(above(Path::new(r"\\server")), PathBuf::from(NETWORK));
        assert_eq!(above(Path::new(r"C:\")), PathBuf::from(THIS_PC));
        ST.with_borrow_mut(|st| { st.tabs.clear(); st.dir = PathBuf::new(); });
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failed_refresh_after_cache_clear_unstrands_pending_thumbnails_and_icons() {
        let _list_lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = PathBuf::from(r"C:\FailedRefresh");
        let row = |name: &str, thumb: i32, icon: i32| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time: 1, icon, thumb, hdr: false, grp: -1 };
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), st.list);
            st.dir = dir.clone();
            st.list = ptr::null_mut();
            st.rows = vec![
                row("pending.png", -1, rowicons::ICON_ASKED),
                row("nothumb.txt", super::pictures::NO_THUMB, -1),
                row("ready.png", 3, 5),
            ];
            old
        });
        rowicons::refresh_types();
        super::pictures::clear_caches();
        let req = RELOADS.get().wrapping_add(1);
        RELOADS.set(req);
        again(ptr::null_mut(), Again {
            request: req,
            search: false,
            read: Read { dir: folder_path::normalize(dir), seen: None, sort: (0, true), rows: Err(Some(5)), gone: false, portable: None },
        });
        ST.with_borrow(|st| {
            assert_eq!(st.rows[0].thumb, -2, "pending row must not remain stranded at -1");
            assert_eq!(st.rows[0].icon, -1, "in-flight icon must not remain stranded at ICON_ASKED");
            assert_eq!(st.rows[1].thumb, -2, "cleared negative row resets to -2 for re-evaluation");
            assert_eq!(st.rows[2].thumb, 3, "already-installed thumbnail stays intact");
        });
        ST.with_borrow_mut(|st| { st.dir = prev.0; st.rows = prev.1; st.list = prev.2; });
    }
}
