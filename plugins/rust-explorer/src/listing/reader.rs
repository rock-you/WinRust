//! rust-explorer: reading folders away from the UI thread. A folder of 20,000 files takes 0.1 to 0.8 s, and a disk that has
//! to spin up takes seconds: the window must not freeze for it.
// shortcut: tabs, the start folder and reloads (F5, after an action) still read on the UI thread, their callers act on the
// new rows at once; move them here when a big folder in a tab is felt

use super::folder_path;
use super::load::{load_rows, show_folder};
use super::rows::{rows_changed_from, rows_sorted};
use super::select::{selected, selection_indices};
use crate::*;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};

/// How long the UI thread waits for a folder: most are read by then and open in one step.
const WAIT: std::time::Duration = std::time::Duration::from_millis(60);

/// What the reader sends back in `WM_ROWS`.
pub(crate) enum Answer { Opened(Opened), Changed(Changed), Recent(finding::Recent) }

/// The rows of a folder the user goes to; None = unreadable. `tab`: the closed tab that comes back with them.
pub(crate) struct Opened { request: u32, trail: bool, tab: Option<Closed>, dir: PathBuf, seen: Option<std::time::SystemTime>, sort: (usize, bool), rows: Option<Vec<Row>> }

/// The rows of the folder on screen, whose write time moved.
pub(crate) struct Changed { era: u32, dir: PathBuf, now: Option<std::time::SystemTime>, sort: (usize, bool), rows: Vec<Row> }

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

/// Goes to `dir` as the user browses. A plain folder is read on a worker; one that takes long leaves the old folder on screen,
/// usable, until its rows are there. Going elsewhere meanwhile drops it.
pub(crate) fn go(h: HWND, dir: PathBuf) {
    let dir = folder_path::normalize(dir);
    if desk() || dir == cur_dir() || this_pc(&dir) || unc_server(&dir).is_some() || sh::is_portable(&dir) { return load(h, dir); }
    if read(h, NAV.load(Relaxed), None, dir.clone()).is_err() { load(h, dir); } // no thread to be had
}

/// Brings a closed tab back once its folder is read, in the same way.
pub(crate) fn reopen(h: HWND, closed: Closed) {
    let dir = folder_path::normalize(closed.tab.dir.clone());
    if this_pc(&dir) || sh::is_portable(&dir) { // read on the UI thread only
        let (request, sort) = (wm::NETWORK_NAV.bump(), folders::for_dir(&dir).0);
        let rows = rows_sorted(&dir, sort);
        return opened(h, Opened { request, trail: false, tab: Some(closed), dir, seen: None, sort, rows });
    }
    let _ = read(h, false, Some(closed), dir);
}

/// Reads `dir` on a worker for `opened`, now or as WM_ROWS. Err: no worker.
fn read(h: HWND, trail: bool, tab: Option<Closed>, dir: PathBuf) -> Result<(), ()> {
    let (request, hw) = (wm::NETWORK_NAV.bump(), h as isize);
    let (tx, rx) = sync_channel(0);
    let started = std::thread::Builder::new().spawn(move || {
        let (seen, sort) = (changed_at(&dir), folders::for_dir(&dir).0); // the time before the rows: a change in between is not missed
        let rows = rows_sorted(&dir, sort);
        hand_over(tx, Opened { request, trail, tab, dir, seen, sort, rows }, |o| _ = wm::ROWS.post(hw, Answer::Opened(o)));
    });
    if let Some(o) = started.map_err(|_| ()).and_then(|_| soon(rx, WAIT))? { opened(h, o); }
    Ok(())
}

pub(crate) fn answered(h: HWND, a: Answer) {
    match a { Answer::Opened(o) => opened(h, o), Answer::Changed(c) => unsafe { changed(h, c) }, Answer::Recent(r) => finding::recent_answered(h, r) }
}

fn opened(h: HWND, o: Opened) {
    let live = wm::NETWORK_NAV.is_live(o.request);
    if let Some(closed) = o.tab {
        match o.rows {
            Some(rows) if live => navigate::tab_put_back(closed, || show_folder(h, o.dir, o.seen, rows, o.sort)),
            Some(_) => tab_insert(h, closed.at, o.dir, false), // the user went on meanwhile: the tab comes back behind
            None if live => tab_reopen(h), // gone: the tab closed before it
            None => {}
        }
        return;
    }
    if !live { return; }
    let Some(rows) = o.rows else { return }; // unreadable: the view stays as it is
    let was = NAV.swap(o.trail, Relaxed);
    show_folder(h, o.dir.clone(), o.seen, rows, o.sort);
    NAV.store(was, Relaxed);
    if o.trail { navigate::restore_scroll(&o.dir); } // back / forward: where the folder was left
}

/// A local folder's write time moves when something in it appears, vanishes or is renamed; polled, so no handle is held
/// that would block renaming a parent or ejecting a drive.
// shortcut: network folders (a dead share would hold the reader for minutes) and FAT drives (no folder times) still need F5
pub(crate) unsafe fn refresh_if_changed(h: HWND) { unsafe {
    static BUSY: AtomicBool = AtomicBool::new(false);
    // a running copy / move / delete already owns the disks and reloads the list when it posts WM_JOB
    if RENAMING.load(Relaxed) || jobs::busy() { return; }
    let (list, dir) = ST.with_borrow(|st| (st.list, st.dir.clone()));
    if IsIconic(h) == 0 && ui::refresh_capacity() && showing_drives() {
        InvalidateRect(list, ptr::null(), 0); // This PC draws free space from the drive table: no reload, the selection stays
        details::refresh();
    }
    if ui::searching() || this_pc(&dir) || in_zip() || sh::is_portable(&dir) || dir.to_string_lossy().starts_with(r"\\") { return; }
    let root: PathBuf = dir.components().take(2).collect();
    if windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(w(&root.to_string_lossy()).as_ptr()) == 4 { return; } // DRIVE_REMOTE
    if BUSY.swap(true, Relaxed) { return; }
    let (hw, era, seen, sort) = (h as isize, wm::LISTING.current(), SEEN_CHANGE.get(), sorted_by());
    let started = std::thread::Builder::new().spawn(move || {
        let now = changed_at(&dir);
        if now != seen {
            if let Some(rows) = rows_sorted(&dir, sort) { let _ = wm::ROWS.post(hw, Answer::Changed(Changed { era, dir, now, sort, rows })); }
        }
        BUSY.store(false, Relaxed);
    });
    if started.is_err() { BUSY.store(false, Relaxed); }
}}

fn sorted_by() -> (usize, bool) { (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed)) }

unsafe fn changed(h: HWND, mut c: Changed) { unsafe {
    // the window went on while the folder was read: the next tick looks again
    if !wm::LISTING.is_live(c.era) || c.sort != sorted_by() || RENAMING.load(Relaxed) || jobs::busy() || ui::searching() { return; }
    if c.now == SEEN_CHANGE.get() { return; }
    if ABSORB_POLLS.get() > 0 { // our own rename's folder time landing late: take it, do not reload
        ABSORB_POLLS.set(ABSORB_POLLS.get() - 1);
        SEEN_CHANGE.set(c.now);
        return;
    }
    // not under a drag, an open menu or a name box: the next tick
    let list = ST.with_borrow(|st| st.list);
    let busy = !windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture().is_null()
        || IsWindowVisible(FindWindowW(w("#32768").as_ptr(), ptr::null())) != 0
        || put(list, LVM_GETEDITCONTROL, 0, 0) != 0;
    if busy { return; }
    fill_known_sizes(&c.dir, &mut c.rows); // folder sizes that arrived since
    // A folder's write time can move without changing any visible row (hidden/temp files, metadata noise);
    // skipping reload avoids wiping thumbnails and restarting folder-size walks every 1.5 s.
    if !rows_changed_from(&c.dir, &c.rows) {
        SEEN_CHANGE.set(c.now);
        return;
    }
    // Only enumerate selected items when we actually need to replace the rows.
    let paths = selected().2;
    load_rows(h, c.dir, c.now, c.rows);
    let (list, again) = ST.with_borrow(|st| (st.list, selection_indices(&st.dir, &st.rows, &paths)));
    for i in again {
        let mut item: LVITEMW = std::mem::zeroed();
        (item.stateMask, item.state) = (LVIS_SELECTED, LVIS_SELECTED);
        put(list, LVM_SETITEMSTATE, i, &item as *const _ as isize);
    }
}}

#[cfg(test)]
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
