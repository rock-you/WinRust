//! Hybrid watcher for `%LOCALAPPDATA%\Microsoft\Windows\Notifications`: `ReadDirectoryChangesW` plus a
//! stat-only `HEARTBEAT_MS` `stamp()` fallback (catches open-handle NTFS WAL appends without waking `WpnUserService`),
//! explicit trailing retry via `WAKE_EVT`, overflow handling, and metadata-only timing logs.

use crate::notif_state::{PollOutcome, ReadStats, Stamp, stamp};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects};

pub(crate) const DEBOUNCE_MS: u64 = 25;
pub(crate) const MAX_DEBOUNCE_MS: u64 = 80;
pub(crate) const HEARTBEAT_MS: u32 = 250;
const LOG_MAX_BYTES: u64 = 128 * 1024;
const WATCH_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;

struct EvtHandle(usize);
impl Drop for EvtHandle { fn drop(&mut self) { if self.0 != 0 { unsafe { CloseHandle(self.0 as HANDLE) }; } } }

static STARTED: AtomicBool = AtomicBool::new(false);
static STOP_EVT: Mutex<Option<Arc<EvtHandle>>> = Mutex::new(None);
static WAKE_EVT: Mutex<Option<Arc<EvtHandle>>> = Mutex::new(None);
static LOG_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn is_wpn_db_name(name: &str) -> bool {
    let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
    base.eq_ignore_ascii_case("wpndatabase.db") || base.eq_ignore_ascii_case("wpndatabase.db-wal")
}

/// Pure helper: `got == 0` signals `ReadDirectoryChangesW` buffer overflow and must still trigger a refresh.
pub(crate) fn should_record_io_event(done: bool, got: u32, buf: &[u8]) -> bool {
    done && (got == 0 || buffer_hits_wpn(&buf[..got.min(buf.len() as u32) as usize]))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Debounce { first_at: Option<Instant>, last_at: Option<Instant> }

impl Debounce {
    pub(crate) fn record(&mut self, now: Instant) { if self.first_at.is_none() { self.first_at = Some(now); } self.last_at = Some(now); }
    pub(crate) fn remaining_ms(&self, now: Instant) -> Option<u32> {
        let (first, last) = (self.first_at?, self.last_at?);
        let due = (last + Duration::from_millis(DEBOUNCE_MS)).min(first + Duration::from_millis(MAX_DEBOUNCE_MS));
        Some(due.saturating_duration_since(now).as_millis() as u32)
    }
    pub(crate) fn take_due(&mut self, now: Instant) -> bool { if self.remaining_ms(now) == Some(0) { *self = Self::default(); true } else { false } }
    pub(crate) fn first_instant(&self) -> Option<Instant> { self.first_at }
}

/// Pure wait-timeout selector: honors debounce, trailing retry deadline, or active stat-only heartbeat.
pub(crate) fn next_wait_ms(now: Instant, deb_rem: Option<u32>, retry_at: Option<Instant>, active: bool) -> u32 {
    if let Some(d) = deb_rem { return d; }
    if let Some(at) = retry_at { return at.saturating_duration_since(now).as_millis() as u32; }
    if active { HEARTBEAT_MS } else { u32::MAX }
}

/// Strict metadata-only record: NEVER includes app names, titles, bodies, AUMIDs, or notification IDs.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TimingMeta {
    pub(crate) src: &'static str, pub(crate) delta_ms: u64, pub(crate) stats: ReadStats, pub(crate) fresh: usize,
    pub(crate) access_ok: bool, pub(crate) tray_present: bool, pub(crate) tray_visible: bool, pub(crate) shell_explorer: bool, pub(crate) native_toast_host: bool,
    pub(crate) quns: i32, pub(crate) quiet: bool, pub(crate) fullscreen: bool, pub(crate) pop: bool, pub(crate) shown: bool,
    pub(crate) retry: bool, pub(crate) busy_skip: u32, pub(crate) gap_skip: u32,
}

pub(crate) fn format_timing_line(ts_ms: u128, m: &TimingMeta) -> String {
    let hr = m.stats.read_err_hr.map_or_else(|| "0".to_string(), |v| format!("0x{v:x}"));
    format!(
        "ts_ms={ts_ms} src={} delta_ms={} raw={} listed={} cached={} drop={} drop_vis={} drop_bind={} drop_empty={} drop_err={} hr={hr} fresh={} access={} up={} vis={} shell_exp={} native_host={} quns={} quiet={} fs={} pop={} shown={} retry={} bskip={} gskip={}\n",
        m.src, m.delta_ms, m.stats.raw, m.stats.listed, m.stats.cached, m.stats.drop_total(),
        m.stats.drop_visual, m.stats.drop_binding, m.stats.drop_empty, m.stats.drop_err,
        m.fresh, u8::from(m.access_ok), u8::from(m.tray_present), u8::from(m.tray_visible),
        u8::from(m.shell_explorer), u8::from(m.native_toast_host), m.quns, u8::from(m.quiet), u8::from(m.fullscreen),
        u8::from(m.pop), u8::from(m.shown), u8::from(m.retry), m.busy_skip, m.gap_skip,
    )
}

pub(crate) fn write_timing_log(m: &TimingMeta) {
    let Some(root) = std::env::var_os("LOCALAPPDATA") else { return };
    let path = PathBuf::from(root).join("WinRust").join("notify-timing.log");
    let ts_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let line = format_timing_line(ts_ms, m);
    let Ok(_g) = LOG_LOCK.lock() else { return };
    // the user can turn this folder into a junction: with the bar's rights the rename would move their file into a system folder
    let _ = winrust_common::launch::with_user_rights(|| append_rotating(&path, line.as_bytes()));
}

fn append_rotating(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    if fs::metadata(path).is_ok_and(|md| md.len().saturating_add(bytes.len() as u64) > LOG_MAX_BYTES) {
        let backup = path.with_extension("log.1");
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(path, &backup);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) { let _ = f.write_all(bytes); }
}

fn wpn_dir() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Notifications");
    p.is_dir().then_some(p)
}
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn buffer_hits_wpn(buf: &[u8]) -> bool {
    let mut off = 0usize;
    while off + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= buf.len() {
        let info = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const FILE_NOTIFY_INFORMATION) };
        let (bytes, name_off) = (info.FileNameLength as usize, off + std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName));
        if bytes > 0 && name_off + bytes <= buf.len() {
            let units: Vec<u16> = buf[name_off..name_off + bytes].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            if is_wpn_db_name(&String::from_utf16_lossy(&units)) { return true; }
        }
        if info.NextEntryOffset == 0 { break; }
        let next = off.saturating_add(info.NextEntryOffset as usize);
        if next <= off { break; }
        off = next;
    }
    false
}

pub(crate) fn wake() {
    if let Ok(slot) = WAKE_EVT.lock() && let Some(evt) = slot.as_ref() { unsafe { SetEvent(evt.0 as HANDLE) }; }
}

pub(crate) fn ensure_started() {
    if STARTED.swap(true, Relaxed) { return; }
    let Some(dir) = wpn_dir() else { STARTED.store(false, Relaxed); return; };
    let (raw_stop, raw_wake) = unsafe { (CreateEventW(null(), 1, 0, null()), CreateEventW(null(), 1, 0, null())) };
    if raw_stop.is_null() || raw_wake.is_null() {
        if !raw_stop.is_null() { unsafe { CloseHandle(raw_stop) }; }
        if !raw_wake.is_null() { unsafe { CloseHandle(raw_wake) }; }
        STARTED.store(false, Relaxed); return;
    }
    let (stop_evt, wake_evt) = (Arc::new(EvtHandle(raw_stop as usize)), Arc::new(EvtHandle(raw_wake as usize)));
    if let Ok(mut s) = STOP_EVT.lock() { *s = Some(Arc::clone(&stop_evt)); }
    if let Ok(mut w) = WAKE_EVT.lock() { *w = Some(Arc::clone(&wake_evt)); }
    if !crate::shared::spawn(move || unsafe { watch_loop(dir, stop_evt, wake_evt) }) {
        if let Ok(mut s) = STOP_EVT.lock() { *s = None; }
        if let Ok(mut w) = WAKE_EVT.lock() { *w = None; }
        STARTED.store(false, Relaxed);
    }
}

pub(crate) fn stop() {
    if let Ok(mut s) = STOP_EVT.lock() && let Some(e) = s.take() { unsafe { SetEvent(e.0 as HANDLE) }; }
    if let Ok(mut w) = WAKE_EVT.lock() { *w = None; }
    STARTED.store(false, Relaxed);
}

fn dispatch_poll(first: Option<Instant>, retry_at: &mut Option<Instant>, retry_first: &mut Option<Instant>) {
    match crate::notif::poll_from_watcher(first) {
        PollOutcome::Started | PollOutcome::Disabled => { *retry_at = None; *retry_first = None; }
        PollOutcome::Deferred { retry_in_ms, first } => { *retry_first = Some(first); *retry_at = Some(Instant::now() + Duration::from_millis(retry_in_ms as u64)); }
    }
}

unsafe fn watch_loop(dir: PathBuf, stop_evt: Arc<EvtHandle>, wake_evt: Arc<EvtHandle>) {
    let wdir = wide(&dir.to_string_lossy());
    let dh = CreateFileW(wdir.as_ptr(), FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, null_mut());
    if dh == INVALID_HANDLE_VALUE || dh.is_null() {
        write_timing_log(&TimingMeta { src: "watch_open_err", stats: ReadStats { read_err_hr: Some(GetLastError()), ..ReadStats::default() }, ..TimingMeta::default() });
        std::thread::sleep(Duration::from_secs(5)); STARTED.store(false, Relaxed); return;
    }
    let io_evt = CreateEventW(null(), 1, 0, null());
    if io_evt.is_null() { CloseHandle(dh); STARTED.store(false, Relaxed); return; }
    let (mut buf, mut debounce, mut last_stamp): ([u8; 4096], Debounce, Stamp) = ([0u8; 4096], Debounce::default(), stamp());
    let (mut retry_at, mut retry_first): (Option<Instant>, Option<Instant>) = (None, None);
    let handles = [stop_evt.0 as HANDLE, wake_evt.0 as HANDLE, io_evt];
    loop {
        ResetEvent(io_evt);
        let mut ov: OVERLAPPED = std::mem::zeroed();
        ov.hEvent = io_evt;
        let mut bytes_out = 0u32;
        let ok = ReadDirectoryChangesW(dh, buf.as_mut_ptr() as _, buf.len() as u32, 0, WATCH_FILTER, &mut bytes_out, &mut ov, None);
        if ok == 0 && GetLastError() != ERROR_IO_PENDING {
            write_timing_log(&TimingMeta { src: "watch_rdc_err", stats: ReadStats { read_err_hr: Some(GetLastError()), ..ReadStats::default() }, ..TimingMeta::default() });
            std::thread::sleep(Duration::from_secs(5)); break;
        }
        loop {
            let now = Instant::now();
            let res = WaitForMultipleObjects(3, handles.as_ptr(), 0, next_wait_ms(now, debounce.remaining_ms(now), retry_at, crate::notif::watcher_active()));
            if res == WAIT_OBJECT_0 {
                CancelIoEx(dh, &ov); let _ = GetOverlappedResult(dh, &ov, &mut bytes_out, 1);
                CloseHandle(io_evt); CloseHandle(dh); return;
            }
            if res == WAIT_OBJECT_0 + 1 {
                ResetEvent(wake_evt.0 as HANDLE);
                if crate::notif::watcher_dirty() || retry_at.is_some() { dispatch_poll(retry_first, &mut retry_at, &mut retry_first); }
                continue;
            }
            if res == WAIT_OBJECT_0 + 2 {
                let mut got = 0u32;
                if should_record_io_event(GetOverlappedResult(dh, &ov, &mut got, 0) != 0, got, &buf) { last_stamp = stamp(); debounce.record(Instant::now()); }
                break; // re-arm ReadDirectoryChangesW immediately
            }
            let now = Instant::now();
            let first = debounce.first_instant();
            if debounce.take_due(now) { dispatch_poll(first, &mut retry_at, &mut retry_first); }
            else if retry_at.is_some_and(|at| now >= at) { dispatch_poll(retry_first, &mut retry_at, &mut retry_first); }
            else if crate::notif::watcher_active() { let cur = stamp(); if cur != last_stamp { last_stamp = cur; dispatch_poll(Some(now), &mut retry_at, &mut retry_first); } }
        }
    }
    CloseHandle(io_evt); CloseHandle(dh); STARTED.store(false, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wpndatabase_filter_and_overflow_detection() {
        assert!(is_wpn_db_name("wpndatabase.db") && is_wpn_db_name("WPNDatabase.DB-WAL") && !is_wpn_db_name("wpndatabase.db-shm"));
        assert!(is_wpn_db_name(r"C:\Users\x\Notifications\wpndatabase.db-wal"));
        assert!(should_record_io_event(true, 0, &[]) && !should_record_io_event(false, 0, &[]));
    }

    #[test]
    fn debounce_coalesces_bursts_and_caps_latency() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        assert_eq!(d.remaining_ms(t0), None);
        d.record(t0); assert_eq!(d.remaining_ms(t0), Some(DEBOUNCE_MS as u32));
        d.record(t0 + Duration::from_millis(20)); assert_eq!(d.remaining_ms(t0 + Duration::from_millis(30)), Some(15));
        assert!(!d.take_due(t0 + Duration::from_millis(40)));
        d.record(t0 + Duration::from_millis(65)); assert!(d.take_due(t0 + Duration::from_millis(80)));
        assert_eq!(next_wait_ms(t0, None, None, true), HEARTBEAT_MS);
        assert_eq!(next_wait_ms(t0, None, None, false), u32::MAX);
        assert_eq!(next_wait_ms(t0, None, Some(t0 + Duration::from_millis(75)), true), 75);
    }

    #[test]
    fn timing_log_format_contains_only_metadata_and_no_private_fields() {
        let meta = TimingMeta {
            src: "watcher", delta_ms: 84, stats: ReadStats { raw: 5, listed: 4, cached: 3, drop_empty: 1, ..ReadStats::default() },
            fresh: 1, access_ok: true, native_toast_host: true, quns: 5, pop: true, shown: true, retry: true, busy_skip: 1, ..TimingMeta::default()
        };
        let line = format_timing_line(123456, &meta);
        assert!(line.contains("raw=5 listed=4 cached=3 drop=1 drop_vis=0 drop_bind=0 drop_empty=1 drop_err=0 hr=0 "));
        assert!(line.contains("shell_exp=0 native_host=1 quns=5 "));
        assert!(line.contains("retry=1 bskip=1 gskip=0\n"));
        for forbidden in ["title", "body", "app=", "aumid", "id=", "Discord", "Alex"] { assert!(!line.contains(forbidden)); }
    }
}
