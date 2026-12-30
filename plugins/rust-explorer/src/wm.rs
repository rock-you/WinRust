//! Central WM_APP message registry, typed boxed-payload delivery, and listing epoch.
//!
//! Every `WM_APP + N` ID in rust-explorer is declared once here so IDs cannot collide across modules.
//! Boxed cross-thread and deferred UI payloads travel through `Msg<T>`, which boxes on post, reclaims
//! the allocation automatically if `PostMessageW` fails, and unboxes with the matching type on receipt.

use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    marker::PhantomData,
    path::PathBuf,
    sync::{Condvar, Mutex, OnceLock, atomic::{AtomicU32, Ordering}},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_APP},
};

pub(crate) const WM_GO: u32 = WM_APP + 1; // address bar: Enter (wp 13) / Esc (wp 27)
pub(crate) const WM_THUMB: u32 = WM_APP + 2; // thumbnail workers -> UI: ready bitmaps waiting in pictures inbox
pub(crate) const WM_NAV: u32 = WM_APP + 3; // wp: 1 back, 2 forward, 3 properties, 4 up, 5 address bar
pub(crate) const WM_UI: u32 = WM_APP + 4; // chrome -> window: wp = action (see Hit), lp = tab index
pub(crate) const WM_JOB: u32 = WM_APP + 5; // jobs.rs worker finished: wp = Box<jobs::JobDone>
pub(crate) const WM_SHELL_SELECT: u32 = WM_APP + 6; // shell RPC thread -> UI: wp = Box<PathBuf>
pub(crate) const WM_SIZE_WATCH: u32 = WM_APP + 50; // start counts once notification setup finishes, wp = era
pub(crate) const WM_DIRSIZE: u32 = WM_APP + 7; // folder-size worker -> UI: wp = Box<(era, folder name, time, bytes)> (#147)
pub(crate) const WM_SELECT: u32 = WM_APP + 8; // wp = Box<String>: row to select once the window is up (/select)
pub(crate) const WM_DESKCHANGED: u32 = WM_APP + 9; // something appeared or vanished on the desktop
pub(crate) const WM_TAB: u32 = WM_APP + 10; // wp = Box<String>: "folder\0file to select" from another rust-explorer
pub(crate) const WM_RETRY: u32 = WM_APP + 11; // a rename refused for bad characters: explain and reopen its editor (#683)
pub(crate) const WM_CLIPCUE: u32 = WM_APP + 12; // posted by WM_CLIPBOARDUPDATE: read the clipboard again
pub(crate) const WM_RENAMED: u32 = WM_APP + 13; // rename finished: wp = Box<(row, name)>
pub(crate) const WM_SEARCH: u32 = WM_APP + 14; // background local/network search worker -> UI: wp = Box<finding::SearchStep>
pub(crate) const WM_GONE: u32 = WM_APP + 16; // search hits a finished file job deleted or moved: wp = Box<HashSet<PathBuf>>
pub(crate) const WM_PICTURE: u32 = WM_APP + 18; // the shell: a picture that was still being made is there (sh/later.rs)
pub(crate) const WM_IMAGE: u32 = WM_APP + 20; // preview worker -> list: wp = hover seq, lp = HBITMAP
pub(crate) const WM_DESK_RENDER: u32 = WM_APP + 30; // desktop compositor dirty-rect render trigger
pub(crate) const WM_APPS: u32 = WM_APP + 31; // appchooser worker -> window: full list is waiting in inbox
pub(crate) const WM_KEYSTEP: u32 = WM_APP + 32; // appchooser search field -> window: wp = virtual key
pub(crate) const WM_LABEL_FULL: u32 = WM_APP + 40; // thumbnail rename box: wp = Box<(Vec<u16>, usize)> whole name + stem len
pub(crate) const WM_NET: u32 = WM_APP + 41; // network share login worker -> UI: wp = Box<(request, path, result)> (#23)
pub(crate) const WM_DESTHUMB: u32 = WM_APP + 42; // desktop thumbnail worker -> UI: wp = Box<desk_thumbs::ThumbResult> (#1109)
pub(crate) const WM_TAB_DRAG: u32 = WM_APP + 43; // a tab dragged from another explorer is over this window: wp = screen x, lp = screen y; result = insert slot + 1, or 0
pub(crate) const WM_TAB_DRAG_LEAVE: u32 = WM_APP + 44; // that drag left this window
pub(crate) const WM_TAB_MOVE: u32 = WM_APP + 45; // wp = Box<(slot, folder)>: the tab dropped here becomes a tab of this window
pub(crate) const WM_LOOK: u32 = WM_APP + 46; // pictures are missing on screen: tell thumbq.rs which rows those are
pub(crate) const WM_ROWS: u32 = WM_APP + 48; // folder reader -> UI: wp = Box<listing::Answer>
pub(crate) const WM_LINK_MADE: u32 = WM_APP + 49; // worker of the New shortcut dialog -> dialog: wp = Box<Result<file, error text>>
pub(crate) const WM_PREVIEW: u32 = WM_APP + 47; // details preview worker -> pane: picture or icon waiting in PREVIEW_DONE
pub(crate) const WM_THUMB_ICON: u32 = WM_APP + 56; // thumbicons workers -> UI: ready placeholder icons waiting in inbox
pub(crate) const WM_FENCE_PROBE: u32 = WM_APP + 51; // fence hang watchdog -> desktop: answer the liveness probe
pub(crate) const WM_FENCE_RENAME: u32 = WM_APP + 52; // fence menu -> fence: open the inline sheet-name box
pub(crate) const WM_FENCE_EDIT_KILL: u32 = WM_APP + 53; // fence name box lost focus: commit on the next loop turn
pub(crate) const WM_SHELL_TRANSFER: u32 = WM_APP + 54; // background shell copy/move/paste worker -> UI
pub(crate) const WM_DROP_TRANSFER: u32 = WM_APP + 55; // OLE IDropTarget::Drop -> UI (next loop turn so Drop returns immediately)

pub(crate) const WM_SIZE_OPTIONS: u32 = WM_APP + 57; // another Explorer window changed the size cache settings
pub(crate) const WM_SIZE_RESULTS: u32 = WM_APP + 58; // a batch of folder sizes is ready for this generation
pub(crate) const WM_SHELL_BADGES: u32 = WM_APP + 59; // shell associations or overlay images changed: drop badge caches
pub(crate) const WM_PORTABLE_DEVICES: u32 = WM_APP + 60; // background portable device scan -> UI: wp = Box<(u32, Vec<PortableDevice>, Vec<(PathBuf, PortablePidl)>)>

/// Typed handle for a `WM_APP` message whose `WPARAM` carries an owned `Box<T>`.
pub(crate) struct Msg<T> {
    pub(crate) id: u32,
    _payload: PhantomData<fn(T) -> T>,
}

impl<T> Copy for Msg<T> {}
impl<T> Clone for Msg<T> {
    fn clone(&self) -> Self { *self }
}

impl<T> Msg<T> {
    pub(crate) const fn new(id: u32) -> Self {
        Self { id, _payload: PhantomData }
    }

    /// Posts `payload` to `hwnd` in `WPARAM`. Rejects null `hwnd` (which Win32 would post to the calling thread) and
    /// reclaims the allocation on `PostMessageW` failure, returning `Err(payload)`.
    pub(crate) fn post(self, hwnd: isize, payload: T) -> Result<(), T> {
        if hwnd == 0 {
            return Err(payload);
        }
        self.post_with(payload, |id, raw| unsafe { PostMessageW(hwnd as HWND, id, raw, 0) != 0 })
    }

    /// Core delivery seam: boxes `payload`, invokes `send(id, raw)`, and reclaims the box on failure.
    fn post_with<F: FnOnce(u32, usize) -> bool>(self, payload: T, send: F) -> Result<(), T> {
        let raw = Box::into_raw(Box::new(payload));
        if send(self.id, raw as usize) {
            Ok(())
        } else {
            Err(unsafe { *Box::from_raw(raw) })
        }
    }

    /// Reclaims the `Box<T>` posted via `self.post(...)` from the message handler's `WPARAM`.
    ///
    /// # Safety
    /// `raw` must be the exact `WPARAM` delivered by a matching `self.post` call and must be taken once.
    pub(crate) unsafe fn take(self, raw: usize) -> T {
        unsafe { *Box::from_raw(raw as *mut T) }
    }
}

pub(crate) const JOB: Msg<crate::jobs::JobDone> = Msg::new(WM_JOB);
pub(crate) const SHELL_SELECT: Msg<PathBuf> = Msg::new(WM_SHELL_SELECT);
pub(crate) const DIRSIZE: Msg<(u32, String, u64, u64)> = Msg::new(WM_DIRSIZE);
pub(crate) const SELECT: Msg<String> = Msg::new(WM_SELECT);
pub(crate) const TAB: Msg<String> = Msg::new(WM_TAB);
pub(crate) const RENAMED: Msg<(usize, String)> = Msg::new(WM_RENAMED);
pub(crate) const SEARCH: Msg<crate::finding::SearchStep> = Msg::new(WM_SEARCH);
pub(crate) const GONE: Msg<std::collections::HashSet<PathBuf>> = Msg::new(WM_GONE);
pub(crate) const LABEL_FULL: Msg<(Vec<u16>, usize)> = Msg::new(WM_LABEL_FULL);
pub(crate) const NET: Msg<(u32, PathBuf, std::io::Result<()>)> = Msg::new(WM_NET);
pub(crate) const ROWS: Msg<crate::listing::Answer> = Msg::new(WM_ROWS);
pub(crate) const DESTHUMB: Msg<crate::desk_thumbs::ThumbResult> = Msg::new(WM_DESTHUMB);
pub(crate) const LINK_MADE: Msg<Result<PathBuf, String>> = Msg::new(WM_LINK_MADE);
pub(crate) const SHELL_TRANSFER: Msg<crate::actions::ShellTransferDone> = Msg::new(WM_SHELL_TRANSFER);
pub(crate) const DROP_TRANSFER: Msg<crate::actions::DropTransfer> = Msg::new(WM_DROP_TRANSFER);
pub(crate) const PORTABLE_DEVICES: Msg<(u32, Option<crate::sh::PortableScan>)> = Msg::new(WM_PORTABLE_DEVICES);

/// Wrapping generation counter shared between UI state and background workers.
pub(crate) struct Epoch(AtomicU32);

impl Epoch {
    pub(crate) const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    pub(crate) fn current(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }

    pub(crate) fn bump(&self) -> u32 {
        self.0.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
    }

    pub(crate) fn is_live(&self, era: u32) -> bool {
        self.current() == era
    }
}

const RETRY_DELAYS_MS: [u64; 4] = [20, 50, 100, 200];

struct RetryJob {
    hwnd: isize,
    msg: u32,
    is_pending: fn() -> bool,
    on_give_up: fn(bool),
    step: usize,
    due: Instant,
}

struct RetryQueue {
    jobs: Mutex<Vec<RetryJob>>,
    wake: Condvar,
}

fn retry_queue() -> Option<&'static RetryQueue> {
    static RETRY: OnceLock<Option<&'static RetryQueue>> = OnceLock::new();
    *RETRY.get_or_init(|| {
        let q: &'static RetryQueue = Box::leak(Box::new(RetryQueue { jobs: Mutex::new(Vec::new()), wake: Condvar::new() }));
        std::thread::Builder::new().spawn(move || loop {
            let mut ready = Vec::new();
            {
                let mut g = q.jobs.lock().unwrap_or_else(|e| e.into_inner());
                while g.is_empty() { g = q.wake.wait(g).unwrap_or_else(|e| e.into_inner()); }
                let now = Instant::now();
                let next_due = g.iter().map(|j| j.due).min().unwrap_or(now);
                if next_due > now {
                    let _ = q.wake.wait_timeout(g, next_due - now);
                    continue;
                }
                let mut i = 0;
                while i < g.len() {
                    if g[i].due <= now { ready.push(g.swap_remove(i)); } else { i += 1; }
                }
            }
            let mut requeue = Vec::new();
            for mut job in ready {
                if !(job.is_pending)() { continue; }
                if unsafe { IsWindow(job.hwnd as HWND) } == 0 { (job.on_give_up)(true); continue; }
                if unsafe { PostMessageW(job.hwnd as HWND, job.msg, 0, 0) } != 0 { continue; }
                job.step += 1;
                if let Some(&ms) = RETRY_DELAYS_MS.get(job.step) {
                    job.due = Instant::now() + Duration::from_millis(ms);
                    requeue.push(job);
                } else {
                    (job.on_give_up)(unsafe { IsWindow(job.hwnd as HWND) } == 0);
                }
            }
            if !requeue.is_empty() {
                q.jobs.lock().unwrap_or_else(|e| e.into_inner()).extend(requeue);
            }
        }).ok().map(|_| q)
    })
}

/// Posts a coalesced wakeup message `msg` to `hwnd`. On transient failure for a live window, schedules retries on a
/// single shared background worker while `is_pending()` stays true; calls `on_give_up(dead_window)` if it cannot deliver.
pub(crate) fn wake_or_retry(hwnd: isize, msg: u32, is_pending: fn() -> bool, on_give_up: fn(bool)) {
    if hwnd == 0 || unsafe { PostMessageW(hwnd as HWND, msg, 0, 0) } != 0 { return; }
    if unsafe { IsWindow(hwnd as HWND) } == 0 { on_give_up(true); return; }
    let Some(q) = retry_queue() else { on_give_up(false); return; };
    let job = RetryJob { hwnd, msg, is_pending, on_give_up, step: 0, due: Instant::now() + Duration::from_millis(RETRY_DELAYS_MS[0]) };
    q.jobs.lock().unwrap_or_else(|e| e.into_inner()).push(job);
    q.wake.notify_one();
}

/// Shared cap on individually tracked waiting rows per key (`rowicons` & `thumbicons`); above this, collapses to `All`.
pub(crate) const MAX_TRACKED_WAITERS: usize = 64;

enum WaiterSet {
    Rows(HashSet<usize>),
    All,
}

pub(crate) enum TakenWaiters {
    Rows(Vec<usize>),
    All,
}

/// Maps an icon key (`String` extension or `i32` system icon) -> bounded waiting rows (`Rows` up to 64, else `All`).
pub(crate) struct WaiterMap<K>(HashMap<K, WaiterSet>);

impl<K> Default for WaiterMap<K> {
    fn default() -> Self { Self(HashMap::new()) }
}

impl<K: Eq + Hash> WaiterMap<K> {
    pub(crate) fn note(&mut self, key: K, row: usize) {
        let entry = self.0.entry(key).or_insert_with(|| WaiterSet::Rows(HashSet::new()));
        match entry {
            WaiterSet::Rows(set) if set.len() >= MAX_TRACKED_WAITERS && !set.contains(&row) => *entry = WaiterSet::All,
            WaiterSet::Rows(set) => { set.insert(row); }
            WaiterSet::All => {}
        }
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<TakenWaiters> {
        self.0.remove(key).map(|w| match w {
            WaiterSet::All => TakenWaiters::All,
            WaiterSet::Rows(rows) => TakenWaiters::Rows(rows.into_iter().collect()),
        })
    }

    pub(crate) fn take_many(&mut self, keys: &HashSet<K>) -> TakenWaiters {
        let mut out = Vec::new();
        let mut all = false;
        for key in keys {
            match self.0.remove(key) {
                Some(WaiterSet::All) => { all = true; }
                Some(WaiterSet::Rows(rows)) if !all => {
                    if out.len().saturating_add(rows.len()) > MAX_TRACKED_WAITERS * 2 {
                        all = true;
                        out.clear();
                    } else {
                        out.extend(rows);
                    }
                }
                _ => {}
            }
        }
        if all { TakenWaiters::All } else { TakenWaiters::Rows(out) }
    }

    pub(crate) fn clear(&mut self) { self.0.clear(); }
}

/// Active folder listing epoch; bumped on every new listing or window destroy so stale workers drop their results.
pub(crate) static LISTING: Epoch = Epoch::new();
/// Independent of thumbnail refresh: only a navigation supersedes a folder still being opened.
pub(crate) static NETWORK_NAV: Epoch = Epoch::new();
#[cfg(test)]
pub(crate) static LISTING_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(test)]
pub(crate) static NAV_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::{Arc, atomic::AtomicUsize};

    #[test]
    fn wm_app_ids_are_unique() {
        let ids: &[(&str, u32)] = &[
            ("WM_GO", WM_GO),
            ("WM_THUMB", WM_THUMB),
            ("WM_NAV", WM_NAV),
            ("WM_UI", WM_UI),
            ("WM_JOB", WM_JOB),
            ("WM_SHELL_SELECT", WM_SHELL_SELECT),
            ("WM_SIZE_WATCH", WM_SIZE_WATCH),
            ("WM_DIRSIZE", WM_DIRSIZE),
            ("WM_SELECT", WM_SELECT),
            ("WM_DESKCHANGED", WM_DESKCHANGED),
            ("WM_TAB", WM_TAB),
            ("WM_RETRY", WM_RETRY),
            ("WM_CLIPCUE", WM_CLIPCUE),
            ("WM_RENAMED", WM_RENAMED),
            ("WM_SEARCH", WM_SEARCH),
            ("WM_GONE", WM_GONE),
            ("WM_PICTURE", WM_PICTURE),
            ("WM_IMAGE", WM_IMAGE),
            ("WM_DESK_RENDER", WM_DESK_RENDER),
            ("WM_APPS", WM_APPS),
            ("WM_KEYSTEP", WM_KEYSTEP),
            ("WM_LABEL_FULL", WM_LABEL_FULL),
            ("WM_NET", WM_NET),
            ("WM_DESTHUMB", WM_DESTHUMB),
            ("WM_TAB_DRAG", WM_TAB_DRAG),
            ("WM_TAB_DRAG_LEAVE", WM_TAB_DRAG_LEAVE),
            ("WM_TAB_MOVE", WM_TAB_MOVE),
            ("WM_LOOK", WM_LOOK),
            ("WM_PREVIEW", WM_PREVIEW),
            ("WM_FENCE_PROBE", WM_FENCE_PROBE),
            ("WM_FENCE_RENAME", WM_FENCE_RENAME),
            ("WM_FENCE_EDIT_KILL", WM_FENCE_EDIT_KILL),
            ("WM_SHELL_TRANSFER", WM_SHELL_TRANSFER),
            ("WM_DROP_TRANSFER", WM_DROP_TRANSFER),
            ("WM_ROWS", WM_ROWS),
            ("WM_LINK_MADE", WM_LINK_MADE),
            ("WM_THUMB_ICON", WM_THUMB_ICON),
            ("WM_SIZE_OPTIONS", WM_SIZE_OPTIONS),
            ("WM_SIZE_RESULTS", WM_SIZE_RESULTS),
            ("WM_SHELL_BADGES", WM_SHELL_BADGES),
            ("WM_PORTABLE_DEVICES", WM_PORTABLE_DEVICES),
        ];
        let mut seen = HashSet::new();
        for &(name, id) in ids {
            assert!((WM_APP..0xC000).contains(&id), "{name} ({id:#x}) is outside the WM_APP range");
            assert!(seen.insert(id), "duplicate WM_APP id {id:#x} for {name}");
        }
    }

    #[test]
    fn msg_post_and_take_round_trips() {
        let mut delivered = None;
        let res = SELECT.post_with("hello.txt".to_string(), |id, raw| {
            delivered = Some((id, raw));
            true
        });
        assert!(res.is_ok());
        let (id, raw) = delivered.expect("sink should receive message");
        assert_eq!(id, WM_SELECT);
        let got = unsafe { SELECT.take(raw) };
        assert_eq!(got, "hello.txt");
    }

    #[test]
    fn msg_post_failure_reclaims_payload_without_leak() {
        struct DropCount(Arc<AtomicUsize>);
        impl Drop for DropCount {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let drops = Arc::new(AtomicUsize::new(0));
        let msg: Msg<DropCount> = Msg::new(WM_APP + 99);
        let res = msg.post_with(DropCount(drops.clone()), |_, _| false);
        assert!(res.is_err());
        assert_eq!(drops.load(Ordering::Relaxed), 0);
        drop(res);
        assert_eq!(drops.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn msg_post_rejects_null_hwnd_and_reclaims_payload() {
        let res = SELECT.post(0, "never-leaked.txt".to_string());
        assert_eq!(res.unwrap_err(), "never-leaked.txt");
    }

    #[test]
    fn epoch_bump_invalidates_prior_era() {
        let epoch = Epoch::new();
        let e0 = epoch.current();
        assert!(epoch.is_live(e0));
        let e1 = epoch.bump();
        assert_ne!(e0, e1);
        assert!(!epoch.is_live(e0));
        assert!(epoch.is_live(e1));
    }

    #[test]
    fn waiter_map_collapses_large_scrolled_sets_to_all_and_keeps_small_sets_exact() {
        let mut wm = WaiterMap::<i32>::default();
        for i in 0..5_000 { wm.note(7, i); }
        assert!(matches!(wm.take_many(&[7].into()), TakenWaiters::All));
        wm.note(9, 1);
        wm.note(9, 2);
        let TakenWaiters::Rows(mut rows) = wm.take_many(&[9].into()) else { panic!("expected Rows") };
        rows.sort_unstable();
        assert_eq!(rows, [1, 2]);
        wm.note(11, 4);
        assert!(matches!(wm.remove(&11), Some(TakenWaiters::Rows(r)) if r == [4]));
    }
}
