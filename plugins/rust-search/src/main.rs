// rs [-d X] <term>...   search file names on an NTFS volume (reads the MFT; needs an admin shell).
// rs [-d X] page:2 <term>...   next 100 filename matches per drive (also accepted by the service).
// rs [-d X] --serve     keep the index in memory, follow the USN journal, answer queries over a named pipe.
// `rs text:<phrase> [*.ext] [C:\folder]` searches inside files (needs the server).
// With a server running, `rs <term>` answers in milliseconds; without one it scans the volume itself.
// rs --install / --uninstall   (admin) run the server at every boot as a SYSTEM scheduled task.
use std::{
    collections::{BinaryHeap, HashMap},
    env,
    fs::{self, File},
    io::{self, Read, Write},
    mem::{size_of, ManuallyDrop},
    os::windows::io::FromRawHandle,
    path::PathBuf,
    ptr,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
mod common;
mod content;
mod mcp;
mod watch;
use common::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
// up_content: the upstream service-free content search (common/src/content.rs); the plugin's own
// paths-based one is the local `mod content` below, and both are used.
use winrust_common::content::{self as up_content, LIST};
use winrust_common::search::{Exclude, REQUEST_MAX, ask_excluding, excludes, is_launchable_ext, parse_excludes, path_tier, strip_app_ext};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES},
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Ioctl::*, Pipes::*},
};

/// Compact file index. A file's slot is its MFT record number (the low 48 bits of the FRN; the sequence
/// number is dropped), so lookup is a plain Vec index. Names live in one byte arena instead of one
/// String each. ~12 bytes per slot + the name bytes, about a third of a HashMap<u64, (u64, String)>.
#[derive(Clone, Copy, Default)]
#[repr(C, packed(2))] // 10 bytes, not 12: ~3 MB less per 1.6 M slots (the snapshot file keeps its 12-byte slots)
struct Ent {
    parent: u32, // parent's record number
    off: u32,    // name offset in the arena
    len: u16,    // name length in bytes; 0 = slot unused
}

const _: () = assert!(size_of::<Ent>() == 10);

#[derive(Default)]
struct Index {
    ents: Vec<Ent>,
    arena: Vec<u8>,
    live: usize,
    garbage: usize, // arena bytes owned by deleted/renamed entries
}

const MAGIC: &[u8; 8] = b"RSIDX001";
const REC_MASK: u64 = (1 << 48) - 1;
const MAX_REC: usize = 1 << 28; // ignore absurd record numbers rather than allocating for them

impl Index {
    fn new() -> Self {
        Self::default()
    }

    fn len(&self) -> usize {
        self.live
    }

    fn insert(&mut self, frn: u64, parent: u64, name: &str) {
        let rec = (frn & REC_MASK) as usize;
        if rec >= MAX_REC || name.len() > u16::MAX as usize {
            return;
        }
        if rec >= self.ents.len() {
            // grow in fixed chunks: after shrink() a doubling Vec would double the whole index
            if rec >= self.ents.capacity() {
                self.ents.reserve_exact(rec + 1 - self.ents.len() + (1 << 16));
            }
            self.ents.resize(rec + 1, Ent::default());
        }
        let old = self.ents[rec].len as usize;
        if old > 0 {
            self.garbage += old;
        } else {
            self.live += 1;
        }
        if self.arena.capacity() - self.arena.len() < name.len() {
            self.arena.reserve_exact(1 << 20);
        }
        let off = self.arena.len() as u32;
        self.arena.extend_from_slice(name.as_bytes());
        self.ents[rec] = Ent { parent: (parent & REC_MASK) as u32, off, len: name.len() as u16 };
        // a dead name is kept until it is an eighth of the arena (was a third: ~4 MB held for nothing on a busy disk)
        if self.garbage > (2 << 20) && self.garbage * 8 > self.arena.len() {
            self.compact();
        }
    }

    fn remove(&mut self, frn: u64) {
        if let Some(e) = self.ents.get_mut((frn & REC_MASK) as usize) {
            if e.len > 0 {
                self.garbage += e.len as usize;
                e.len = 0;
                self.live -= 1;
            }
        }
    }

    fn name(&self, e: &Ent) -> &str {
        // SAFETY: the arena only ever receives bytes of a &str, and (off, len) always span one whole name.
        unsafe { std::str::from_utf8_unchecked(&self.arena[e.off as usize..e.off as usize + e.len as usize]) }
    }

    /// (parent record, name) of a live record.
    fn get(&self, rec: u32) -> Option<(u32, &str)> {
        self.ents.get(rec as usize).filter(|e| e.len > 0).map(|e| (e.parent, self.name(e)))
    }

    /// `f(record number, name)` over every live entry, split across all cores; results keep record order.
    fn par_filter_map<T: Send>(&self, f: impl Fn(u32, &str) -> Option<T> + Sync) -> Vec<T> {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
        let chunk = self.ents.len().div_ceil(threads).max(1);
        std::thread::scope(|s| {
            let f = &f;
            let jobs: Vec<_> = self
                .ents
                .chunks(chunk)
                .enumerate()
                .map(|(ci, c)| {
                    s.spawn(move || {
                        let live = c.iter().enumerate().filter(|(_, e)| e.len > 0);
                        live.filter_map(|(i, e)| f((ci * chunk + i) as u32, self.name(e))).collect::<Vec<T>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        })
    }

    /// A hit outside its chunk's best CAND cannot be in the global best CAND either.
    /// Count every match, but keep only a bounded heap per worker even for a one-letter query.
    fn candidates(&self, terms: &[String]) -> (Vec<Hit>, usize) {
        let ascii_terms = terms.iter().all(|t| t.is_ascii());
        let pinyin_on = winrust_common::config::load().search.enable_pinyin;
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
        let chunk = self.ents.len().div_ceil(threads).max(1);
        std::thread::scope(|s| {
            let jobs: Vec<_> = self
                .ents
                .chunks(chunk)
                .enumerate()
                .map(|(ci, c)| {
                    s.spawn(move || {
                        let mut best = BinaryHeap::new();
                        let mut total = 0;
                        for (i, e) in c.iter().enumerate().filter(|(_, e)| e.len > 0) {
                            let rec = (ci * chunk + i) as u32;
                            let Some(hit) = name_hit(self.name(e), rec, terms, ascii_terms, pinyin_on) else { continue };
                            total += 1;
                            if best.len() < CAND {
                                best.push(hit);
                            } else if hit < *best.peek().unwrap() {
                                *best.peek_mut().unwrap() = hit;
                            }
                        }
                        (best, total)
                    })
                })
                .collect();
            let mut hits = Vec::new();
            let mut total = 0;
            for job in jobs {
                let (best, count) = job.join().unwrap();
                hits.extend(best);
                total += count;
            }
            if hits.len() > CAND {
                hits.select_nth_unstable(CAND - 1);
                hits.truncate(CAND);
            }
            (hits, total)
        })
    }

    fn compact(&mut self) {
        let mut arena = Vec::with_capacity(self.arena.len() - self.garbage);
        for e in self.ents.iter_mut().filter(|e| e.len > 0) {
            let s = e.off as usize;
            let off = arena.len() as u32;
            arena.extend_from_slice(&self.arena[s..s + e.len as usize]);
            e.off = off;
        }
        self.arena = arena;
        self.garbage = 0;
    }

    /// Snapshot file: header, then the slots, then the name arena. `jid`/`usn` = the journal position the
    /// snapshot is consistent with, so a later run can replay only what changed since.
    fn write_to(&self, w: &mut impl Write, jid: u64, usn: i64) -> io::Result<()> {
        w.write_all(MAGIC)?;
        for v in [jid, usn as u64, self.ents.len() as u64, self.arena.len() as u64, self.live as u64] {
            w.write_all(&v.to_le_bytes())?;
        }
        for e in &self.ents {
            w.write_all(&e.parent.to_le_bytes())?;
            w.write_all(&e.off.to_le_bytes())?;
            w.write_all(&e.len.to_le_bytes())?;
            w.write_all(&[0, 0])?;
        }
        w.write_all(&self.arena)
    }

    /// Inverse of write_to. None for anything that is not a fully consistent snapshot: the arena is read
    /// back through `from_utf8_unchecked`, so every live name is re-validated here.
    fn read_from(b: &[u8]) -> Option<(Index, u64, i64)> {
        const HEADER: usize = 8 + 5 * 8;
        if b.len() < HEADER || &b[..8] != MAGIC {
            return None;
        }
        let num = |i: usize| u64::from_le_bytes(b[8 + i * 8..16 + i * 8].try_into().unwrap());
        let (jid, usn, n_ents, arena_len, live) = (num(0), num(1) as i64, num(2) as usize, num(3) as usize, num(4) as usize);
        if n_ents > MAX_REC || b.len() != HEADER + n_ents * 12 + arena_len {
            return None;
        }
        let arena = b[HEADER + n_ents * 12..].to_vec();
        let (mut ents, mut seen, mut used) = (Vec::with_capacity(n_ents), 0usize, 0usize);
        for c in b[HEADER..HEADER + n_ents * 12].as_chunks::<12>().0 {
            let e = Ent { parent: u32::from_le_bytes(c[0..4].try_into().unwrap()), off: u32::from_le_bytes(c[4..8].try_into().unwrap()), len: u16::from_le_bytes(c[8..10].try_into().unwrap()) };
            if e.len > 0 {
                let name = arena.get(e.off as usize..e.off as usize + e.len as usize)?;
                std::str::from_utf8(name).ok()?;
                seen += 1;
                used += e.len as usize;
            }
            ents.push(e);
        }
        (seen == live).then(|| (Index { ents, arena, live, garbage: arena_len.saturating_sub(used) }, jid, usn))
    }

    /// Drop the slack left by growth; call once after the initial scan.
    fn shrink(&mut self) {
        self.compact();
        self.ents.shrink_to_fit();
        self.arena.shrink_to_fit();
    }
}
const SHOW: usize = 100;

fn open_volume(drive: char) -> Result<HANDLE, String> {
    let path: Vec<u16> = format!("\\\\.\\{drive}:").encode_utf16().chain([0]).collect();
    let h = unsafe {
        CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, ptr::null(), OPEN_EXISTING, 0, ptr::null_mut())
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(winrust_common::tf!(
            "cannot open {drive}: (error {}). Run from an elevated (admin) shell; volume must be NTFS.",
            "cannot open {drive}: (error {}). Run from an elevated (admin) shell; volume must be NTFS.",
            tw: "無法開啟 {drive}:（錯誤 {}）。請以系統管理員身分執行，並確認磁碟區使用 NTFS。",
            unsafe { GetLastError() }
        ));
    }
    Ok(h)
}

/// Calls f(frn, parent frn, reason, name) for each USN_RECORD_V2 in an ioctl reply (first 8 bytes = next cursor).
fn records(b: &[u8], mut f: impl FnMut(u64, u64, u32, String)) {
    let mut off = 8;
    while off + 60 <= b.len() {
        let r = &b[off..];
        let len = u32::from_le_bytes(r[0..4].try_into().unwrap()) as usize;
        if len == 0 || u16::from_le_bytes(r[4..6].try_into().unwrap()) != 2 {
            break; // only V2 (NTFS)
        }
        let frn = u64::from_le_bytes(r[8..16].try_into().unwrap());
        let parent = u64::from_le_bytes(r[16..24].try_into().unwrap());
        let reason = u32::from_le_bytes(r[40..44].try_into().unwrap());
        let nlen = u16::from_le_bytes(r[56..58].try_into().unwrap()) as usize;
        let noff = u16::from_le_bytes(r[58..60].try_into().unwrap()) as usize;
        let name: Vec<u16> = r[noff..noff + nlen].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        f(frn, parent, reason, String::from_utf16_lossy(&name));
        off += len;
    }
}

fn scan(h: HANDLE) -> Result<Index, String> {
    let mut idx = Index::new();
    let mut med = MFT_ENUM_DATA_V0 { StartFileReferenceNumber: 0, LowUsn: 0, HighUsn: i64::MAX };
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let mut n = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                h,
                FSCTL_ENUM_USN_DATA,
                &med as *const _ as _,
                size_of::<MFT_ENUM_DATA_V0>() as u32,
                buf.as_mut_ptr() as _,
                buf.len() as u32,
                &mut n,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            let e = unsafe { GetLastError() };
            return if e == ERROR_HANDLE_EOF {
                idx.shrink();
                Ok(idx)
            } else { Err(winrust_common::tf!("FSCTL_ENUM_USN_DATA failed (error {e})", "FSCTL_ENUM_USN_DATA failed (error {e})", tw: "FSCTL_ENUM_USN_DATA 失敗（錯誤 {e}）")) };
        }
        let b = &buf[..n as usize];
        med.StartFileReferenceNumber = u64::from_le_bytes(b[..8].try_into().unwrap());
        records(b, |frn, parent, _, name| {
            idx.insert(frn, parent, &name);
        });
    }
}

fn journal(h: HANDLE) -> Result<USN_JOURNAL_DATA_V0, String> {
    let mut j: USN_JOURNAL_DATA_V0 = unsafe { std::mem::zeroed() };
    let mut n = 0u32;
    let query = |j: &mut USN_JOURNAL_DATA_V0, n: &mut u32| unsafe {
        DeviceIoControl(h, FSCTL_QUERY_USN_JOURNAL, ptr::null(), 0, j as *mut _ as _, size_of::<USN_JOURNAL_DATA_V0>() as u32, n, ptr::null_mut()) != 0
    };
    if query(&mut j, &mut n) {
        return Ok(j);
    }
    let err = unsafe { GetLastError() };
    if err != ERROR_JOURNAL_NOT_ACTIVE {
        return Err(winrust_common::tf!("USN journal not available (error {err})", "USN journal not available (error {err})", tw: "無法使用 USN 變更日誌（錯誤 {err}）"));
    }
    // A drive nobody asked for one yet (a games or data disk) has none and the search used to give up on it. Made with
    // Windows' own default size (32 MB, grown 8 MB at a time), as its indexer would; nothing else on the drive changes.
    let create = CREATE_USN_JOURNAL_DATA { MaximumSize: 32 << 20, AllocationDelta: 8 << 20 };
    let made = unsafe { DeviceIoControl(h, FSCTL_CREATE_USN_JOURNAL, &create as *const _ as _, size_of::<CREATE_USN_JOURNAL_DATA>() as u32, ptr::null_mut(), 0, &mut n, ptr::null_mut()) != 0 };
    if !made || !query(&mut j, &mut n) {
        return Err(winrust_common::tf!("USN journal not available and could not be made (error {})", "USN journal not available and could not be made (error {})", tw: "無法使用或建立 USN 變更日誌（錯誤 {}）", unsafe { GetLastError() }));
    }
    Ok(j)
}

/// The live index plus the journal position it is consistent with. Index and position change together
/// under one lock, so a snapshot taken under that lock can always be resumed from `usn`.
struct Shared {
    idx: Index,
    jid: u64,
    usn: i64,
    dirty: bool, // changed since the last snapshot
    sleeping: bool,
}

static LAST_QUERY_SECS: AtomicU64 = AtomicU64::new(0);

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Applies journal changes to the shared index. Returns only when the journal can no longer be followed.
fn tail(drive: char, sh: &Mutex<Shared>) {
    let h = match open_volume(drive) {
        Ok(h) => h,
        Err(e) => return eprintln!("{e}"),
    };
    let mask = USN_REASON_FILE_CREATE | USN_REASON_FILE_DELETE | USN_REASON_RENAME_NEW_NAME;
    let mut buf = vec![0u8; 1 << 16];
    let (jid, mut usn) = {
        let g = sh.lock().unwrap();
        (g.jid, g.usn)
    };
    loop {
        let rd = READ_USN_JOURNAL_DATA_V0 { StartUsn: usn, ReasonMask: mask, ReturnOnlyOnClose: 0, Timeout: 1, BytesToWaitFor: 1, UsnJournalID: jid };
        let mut n = 0u32;
        let ok = unsafe {
            DeviceIoControl(h, FSCTL_READ_USN_JOURNAL, &rd as *const _ as _, size_of::<READ_USN_JOURNAL_DATA_V0>() as u32, buf.as_mut_ptr() as _, buf.len() as u32, &mut n, ptr::null_mut())
        };
        if ok == 0 {
            eprintln!("{}", winrust_common::tf!("journal read failed (error {}); rebuilding the index", "journal read failed (error {}); rebuilding the index", tw: "無法讀取變更日誌（錯誤 {}），正在重建索引", unsafe { GetLastError() }));
            unsafe { CloseHandle(h) };
            return;
        }
        let b = &buf[..n as usize];
        usn = i64::from_le_bytes(b[..8].try_into().unwrap());
        let mut g = sh.lock().unwrap();
        if !g.sleeping && b.len() > 8 {
            records(b, |frn, parent, reason, name| {
                if reason & USN_REASON_FILE_DELETE != 0 {
                    g.idx.remove(frn);
                } else {
                    g.idx.insert(frn, parent, &name);
                }
            });
            g.dirty = true;
        }
        g.usn = usn;
    }
}

fn next_backoff(cur_secs: u64, ran: Duration) -> u64 {
    if ran >= Duration::from_secs(60) { 15 } else { (cur_secs * 2).min(120) }
}

/// Keeps the index current for as long as the process lives: follow the journal, and when that is no
/// longer possible (journal wrapped past us, recreated, volume remounted) index from scratch and go on.
fn maintain(drive: char, sh: Arc<Mutex<Shared>>) {
    let mut backoff = 15u64;
    loop {
        let t0 = Instant::now();
        tail(drive, &sh);
        backoff = next_backoff(backoff, t0.elapsed());
        thread::sleep(Duration::from_secs(backoff)); // never spin or hammer a resetting disk
        loop {
            match open_volume(drive).and_then(|h| {
                // cursor first, then scan: nothing is missed
                let r = journal(h).and_then(|j| scan(h).map(|idx| (idx, j)));
                unsafe { CloseHandle(h) };
                r
            }) {
                Ok((idx, j)) => {
                    *sh.lock().unwrap() = Shared { idx, jid: j.UsnJournalID, usn: j.NextUsn, dirty: true, sleeping: false };
                    eprintln!("{}", winrust_common::t!("index rebuilt", "index rebuilt", tw: "已重建索引"));
                    break;
                }
                Err(e) => {
                    backoff = (backoff * 2).min(120);
                    eprintln!("{}", winrust_common::tf!("rebuild failed: {e}; retrying in {backoff}s", "rebuild failed: {e}; retrying in {backoff}s", tw: "重建失敗：{e}。將於 {backoff} 秒後重試。"));
                    thread::sleep(Duration::from_secs(backoff));
                }
            }
        }
    }
}

/// Per-drive snapshot path. Under the account's own LOCALAPPDATA: for the SYSTEM service that is its private
/// profile, so other users cannot read a listing of every file name on the disk.
fn index_path(drive: char) -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join("rs-search").join(format!("index-{drive}.bin")))
}

/// The saved index and the journal position to resume from, if it still fits this volume's journal.
fn load_saved(drive: char, j: &USN_JOURNAL_DATA_V0) -> Option<(Index, i64)> {
    let (idx, jid, usn) = Index::read_from(&fs::read(index_path(drive)?).ok()?)?;
    (jid == j.UsnJournalID && usn >= j.FirstUsn && usn <= j.NextUsn).then_some((idx, usn))
}

/// Only the periodic writer calls this. Consume the dirty flag while the journal position and
/// names are consistent. A newer journal event sets it again, even if the older save succeeds.
fn save_with(sh: &Mutex<Shared>, persist: impl FnOnce(&[u8]) -> io::Result<()>) -> io::Result<()> {
    let mut bytes = Vec::new();
    {
        let mut g = sh.lock().unwrap();
        if !g.dirty {
            return Ok(());
        }
        // Reserve exactly one snapshot, transiently. A failed allocation leaves the index dirty.
        bytes.try_reserve_exact(48 + 12 * g.idx.ents.len() + g.idx.arena.len()).map_err(io::Error::other)?;
        g.idx.write_to(&mut bytes, g.jid, g.usn)?;
        g.dirty = false;
    }
    persist(&bytes).inspect_err(|_| sh.lock().unwrap().dirty = true)
}

/// Queries and journal updates can run while the filesystem writes and renames the snapshot.
fn save(drive: char, sh: &Mutex<Shared>) {
    let Some(path) = index_path(drive) else { return };
    if sh.lock().unwrap().sleeping {
        return; // the idle threshold put the drive to sleep: no snapshot writes
    }
    let r = save_with(sh, |bytes| {
        let tmp = path.with_extension("tmp");
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)
    });
    if let Err(e) = r {
        eprintln!("{}", winrust_common::tf!("cannot save index to {}: {e}", "cannot save index to {}: {e}", tw: "無法將索引儲存至 {}：{e}", path.display()));
    }
}

const SAVE_EVERY: Duration = Duration::from_secs(600);

fn full_path(idx: &Index, drive: char, mut rec: u32) -> String {
    let mut parts = Vec::new();
    // depth cap guards against cycles in a corrupt index
    while let Some((parent, name)) = idx.get(rec) {
        parts.push(name);
        rec = parent;
        if parts.len() > 256 {
            break;
        }
    }
    parts.reverse();
    format!("{drive}:\\{}", parts.join("\\"))
}

/// Case-insensitive ASCII match for an already-lowercase term.
fn contains_ascii_ci(name: &str, t: &str) -> bool {
    let (h, n) = (name.as_bytes(), t.as_bytes());
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    // The first-byte test rejects almost every position without a call.
    'at: for i in 0..=h.len() - n.len() {
        if h[i].to_ascii_lowercase() != n[0] {
            continue;
        }
        for j in 1..n.len() {
            if h[i + j].to_ascii_lowercase() != n[j] {
                continue 'at;
            }
        }
        return true;
    }
    false
}

const CAND: usize = 1000;
// Prefer shortcuts and executables, then exact/prefix matches, shorter names and lower record numbers.
type Hit = (bool, u8, usize, u32);

fn name_hit(name: &str, rec: u32, terms: &[String], ascii_terms: bool, pinyin_on: bool) -> Option<Hit> {
    let lower;
    let n = if name.is_ascii() {
        if !ascii_terms || !terms.iter().all(|t| term_matches(name, t)) {
            return None;
        }
        name
    } else {
        lower = name.to_lowercase();
        let sub_ok = terms.iter().all(|t| term_matches(&lower, t));
        if !sub_ok {
            if !(pinyin_on && ascii_terms && terms.len() == 1 && winrust_common::pinyin::matches_pinyin(name, &terms[0])) {
                return None;
            }
        }
        &lower
    };
    let first = &terms[0];
    let prefix = n.get(..first.len()).is_some_and(|s| s.eq_ignore_ascii_case(first));
    let rank = if !prefix { 2 } else if n.len() == first.len() { 0 } else { 1 };
    // .url shortcuts and .bat/.cmd scripts launch too (#1195): the bounded candidate heap must keep them.
    let app = is_launchable_ext(n);
    Some((!app, rank, n.len(), rec))
}

/// A record the user's exclusions hide: its path's names are compared on the way up to the root, no String is built.
fn excluded(idx: &Index, drive: char, mut rec: u32, rules: &[Exclude]) -> bool {
    let mut names = Vec::with_capacity(16);
    while let Some((parent, name)) = idx.get(rec) {
        names.push(name);
        rec = parent;
        if names.len() > 256 {
            break;
        }
    }
    names.reverse();
    rules.iter().any(|r| r.hides(drive, &names))
}

/// A leading `*` anchors a nonempty suffix to the end of the file name; plain terms match anywhere.
/// Byte-level, so it also serves the lowercased unicode names in `name_hit`.
fn term_matches(name: &str, t: &str) -> bool {
    match t.strip_prefix('*').filter(|e| !e.is_empty()) {
        Some(e) if !e.is_ascii() => !name.is_ascii() && name.to_lowercase().ends_with(e),
        Some(e) => name.len() >= e.len() && name.as_bytes()[name.len() - e.len()..].eq_ignore_ascii_case(e.as_bytes()),
        None => contains_ascii_ci(name, t),
    }
}

fn query(idx: &Index, drive: char, terms: &[String], rules: &[Exclude]) -> (Vec<String>, usize) {
    if terms.is_empty() {
        return (Vec::new(), 0);
    }
    let (hits, _) = idx.candidates(terms);
    // excluded records are dropped before their paths are built: no String for a hidden file, and the
    // total counts only what survives — hidden files cannot crowd the reply or the "... N more" line
    let hits: Vec<_> = hits
        .into_iter()
        .filter(|&(_, _, _, rec)| rules.is_empty() || !excluded(idx, drive, rec, rules))
        .collect();
    let total = hits.len();
    let mut paths: Vec<_> = hits.into_iter().map(|(_, _, _, rec)| full_path(idx, drive, rec)).collect();
    // Use the client's ranking before cutting to SHOW: it cannot recover a discarded app.
    winrust_common::search::sort_paths(&mut paths, &terms.join(" "));
    paths.truncate(SHOW);
    (paths, total)
}

/// Rank one fixed-size candidate block at a time. The record number breaks ties, so a stable index
/// gives disjoint pages even when the parallel scan returns the same candidates in a different order.
fn query_page(idx: &Index, drive: char, terms: &[String], rules: &[Exclude], offset: usize) -> (Vec<String>, usize) {
    // Launchable entries are candidates first so a name-length cut cannot drop them behind data files or folders.
    let mut hits: Vec<(u8, u8, usize, u32)> = idx.par_filter_map(|rec, n| {
        if !terms.iter().all(|t| term_matches(n, t)) || (!rules.is_empty() && excluded(idx, drive, rec, rules)) {
            return None;
        }
        let n = n.to_lowercase(); // only for the few hits
        let stem = strip_app_ext(&n);
        let rank = if stem == terms[0] || n == terms[0] { 0 } else if n.starts_with(&terms[0]) { 1 } else { 2 };
        Some((!is_launchable_ext(&n) as u8, rank, stem.len(), rec))
    });
    let total = hits.len();
    if offset >= total { return (Vec::new(), total); }
    // Preserve the original first 1,000 candidates and their ordering. Deep pages need only
    // one more partition, never the full paths of all earlier matches.
    const CAND: usize = 10 * SHOW;
    let start = offset / CAND * CAND;
    if start != 0 { hits.select_nth_unstable(start); }
    let block = &mut hits[start..];
    if block.len() > CAND { block.select_nth_unstable(CAND - 1); }
    // Ties: OS component stores (WinSxS, WindowsApps) last; for launchable executables prefer trusted
    // install directories over arbitrary short world-writable paths (e.g. C:\a\git.exe or C:\Users\Public\...).
    let mut paths: Vec<(u8, u8, u8, u8, usize, String)> = block.iter().take(CAND).copied()
        .map(|(not_launchable, rank, _, f)| {
            let p = full_path(idx, drive, f);
            let l = p.to_lowercase();
            let tier = path_tier(&l);
            let untrusted_exe = (not_launchable == 0 && !is_trusted_exe_path(&l)) as u8;
            let junk = JUNK.iter().any(|j| l.contains(j)) as u8;
            (tier, rank, junk, untrusted_exe, p.len(), p)
        })
        .collect();
    paths.sort_unstable();
    (paths.into_iter().skip(offset - start).take(SHOW).map(|t| t.5).collect(), total)
}

const JUNK: [&str; 2] = ["\\winsxs\\", "\\windowsapps\\"];

/// Trusted roots for launchable executables; prevents a planted short path in a world-writable folder
/// (`C:\a\git.exe`, `C:\Users\Public\...`) from outranking an installed binary in Program Files / System32.
fn is_trusted_exe_path(lower: &str) -> bool {
    let trimmed = lower.trim_start_matches(r"\\?\");
    if trimmed.starts_with(r"c:\program files\")
        || trimmed.starts_with(r"c:\program files (x86)\")
        || trimmed.starts_with(r"c:\windows\")
    {
        return true;
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        let prefix = format!("{}\\", pf.to_ascii_lowercase());
        if trimmed.starts_with(&prefix) {
            return true;
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let l = local.to_ascii_lowercase();
        if trimmed.starts_with(&format!("{l}\\programs\\"))
            || trimmed.starts_with(&format!("{l}\\plugin-launcher\\bin\\"))
            || trimmed.starts_with(&format!("{l}\\microsoft\\windowsapps\\"))
        {
            return true;
        }
    }
    // Paths directly under drive root (`c:\foo.exe`) or under `\users\public\` / `\temp\` are untrusted.
    false
}

fn render(idx: &Index, drive: char, terms: &[String], rules: &[Exclude]) -> String {
    // A colon cannot occur in a Windows file name. Keep the existing line protocol and exclusions.
    let (offset, terms) = match terms.first().and_then(|t| t.strip_prefix("page:")) {
        Some(n) => {
            let Some(offset) = n.parse::<usize>().ok().and_then(|p| p.checked_sub(1)).and_then(|p| p.checked_mul(SHOW))
                else { return String::new() };
            (offset, &terms[1..])
        }
        None => (0, terms),
    };
    if terms.is_empty() { return String::new(); }
    let (paths, total) = query_page(idx, drive, terms, rules, offset);
    let mut out = paths.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    let remaining = total.saturating_sub(offset + paths.len());
    if remaining > 0 {
        out += &format!("... {remaining} more (page:{})\n", offset / SHOW + 2);
    }
    out
}

/// One-shot search over the drives the MFT cannot read (exFAT/FAT32 sticks, ROADMAP #159): a bounded
/// `FindFirstFileW` walk feeds the same `Index` — synthetic record numbers, each child linked to its
/// directory's record — so matching, ranking and rendering are exactly the NTFS ones. Reparse points are
/// listed but never descended (a junction loop would burn the cap); the entry cap bounds a sick or huge
/// volume, the depth cap bounds pathological nesting.
const WALK_MAX: usize = 1_000_000;
const WALK_DEPTH: usize = 48;

struct WalkIndex {
    idx: Index,
    dirs: HashMap<String, u32>, // sub path (no drive, no trailing backslash) -> its record
    next: u32,
}

impl WalkIndex {
    fn new() -> Self {
        Self { idx: Index::new(), dirs: HashMap::new(), next: 1 }
    }

    /// Inserts `name` under `parent_dir` ("" = the volume root); a directory keeps its record in the map
    /// so later children link to it. None = the cap was reached: the caller stops feeding entries.
    fn insert_entry(&mut self, parent_dir: &str, name: &str, is_dir: bool) -> Option<u32> {
        let parent = if parent_dir.is_empty() { 0 } else { *self.dirs.get(parent_dir)? };
        if self.next as usize >= WALK_MAX {
            return None;
        }
        let rec = self.next;
        self.next += 1;
        self.idx.insert(rec as u64, parent as u64, name);
        if is_dir {
            let mut path = String::from(parent_dir);
            if !path.is_empty() {
                path.push('\\');
            }
            path.push_str(name);
            self.dirs.insert(path, rec);
        }
        Some(rec)
    }

    /// A directory is walked into unless it is a reparse point: a mounted folder or a symlink to a
    /// directory would loop the walk (its target is reachable through its real path anyway).
    fn descends(attrs: u32) -> bool {
        attrs & FILE_ATTRIBUTE_DIRECTORY != 0 && attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0
    }
}

/// The walk itself: DFS over `{drive}:\\` with the shared stack, into the same `Index` the MFT scan
/// fills. The top-level failure (no volume, no rights) is an error; a directory that vanishes mid-walk
/// is just skipped.
fn walk_index(drive: char) -> Result<Index, String> {
    let mut w = WalkIndex::new();
    let debug = std::env::var_os("RS_WALK_DEBUG").is_some();
    let mut stack: Vec<(String, usize)> = vec![(String::new(), 0)]; // (sub path, depth)
    while let Some((sub, depth)) = stack.pop() {
        let pat: Vec<u16> = if sub.is_empty() {
            format!("{drive}:\\*").encode_utf16().chain([0]).collect()
        } else {
            format!("{drive}:\\{sub}\\*").encode_utf16().chain([0]).collect()
        };
        let mut fd: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
        let find = unsafe { FindFirstFileW(pat.as_ptr(), &mut fd) };
        if debug {
            eprintln!("walk find {pat:?} -> handle_valid={}", find != INVALID_HANDLE_VALUE);
        }
        if find == INVALID_HANDLE_VALUE {
            if stack.is_empty() && w.idx.len() == 0 {
                // nothing found anywhere and even the root refused: that is a real error, not a race
                return Err(format!("cannot walk {drive}: (error {}). Non-NTFS volumes are searched by walking; removable ones only with an explicit `-d {drive}:`.", unsafe { GetLastError() }));
            }
            continue;
        }
        loop {
            // cFileName is NUL-terminated and the rest of the 260-slot array is undefined: take up to
            // the first NUL (a lossy conversion of the whole array would carry the next field's memory
            // into the name, and a NUL inside a directory name truncates the next find's pattern).
            let end = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(fd.cFileName.len());
            let name = String::from_utf16_lossy(&fd.cFileName[..end]);
            let attrs = fd.dwFileAttributes;
            if debug {
                eprintln!("walk {sub:?} -> {name:?} attrs={attrs:#x}");
            }
            if name != "." && name != ".." {
                if w.insert_entry(&sub, &name, attrs & FILE_ATTRIBUTE_DIRECTORY != 0).is_none() {
                    unsafe { FindClose(find) };
                    eprintln!("walk stopped at the {}-entry cap on {drive}:", WALK_MAX);
                    return Ok(w.idx);
                }
                if WalkIndex::descends(attrs) && depth < WALK_DEPTH {
                    let child = if sub.is_empty() { name.clone() } else { format!("{sub}\\{name}") };
                    stack.push((child, depth + 1));
                }
            }
            if unsafe { FindNextFileW(find, &mut fd) } == 0 {
                break;
            }
        }
        unsafe { FindClose(find) };
    }
    Ok(w.idx)
}

fn scan_dir_tree(drive: char, terms: &[String], rules: &[Exclude]) -> Result<String, String> {
    Ok(render(&walk_index(drive)?, drive, terms, rules))
}

/// The reply to a content search's request `\u{2}folder\u{2}ext,ext`: every file under the folder with one of those
/// extensions. Names only: the client reads them with its own rights.
fn list_files(idx: &Index, drive: char, request: &str, rules: &[Exclude]) -> String {
    let (folder, exts) = request.split_once(LIST).unwrap_or((request, ""));
    let folder = format!("{}\\", folder.trim_end_matches('\\').to_lowercase());
    let exts: Vec<&str> = exts.split(',').collect();
    let paths = idx.par_filter_map(|rec, n| {
        let (_, ext) = n.rsplit_once('.')?;
        if !exts.iter().any(|e| ext.eq_ignore_ascii_case(e)) || excluded(idx, drive, rec, rules) {
            return None;
        }
        let p = full_path(idx, drive, rec);
        p.to_lowercase().starts_with(&folder).then_some(p)
    });
    format!("{LIST}ok\n{}", paths.join("\n"))
}

/// Pipe security: only SYSTEM, Administrators and `allow` (a user SID) get access. None = Windows' default for a pipe
/// (full control for SYSTEM, Administrators and the owner; others may read but cannot send a query).
fn pipe_security(allow: Option<&str>) -> Result<Option<SECURITY_ATTRIBUTES>, String> {
    let Some(sid) = allow else { return Ok(None) };
    let sddl: Vec<u16> = format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;{sid})").encode_utf16().chain([0]).collect();
    let mut sd = ptr::null_mut();
    let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, ptr::null_mut()) };
    if ok == 0 {
        return Err(winrust_common::tf!("неверный SID для --allow (ошибка {})", "bad --allow SID (error {})", ar: "SID في --allow غير صالح (الخطأ {})", zh: "--allow 指定的 SID 无效（错误 {}）", ja: "--allow の SID が無効です（エラー {}）", pt: "SID inválido em --allow (erro {})", cs: "Neplatný SID pro --allow (chyba {})", de: "Ungültige SID für --allow (Fehler {})", fr: "SID non valide pour --allow (erreur {})", tr: "--allow için geçersiz SID (hata {})", ko: "--allow SID가 잘못되었습니다(오류 {})", tw: "--allow 指定的 SID 無效（錯誤 {}）", uk: "неправильний --allow SID (помилка {})", es: "--allow SID no válido (error {})", pl: "nieprawidłowy SID w --allow (błąd {})", unsafe { GetLastError() }));
    }
    // sd is intentionally never freed: it lives as long as the pipe, i.e. the process
    Ok(Some(SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 }))
}

/// The serving variant for the filesystems the MFT cannot read (exFAT/FAT32, #159): the index comes from
/// the bounded directory walk — no USN journal to follow, no snapshot to save — and is fully rebuilt
/// every `RESCAN_EVERY`, since such a volume offers no change notifications. Everything else (the pipe,
/// the query, the ranking) is the NTFS serve verbatim; the memory governor stays off, the walked index
/// of a capped drive fits comfortably and a wake would mean a full re-walk anyway.
const RESCAN_EVERY: Duration = Duration::from_secs(15 * 60);

fn serve_walk(drive: char, allow: Option<String>) -> Result<(), String> {
    let sa = pipe_security(allow.as_deref())?;
    let t = Instant::now();
    let idx = walk_index(drive)?;
    eprintln!("walked {} entries in {:?}, serving {}", idx.len(), t.elapsed(), pipe_name(drive));
    let idx = Arc::new(Mutex::new(Shared { idx, jid: 0, usn: 0, dirty: false, sleeping: false }));
    LAST_QUERY_SECS.store(now_secs(), Relaxed);
    let sh = idx.clone();
    thread::spawn(move || loop {
        thread::sleep(RESCAN_EVERY);
        match walk_index(drive) {
            Ok(fresh) => sh.lock().unwrap().idx = fresh,
            Err(e) => eprintln!("rescan {drive}: {e}"),
        }
    });
    // the same memory discipline as the NTFS server: after enough idle time the walked index is dropped
    // (a WAKE query re-walks it back — there is no snapshot to load on such a volume)
    let sh = idx.clone();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(15));
        let cfg = winrust_common::config::load().search;
        let idle = now_secs().saturating_sub(LAST_QUERY_SECS.load(Relaxed));
        let mut g = sh.lock().unwrap();
        if g.sleeping {
            continue;
        }
        if cfg.memory_tier == "sleep" && idle >= cfg.idle_sleep_sec {
            g.idx = Index::new();
            g.idx.ents.shrink_to_fit();
            g.idx.arena.shrink_to_fit();
            g.sleeping = true;
            g.dirty = false;
            unsafe {
                windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx(
                    windows_sys::Win32::System::Threading::GetCurrentProcess(),
                    usize::MAX,
                    usize::MAX,
                    0,
                );
            }
        } else if cfg.memory_tier == "balanced" && idle >= cfg.idle_trim_sec {
            unsafe {
                windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx(
                    windows_sys::Win32::System::Threading::GetCurrentProcess(),
                    usize::MAX,
                    usize::MAX,
                    0,
                );
            }
        }
    });

    let name: Vec<u16> = pipe_name(drive).encode_utf16().chain([0]).collect();
    // the index names every file on the drive, other users' too: it is answered on this PC only, never over the network
    // All instances are made at once and never closed: with the maximum reached, nobody who may write to the pipe (which
    // includes making instances) can add one of their own. Several, so a client that connects and says nothing holds up only one.
    const INSTANCES: u32 = 8;
    let mut pipes = Vec::new();
    for i in 0..INSTANCES {
        let first = if i == 0 { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        let pipe = unsafe {
            CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX | first, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, INSTANCES, 1 << 16, 1 << 16, 0, sa.as_ref().map_or(ptr::null(), |s| s as *const _))
        };
        if pipe == INVALID_HANDLE_VALUE {
            return Err(winrust_common::tf!("не удалось создать канал (ошибка {}), возможно, сервер уже запущен", "cannot create pipe (error {}); is a server already running?", ar: "تعذر إنشاء الأنبوب (الخطأ {})؛ هل يعمل خادم بالفعل؟", zh: "无法创建管道（错误 {}），服务器是否已在运行？", ja: "パイプを作成できません（エラー {}）。サーバーは既に起動していますか？", pt: "Falha ao criar o canal (erro {}). O servidor já está em execução?", cs: "Nelze vytvořit kanál (chyba {}). Je už server spuštěn?", de: "Pipe konnte nicht erstellt werden (Fehler {}). Läuft der Server bereits?", fr: "Création du canal impossible (erreur {}). Le serveur est-il déjà lancé ?", tr: "Kanal oluşturulamadı (hata {}). Sunucu zaten çalışıyor mu?", ko: "파이프를 만들 수 없습니다(오류 {}). 서버가 이미 실행 중인가요?", tw: "無法建立管道（錯誤 {}）。服務可能已在執行。", uk: "не вдалося створити канал (помилка {}); можливо, сервер уже запущено?", es: "no se puede crear la tubería (error {}); ¿ya hay un servidor en ejecución?", pl: "nie można utworzyć potoku (błąd {}); czy serwer już działa?", unsafe { GetLastError() }));
        }
        pipes.push(pipe as usize);
    }
    let own = pipes.pop().unwrap_or_default();
    for pipe in pipes {
        let idx = idx.clone();
        thread::spawn(move || answer(pipe as HANDLE, drive, &idx));
    }
    answer(own as HANDLE, drive, &idx)
}

/// One pipe instance: a client at a time, for ever.
fn answer(pipe: HANDLE, drive: char, idx: &Mutex<Shared>) -> ! {
    let watch = watch::Watch::new();
    loop {
        let ok = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) };
        if ok != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
            // ManuallyDrop: the pipe handle is reused for the next client, so File must not close it
            let mut f = ManuallyDrop::new(unsafe { File::from_raw_handle(pipe as _) });
            let mut buf = [0u8; REQUEST_MAX];
            if let Ok(n) = watch.within(watch::REQUEST_TIME, || f.read(&mut buf)) {
                LAST_QUERY_SECS.store(now_secs(), Relaxed);
                let raw_req = String::from_utf8_lossy(&buf[..n]).to_string();
                let req_trim = raw_req.trim();
                let out = if req_trim == "WAKE" {
                    // the memory governor dropped the walked index: rebuild it here, outside the lock
                    if idx.lock().unwrap().sleeping {
                        match walk_index(drive) {
                            Ok(fresh) => {
                                let mut g = idx.lock().unwrap();
                                g.idx = fresh;
                                g.sleeping = false;
                                g.dirty = false;
                            }
                            Err(e) => eprintln!("wake re-walk {drive}: {e}"),
                        }
                    }
                    "OK\n".to_string()
                } else if let Some(dir_q) = req_trim.strip_prefix("DIR_ONLY ") {
                    // the run box's folder completion: same answer, directories only
                    let terms = split_terms(dir_q);
                    if terms.is_empty() {
                        String::new()
                    } else {
                        let g = idx.lock().unwrap();
                        let (hits, _) = g.idx.candidates(&terms);
                        let dirs: Vec<String> = hits
                            .into_iter()
                            .map(|(_, _, _, rec)| full_path(&g.idx, drive, rec))
                            .filter(|p| std::path::Path::new(p).is_dir())
                            .take(30)
                            .collect();
                        if dirs.is_empty() { String::new() } else { format!("{}\n", dirs.join("\n")) }
                    }
                } else if let Some(cq_raw) = req_trim.strip_prefix("CONTENT ") {
                    // content search does not care where the index came from: the paths are real files
                    // on this volume either way
                    handle_content_query(drive, idx, cq_raw, &[])
                } else {
                    // the typed text, then the client's exclusions, one per line (common/src/search.rs, request)
                    let (q, rest) = req_trim.split_once('\n').unwrap_or((req_trim, ""));
                    let rules: Vec<Exclude> = parse_excludes(rest).into_iter().filter(|r| r.drive.is_none_or(|d| d == drive)).collect();
                    if let Some(l) = q.strip_prefix(LIST) {
                        list_files(&idx.lock().unwrap().idx, drive, l, &rules)
                    } else {
                        let terms = split_terms(q);
                        if terms.is_empty() {
                            String::new()
                        } else {
                            render(&idx.lock().unwrap().idx, drive, &terms, &rules)
                        }
                    }
                };
                let _ = watch.within(watch::REPLY_TIME, || f.write_all(out.as_bytes()).and_then(|_| f.sync_all()));
            }
        }
        unsafe { DisconnectNamedPipe(pipe) }; // the client's read_to_string ends at the disconnect
    }
}

fn serve(drive: char, allow: Option<String>) -> Result<(), String> {
    if !is_ntfs(drive) {
        return serve_walk(drive, allow);
    }
    let sa = pipe_security(allow.as_deref())?;
    let h = open_volume(drive)?;
    let j = journal(h)?; // read the cursor BEFORE scanning so no change is missed
    let t = Instant::now();
    // A saved snapshot is only a head start: the journal replays everything that changed since it was written.
    let (idx, usn, how) = match load_saved(drive, &j) {
        Some((idx, usn)) => (idx, usn, "loaded"),
        None => (scan(h)?, j.NextUsn, "scanned"),
    };
    unsafe { CloseHandle(h) };
    eprintln!("{how} {} entries in {:?}, serving {}", idx.len(), t.elapsed(), pipe_name(drive));
    let idx = Arc::new(Mutex::new(Shared { idx, jid: j.UsnJournalID, usn, dirty: how == "scanned", sleeping: false }));
    LAST_QUERY_SECS.store(now_secs(), Relaxed);

    let sh = idx.clone();
    thread::spawn(move || maintain(drive, sh));
    let sh = idx.clone();
    thread::spawn(move || loop {
        save(drive, &sh);
        thread::sleep(SAVE_EVERY);
    });
    let sh = idx.clone();
    thread::spawn(move || memory_governor(drive, sh));

    let name: Vec<u16> = pipe_name(drive).encode_utf16().chain([0]).collect();
    // the index names every file on the drive, other users' too: it is answered on this PC only, never over the network
    let pipe = unsafe {
        CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 1 << 16, 1 << 16, 0, sa.as_ref().map_or(ptr::null(), |s| s as *const _))
    };
    if pipe == INVALID_HANDLE_VALUE {
        return Err(format!("cannot create pipe (error {}); is a server already running?", unsafe { GetLastError() }));
    }
    // a client that connects and says nothing, or does not read its answer, must not keep the only instance for ever
    let watch = watch::Watch::new();
    loop {
        let ok = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) };
        if ok != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
            // ManuallyDrop: the pipe handle is reused for the next client, so File must not close it
            let mut f = ManuallyDrop::new(unsafe { File::from_raw_handle(pipe as _) });
            let mut buf = [0u8; REQUEST_MAX];
            if let Ok(n) = watch.within(watch::REQUEST_TIME, || f.read(&mut buf)) {
                LAST_QUERY_SECS.store(now_secs(), Relaxed);
                let raw_req = String::from_utf8_lossy(&buf[..n]).to_string();
                let req_trim = raw_req.trim();
                // the typed text, then the client's exclusions, one per line (common/src/search.rs, request)
                let (q, rest) = req_trim.split_once('\n').unwrap_or((req_trim, ""));
                let list = q.strip_prefix(LIST);
                let terms = if list.is_some() { vec![] } else { split_terms(q) };
                let rules: Vec<Exclude> = parse_excludes(rest).into_iter().filter(|r| r.drive.is_none_or(|d| d == drive)).collect();
                if q == "WAKE" {
                    wake_if_needed(drive, &idx);
                    let _ = watch.within(watch::REPLY_TIME, || f.write_all(b"OK\n").and_then(|_| f.sync_all()));
                } else if let Some(dir_q) = q.strip_prefix("DIR_ONLY ") {
                    wake_if_needed(drive, &idx);
                    let terms = split_terms(dir_q);
                    let out = if terms.is_empty() {
                        String::new()
                    } else {
                        let g = idx.lock().unwrap();
                        let (hits, _) = g.idx.candidates(&terms);
                        let dirs: Vec<String> = hits
                            .into_iter()
                            .map(|(_, _, _, rec)| full_path(&g.idx, drive, rec))
                            .filter(|p| std::path::Path::new(p).is_dir())
                            .take(30)
                            .collect();
                        if dirs.is_empty() { String::new() } else { format!("{}\n", dirs.join("\n")) }
                    };
                    let _ = watch.within(watch::REPLY_TIME, || f.write_all(out.as_bytes()).and_then(|_| f.sync_all()));
                } else if let Some(cq_raw) = q.strip_prefix("CONTENT ") {
                    wake_if_needed(drive, &idx);
                    let out = handle_content_query(drive, &idx, cq_raw, &rules);
                    let _ = watch.within(watch::REPLY_TIME, || f.write_all(out.as_bytes()).and_then(|_| f.sync_all()));
                } else if let Some(l) = list {
                    // the content search's file list (common/src/content.rs): names only, the client reads them
                    let out = list_files(&idx.lock().unwrap_or_else(|e| e.into_inner()).idx, drive, l, &rules);
                    let _ = watch.within(watch::REPLY_TIME, || f.write_all(out.as_bytes()).and_then(|_| f.sync_all()));
                } else if !terms.is_empty() {
                    wake_if_needed(drive, &idx);
                    let out = render(&idx.lock().unwrap_or_else(|e| e.into_inner()).idx, drive, &terms, &rules);
                    let _ = watch.within(watch::REPLY_TIME, || f.write_all(out.as_bytes()).and_then(|_| f.sync_all()));
                }
            }
        }
        unsafe { DisconnectNamedPipe(pipe) };
    }
}

fn memory_governor(drive: char, sh: Arc<Mutex<Shared>>) {
    loop {
        thread::sleep(Duration::from_secs(15));
        let cfg = winrust_common::config::load().search;
        let idle = now_secs().saturating_sub(LAST_QUERY_SECS.load(Relaxed));
        if cfg.memory_tier == "sleep" && idle >= cfg.idle_sleep_sec {
            let need_sleep = { !sh.lock().unwrap_or_else(|e| e.into_inner()).sleeping };
            if need_sleep {
                save(drive, &sh);
                let mut g = sh.lock().unwrap_or_else(|e| e.into_inner());
                g.idx = Index::new();
                g.idx.ents.shrink_to_fit();
                g.idx.arena.shrink_to_fit();
                g.sleeping = true;
                g.dirty = false;
                unsafe {
                    windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx(
                        windows_sys::Win32::System::Threading::GetCurrentProcess(),
                        usize::MAX,
                        usize::MAX,
                        0,
                    );
                }
            }
        } else if cfg.memory_tier == "balanced" && idle >= cfg.idle_trim_sec {
            unsafe {
                windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx(
                    windows_sys::Win32::System::Threading::GetCurrentProcess(),
                    usize::MAX,
                    usize::MAX,
                    0,
                );
            }
        }
    }
}

fn wake_if_needed(drive: char, sh: &Mutex<Shared>) {
    let is_sleeping = sh.lock().unwrap_or_else(|e| e.into_inner()).sleeping;
    if !is_sleeping {
        return;
    }
    if let Ok(h) = open_volume(drive) {
        if let Ok(j) = journal(h) {
            let loaded = match load_saved(drive, &j) {
                Some((idx, usn)) => Ok((idx, usn, false)),
                None => scan(h).map(|idx| (idx, j.NextUsn, true)),
            };
            unsafe { CloseHandle(h) };
            if let Ok((idx, usn, dirty)) = loaded {
                let mut g = sh.lock().unwrap_or_else(|e| e.into_inner());
                g.idx = idx;
                g.jid = j.UsnJournalID;
                g.usn = usn;
                g.dirty = dirty;
                g.sleeping = false;
            }
        } else {
            unsafe { CloseHandle(h) };
        }
    }
}

fn handle_content_query(drive: char, sh: &Mutex<Shared>, raw: &str, rules: &[Exclude]) -> String {
    let Some(cq) = content::parse_query(&format!("content:{raw}")) else {
        return String::new();
    };
    let cfg = winrust_common::config::load().search;
    let max_mb = cfg.content_max_file_mb.max(1);
    let deny_globs = cfg.mcp_deny_globs;
    let mut paths: Vec<PathBuf> = {
        let g = sh.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for (i, e) in g.idx.ents.iter().enumerate() {
            if e.len == 0 {
                continue;
            }
            if !rules.is_empty() && excluded(&g.idx, drive, i as u32, rules) {
                continue;
            }
            let name = g.idx.name(e);
            let p_tmp = PathBuf::from(name);
            if !content::is_text_or_doc_ext(&p_tmp) {
                continue;
            }
            if let Some(ref ext) = cq.ext_filter {
                if !p_tmp.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
                    continue;
                }
            }
            let full = full_path(&g.idx, drive, i as u32);
            if let Some(ref scope) = cq.scope {
                if !full.to_ascii_lowercase().starts_with(scope) {
                    continue;
                }
            }
            out.push(PathBuf::from(full));
            if out.len() >= 1500 {
                break;
            }
        }
        out
    };
    // SYSTEM service must never return sensitive files (credentials, .ssh, user deny globs, or symlinks to them)
    // on behalf of a pipe client, and must respect search exclusions.
    paths.retain(|p| !mcp::is_path_denied_deep(&p.to_string_lossy(), &deny_globs));
    let cancel = Arc::new(AtomicBool::new(false));
    let deadline_cancel = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(2));
        deadline_cancel.store(true, Relaxed);
    });
    let hits = content::search_paths(&paths, &cq.needle, max_mb * 1024 * 1024, 40, &cancel);
    hits.into_iter()
        .map(|h| format!("CONTENT_HIT\t{}\t{}\t{}\n", h.path, h.line_no, h.snippet.replace('\t', " ")))
        .collect()
}

/// rs --bench <term>: scan once, then time the query 5 times (separates query cost from pipe/process overhead).
fn bench(drive: char, args: &[String]) -> Result<(), String> {
    let terms = split_terms(&args.join(" "));
    if terms.is_empty() {
        return Err(winrust_common::t!("использование: rs --bench <запрос>", "usage: rs --bench <term>", ar: "الاستخدام: rs --bench <term>", zh: "用法：rs --bench <关键词>", ja: "使い方: rs --bench <検索語>", pt: "Uso: rs --bench <termo>", cs: "Použití: rs --bench <výraz>", de: "Aufruf: rs --bench <Suchbegriff>", fr: "Utilisation : rs --bench <terme>", tr: "Kullanım: rs --bench <terim>", ko: "사용법: rs --bench <검색어>", tw: "用法：rs --bench <關鍵字>", uk: "використання: rs --bench <term>", es: "uso: rs --bench <term>", pl: "użycie: rs --bench <tekst>").into());
    }
    let h = open_volume(drive)?;
    let idx = scan(h);
    unsafe { CloseHandle(h) };
    let idx = idx?;
    for _ in 0..5 {
        let t = Instant::now();
        let (_, total) = query(&idx, drive, &terms, &[]);
        println!("{}", winrust_common::tf!("запрос {:?} → найдено {total} за {:?}", "query {:?} -> {total} hits in {:?}", ar: "الاستعلام {:?} -> {total} نتيجة في {:?}", zh: "查询 {:?}，找到 {total} 条，用时 {:?}", ja: "検索 {:?}：{total} 件、所要時間 {:?}", pt: "Consulta {:?} → {total} resultados em {:?}", cs: "Dotaz {:?} → {total} výsledků za {:?}", de: "Suche {:?} → {total} Treffer in {:?}", fr: "Recherche {:?} → {total} résultats en {:?}", tr: "Sorgu {:?} → {total} sonuç, süre {:?}", ko: "검색 {:?} → {total}개, 소요 시간 {:?}", tw: "查詢 {:?}，找到 {total} 筆結果，耗時 {:?}", uk: "запит {:?} -> {total} збігів за {:?}", es: "consulta {:?} -> {total} resultados en {:?}", pl: "zapytanie {:?} -> wyniki: {total} w {:?}", terms, t.elapsed()));
    }
    Ok(())
}

const TASK: &str = "rs-search";

fn ps(script: &str) -> Result<String, String> {
    // absolute path: --install runs elevated, and CreateProcess would search the current directory first
    let o = std::process::Command::new(winrust_common::sys_exe("powershell"))
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|e| winrust_common::tf!("cannot run powershell: {e}", "cannot run powershell: {e}", tw: "無法執行 PowerShell：{e}"))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).into_owned())
    }
}

fn install_dir() -> std::path::PathBuf {
    // the machine's Program Files from the registry, not %ProgramFiles%: the SYSTEM boot task must never run a
    // binary from a folder a user can write to, and the variable is the elevated process's inherited environment
    let pf = winrust_common::reg::get_text(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion", "ProgramFilesDir")
        .map(|p| std::path::PathBuf::from(p.trim()))
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| std::path::PathBuf::from("C:\\Program Files"));
    pf.join("rs-search")
}

/// Registers and starts one boot task per drive. A drive whose task was disabled (Task Scheduler, `Disable-ScheduledTask`)
/// stays disabled and is not started: reinstalling or updating must not bring back a drive the user turned off.
fn task_script(drives: &[char], exe: &str, sid: &str) -> String {
    let list = drives.iter().map(|d| format!("'{d}'")).collect::<Vec<_>>().join(",");
    format!(
        "$off = @(Get-ScheduledTask -TaskName '{TASK}-*' -ErrorAction SilentlyContinue | Where-Object State -eq 'Disabled' | ForEach-Object TaskName); \
         Unregister-ScheduledTask -TaskName {TASK} -Confirm:$false -ErrorAction SilentlyContinue; \
         $t = New-ScheduledTaskTrigger -AtStartup; \
         $s = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -Priority 4 -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1); \
         foreach ($d in {list}) {{ \
           $n = \"{TASK}-$d\"; \
           $a = New-ScheduledTaskAction -Execute '{exe}' -Argument \"-d $d --serve --allow {sid}\"; \
           Register-ScheduledTask -TaskName $n -Action $a -Trigger $t -Settings $s -User SYSTEM -RunLevel Highest -Force | Out-Null; \
           if ($off -contains $n) {{ Disable-ScheduledTask -TaskName $n | Out-Null; \"off $d\" }} else {{ Start-ScheduledTask -TaskName $n }} \
         }}"
    )
}

/// Runs `rs --serve` for every fixed NTFS drive at boot, as SYSTEM, from Program Files (admin-only writable:
/// a SYSTEM task must never run a binary from a user-writable folder). The installing user gets the pipes.
fn install() -> Result<(), String> {
    // the installer passes the signed-in user's SID when UAC was answered with another administrator
    let (sid, who) = match env::var(winrust_common::reg::SID_ENV).ok().filter(|s| winrust_common::reg::valid_sid(s)) {
        Some(sid) => (sid, String::new()),
        None => {
            // absolute path: PowerShell resolves bare names along PATH, and an inherited dev-shell PATH
            // (Git Bash's /usr/bin first) serves a different whoami than System32's
            let who = ps(&format!("& '{}' /user /fo csv /nh", winrust_common::sys_exe("whoami").display()))?;
            (who.trim().rsplit('"').nth(1).unwrap_or("").to_string(), who) // "DOM\user","S-1-5-..."
        }
    };
    if !winrust_common::reg::valid_sid(&sid) {
        return Err(winrust_common::tf!("cannot determine your SID from: {who}", "cannot determine your SID from: {who}", tw: "無法從以下內容判斷你的 SID：{who}"));
    }
    // every fixed drive gets a server: NTFS ones through the MFT, the rest (exFAT/FAT32 externals) through
    // the walk, which serve() picks per filesystem
    let drives = {
        let mut v = fixed_ntfs_drives();
        v.extend(fixed_non_ntfs_drives());
        v
    };
    if drives.is_empty() {
        return Err(winrust_common::t!("no fixed drives found", "no fixed drives found", tw: "找不到固定式磁碟機").into());
    }
    let _ = ps(&format!("Get-ScheduledTask -TaskName '{TASK}*' -ErrorAction SilentlyContinue | Stop-ScheduledTask; Start-Sleep 1"));
    let dir = install_dir();
    let dst = dir.join("rs.exe");
    let me = env::current_exe().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| winrust_common::tf!("{}: {e} (run as admin)", "{}: {e} (run as admin)", tw: "{}：{e}（請以系統管理員身分執行）", dir.display()))?;
    if me.canonicalize().ok() != dst.canonicalize().ok() {
        std::fs::copy(&me, &dst).map_err(|e| winrust_common::tf!("copy to {}: {e}", "copy to {}: {e}", tw: "無法複製到 {}：{e}", dst.display()))?;
    }
    let off: Vec<String> = ps(&task_script(&drives, &dst.display().to_string(), &sid))?.lines().filter_map(|l| l.trim().strip_prefix("off ")).map(|d| format!("{d}:")).collect();
    let names: Vec<String> = drives.iter().map(|d| format!("{d}:")).filter(|d| !off.contains(d)).collect();
    println!("{}", winrust_common::tf!("installed to {} for {} and started; runs at every boot. Query with: rs <term>", "installed to {} for {} and started; runs at every boot. Query with: rs <term>", tw: "已安裝至 {}，並啟動 {} 的搜尋服務。服務會在每次開機時啟動。查詢方式：rs <關鍵字>", dst.display(), names.join(" ")));
    if !off.is_empty() {
        println!("{}", winrust_common::tf!("kept disabled: {}", "kept disabled: {}", tw: "維持停用：{}", off.join(" ")));
    }
    Ok(())
}


fn split_terms(s: &str) -> Vec<String> {
    s.split_whitespace().map(|t| t.to_lowercase()).collect()
}

fn uninstall() -> Result<(), String> {
    ps(&format!("Get-ScheduledTask -TaskName '{TASK}*' -ErrorAction SilentlyContinue | ForEach-Object {{ Stop-ScheduledTask -InputObject $_; Unregister-ScheduledTask -InputObject $_ -Confirm:$false }}; Start-Sleep 1"))?;
    let _ = std::fs::remove_dir_all(install_dir());
    // the service's saved indexes live in SYSTEM's profile
    let _ = std::fs::remove_dir_all(PathBuf::from(env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join(r"System32\config\systemprofile\AppData\Local\rs-search"));
    println!("{}", winrust_common::t!("uninstalled", "uninstalled", tw: "已解除安裝"));
    Ok(())
}
/// The boot task has no console, so stderr would go nowhere: when run from Program Files, send it to serve-<drive>.log there
/// (admin-only writable, unlike ProgramData where a user could plant a link for SYSTEM to follow). Restarted at 1 MB.
fn serve_log(drive: char) {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
    if !env::current_exe().is_ok_and(|e| e.starts_with(install_dir())) {
        return;
    }
    let p = install_dir().join(format!("serve-{drive}.log"));
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::remove_file(&p);
    }
    let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) else { return };
    unsafe { SetStdHandle(STD_ERROR_HANDLE, f.into_raw_handle() as _) };
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    eprintln!("{}", winrust_common::tf!("[{t}] запуск службы для {drive}:", "[{t}] serve {drive}: start", ar: "[{t}] خدمة {drive}: بدء", zh: "[{t}] 启动 {drive}: 的搜索服务", ja: "[{t}] {drive}: のサービスを開始", pt: "[{t}] Início do serviço de {drive}:", cs: "[{t}] Spouštění služby pro {drive}:", de: "[{t}] Dienst für {drive}: wird gestartet", fr: "[{t}] Démarrage du service pour {drive}:", tr: "[{t}] {drive}: hizmeti başlatılıyor", ko: "[{t}] {drive}: 서비스 시작", tw: "[{t}] 正在啟動 {drive}: 的搜尋服務", uk: "[{t}] serve {drive}: старт", es: "[{t}] serve {drive}: inicio", pl: "[{t}] obsługa {drive}: start")); // unix seconds, like the launcher's install.log
}

fn main() {
    winrust_common::crash::install("rs");
    if winrust_common::extract::serve_filter() {
        return;
    }
    let mut args: Vec<String> = winrust_common::launch::args().skip(1).collect();
    let (mut drive, mut explicit) = ('C', None);
    if args.first().map(|a| a == "-d").unwrap_or(false) && args.len() >= 2 {
        drive = args[1].chars().next().unwrap_or('C').to_ascii_uppercase();
        explicit = Some(drive);
        args.drain(..2);
    }
    let json_out = args.iter().any(|a| a == "--json");
    args.retain(|a| a != "--json");
    let cmd = args.first().map(String::as_str);
    if cmd == Some("--status") {
        let drives = drive_letters();
        let mcp_enabled = winrust_common::config::load().search.mcp_enabled;
        let ex = excludes();
        if json_out {
            println!("{}", mcp::status_json(&drives, mcp_enabled, ex.len()));
        } else {
            println!("drives: {}", drives.iter().map(|c| format!("{c}:")).collect::<Vec<_>>().join(", "));
            println!("mcp_enabled: {mcp_enabled}");
            println!("excludes: {}", ex.len());
        }
        return;
    }
    if cmd == Some("--mcp") {
        mcp::run_stdio();
        return;
    }
    if cmd == Some("--serve") {
        serve_log(drive);
    }
    if matches!(cmd, Some("--serve" | "--install" | "--uninstall" | "--bench")) {
        let allow = args.iter().position(|a| a == "--allow").and_then(|i| args.get(i + 1)).cloned();
        let r = match cmd {
            Some("--serve") => serve(drive, allow),
            Some("--install") => install(),
            Some("--bench") => bench(drive, &args[1..]),
            _ => uninstall(),
        };
        if let Err(e) = r {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let q = args.join(" ");
    // content: queries are answered in this process (common/src/content.rs); the service is only asked for names
    if let Some(query) = up_content::parse(&q) {
        match up_content::search(&query, || true, |_| ()) {
            Some(paths) => paths.iter().for_each(|p| println!("{p}")),
            None => {
                eprintln!("{}", winrust_common::t!("для поиска по содержимому запустите службу rust-search и обновите её, если она устарела", "searching inside files needs the running rust-search service (update it if it is old)", ar: "يحتاج البحث داخل الملفات إلى خدمة rust-search العاملة (حدّثها إن كانت قديمة)", zh: "搜索文件内容需要运行 rust-search 服务。若版本过旧，请先更新", ja: "ファイル内を検索するには rust-search サービスを起動し、古い場合は更新してください", pt: "A pesquisa no conteúdo requer o serviço rust-search em execução. Atualize-o se for antigo.", cs: "Hledání v obsahu souborů vyžaduje spuštěnou službu rust-search. Starou verzi aktualizujte.", de: "Für die Inhaltssuche muss der Dienst rust-search laufen. Ältere Versionen bitte aktualisieren.", fr: "La recherche dans les fichiers nécessite le service rust-search en cours d’exécution. Mettez-le à jour si nécessaire.", tr: "Dosya içi arama için rust-search hizmetini başlatın. Eskiyse güncelleyin.", ko: "파일 내용 검색에는 실행 중인 rust-search 서비스가 필요합니다. 구버전이면 업데이트하세요.", tw: "搜尋檔案內容需要執行 rust-search 服務。如果版本過舊，請先更新。", uk: "для пошуку всередині файлів потрібна запущена служба rust-search (оновіть її, якщо вона застаріла)", es: "buscar dentro de archivos necesita el servicio rust-search en ejecución (actualízalo si está anticuado)", pl: "wyszukiwanie w plikach wymaga działającej usługi rust-search (zaktualizuj ją, jeśli jest stara)"));
                std::process::exit(1);
            }
        }
        return;
    }
    let terms = split_terms(&q);
    if terms.is_empty() {
        eprintln!("{}", winrust_common::t!("использование: rs [-d X] <запрос>...   |   rs [-d X] --serve", "usage: rs [-d X] <term>...   |   rs [-d X] --serve", ar: "الاستخدام: rs [-d X] <term>...   |   rs [-d X] --serve", zh: "用法：rs [-d X] <关键词>...   |   rs [-d X] --serve", ja: "使い方: rs [-d X] <検索語>...   |   rs [-d X] --serve", pt: "Uso: rs [-d X] <termo>...   |   rs [-d X] --serve", cs: "Použití: rs [-d X] <výraz>...   |   rs [-d X] --serve", de: "Aufruf: rs [-d X] <Suchbegriff>...   |   rs [-d X] --serve", fr: "Utilisation : rs [-d X] <terme>...   |   rs [-d X] --serve", tr: "Kullanım: rs [-d X] <terim>...   |   rs [-d X] --serve", ko: "사용법: rs [-d X] <검색어>...   |   rs [-d X] --serve", tw: "用法：rs [-d X] <關鍵字>...   |   rs [-d X] --serve", uk: "використання: rs [-d X] <term>...   |   rs [-d X] --serve", es: "uso: rs [-d X] <term>...   |   rs [-d X] --serve", pl: "użycie: rs [-d X] <tekst>...   |   rs [-d X] --serve"));
        std::process::exit(2);
    }

    // Ask every drive's service; a missing pipe only means that drive has none (or the user excluded the whole drive).
    let rules = excludes();
    let mut answered = false;
    let mut json_paths: Vec<String> = Vec::new();
    for d in explicit.map_or_else(drive_letters, |d| vec![d]) {
        match ask_excluding(d, &q, &rules) {
            Some(Ok(out)) => {
                answered = true;
                if json_out { json_paths.extend(out.lines().filter(|l| !l.is_empty()).map(str::to_string)); } else { print!("{out}"); }
            }
            Some(Err(e)) => {
                eprintln!("{}", winrust_common::tf!("служба для {d}: недоступна: {e}", "cannot reach the {d}: service: {e}", ar: "تعذر الوصول إلى {d}: الخدمة: {e}", zh: "无法连接到 {d}: 的搜索服务：{e}", ja: "{d}: のサービスに接続できません：{e}", pt: "Serviço de {d}: inacessível: {e}", cs: "Služba pro {d}: není dostupná: {e}", de: "Dienst für {d}: nicht erreichbar: {e}", fr: "Service de {d}: inaccessible : {e}", tr: "{d}: hizmetine ulaşılamıyor: {e}", ko: "{d}: 서비스에 연결할 수 없습니다: {e}", tw: "無法連線至 {d}: 的搜尋服務：{e}", uk: "не вдалося зв'язатися зі службою {d}: {e}", es: "no se puede conectar al servicio de {d}: {e}", pl: "nie można połączyć się z usługą {d}: {e}"));
                std::process::exit(1);
            }
            None => {}
        }
    }
    if answered {
        if json_out { println!("{}", mcp::search_json(&q, &json_paths)); }
        return;
    }
    // No service anywhere: scan the volume(s) ourselves. NTFS volumes are read through the MFT (needs an
    // admin shell); any other filesystem is searched by walking the directory tree (#159) — an explicit
    // `-d` reaches removable drives too, the implicit loop covers fixed non-NTFS ones.
    let targets: Vec<char> = match explicit {
        Some(d) => vec![d],
        None => {
            let mut v = fixed_ntfs_drives();
            v.extend(fixed_non_ntfs_drives());
            v
        }
    };
    for d in targets {
        let t = Instant::now();
        let rules: Vec<Exclude> = rules.iter().filter(|r| r.drive.is_none_or(|x| x == d)).cloned().collect();
        if is_ntfs(d) {
            let idx = open_volume(d).and_then(scan).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1);
            });
            eprintln!("{}", winrust_common::tf!("no server running; indexed {} entries on {d}: in {:?}", "no server running; indexed {} entries on {d}: in {:?}", tw: "搜尋服務未啟動，已為 {d}: 的 {} 個項目建立索引，耗時 {:?}", idx.len(), t.elapsed()));
            print!("{}", render(&idx, d, &terms, &rules));
        } else {
            match scan_dir_tree(d, &terms, &rules) {
                Ok(out) => print!("{out}"),
                Err(e) => eprintln!("{e}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Index {
        let mut idx = Index::new();
        idx.insert(5, 0, "Users"); // parent 0 is not in the index = volume root
        idx.insert(6, 5, "Docs");
        idx.insert(7, 6, "Report Final.TXT");
        idx.insert(8, 6, "report");
        idx.insert(10, 0, "WinSxS");
        idx.insert(11, 10, "hosts");
        idx.insert(12, 6, "hosts"); // longer path than the WinSxS one, but must still win
        idx
    }

    #[test]
    fn frn_sequence_bits_are_ignored_and_delete_rename_work() {
        let mut idx = sample();
        idx.insert((3 << 48) | 13, (9 << 48) | 6, "new.txt"); // real FRNs carry a sequence number up top
        assert_eq!(full_path(&idx, 'C', 13), "C:\\Users\\Docs\\new.txt");
        idx.insert(13, 6, "renamed.txt");
        idx.remove((3 << 48) | 7);
        assert_eq!(full_path(&idx, 'C', 13), "C:\\Users\\Docs\\renamed.txt");
        assert_eq!(query(&idx, 'C', &["report".into()], &[]).1, 1); // "Report Final.TXT" is gone
        assert_eq!(idx.len(), 7);
    }

    #[test]
    fn saving_does_not_hold_index_lock_or_lose_journal_changes() {
        let sh = Mutex::new(Shared { idx: sample(), jid: 42, usn: 100, dirty: true, sleeping: false });
        save_with(&sh, |bytes| {
            let (_, jid, usn) = Index::read_from(bytes).unwrap();
            assert_eq!((jid, usn), (42, 100));
            let mut g = sh.try_lock().expect("queries must run during disk I/O");
            g.usn += 1;
            g.dirty = true;
            Ok(())
        }).unwrap();
        assert!(sh.lock().unwrap().dirty);
        assert!(save_with(&sh, |_| Err(io::Error::other("disk full"))).is_err());
        assert!(sh.lock().unwrap().dirty);
        save_with(&sh, |bytes| {
            assert_eq!(Index::read_from(bytes).unwrap().2, 101);
            Ok(())
        }).unwrap();
        save_with(&sh, |_| panic!("clean index was written twice")).unwrap();
    }

    fn snapshot(idx: &Index) -> Vec<u8> {
        let mut b = Vec::new();
        idx.write_to(&mut b, 42, 1000).unwrap();
        b
    }

    #[test]
    fn snapshot_roundtrips_including_garbage_and_deletes() {
        let mut idx = sample();
        idx.insert(13, 6, "old name");
        idx.insert(13, 6, "new name"); // leaves garbage in the arena
        idx.remove(7);
        let (back, jid, usn) = Index::read_from(&snapshot(&idx)).unwrap();
        assert_eq!((jid, usn, back.len(), back.garbage), (42, 1000, idx.len(), idx.garbage));
        assert_eq!(full_path(&back, 'C', 13), "C:\\Users\\Docs\\new name");
        assert_eq!(query(&back, 'C', &["report".into()], &[]).1, 1); // record 7 stays deleted
    }

    #[test]
    fn walk_entries_link_children_to_their_directories_and_match() {
        let mut w = WalkIndex::new();
        w.insert_entry("", "Users", true);
        let docs = w.insert_entry("Users", "Docs", true).unwrap();
        w.insert_entry("Users", "readme.txt", false);
        w.insert_entry("Users\\Docs", "Report Final.TXT", false);
        assert_eq!(w.idx.len(), 4);
        assert_eq!(full_path(&w.idx, 'E', docs), "E:\\Users\\Docs");
        let (paths, total) = query(&w.idx, 'E', &["report".into()], &[]);
        assert_eq!(paths, vec!["E:\\Users\\Docs\\Report Final.TXT".to_string()]);
        assert_eq!(total, 1);
        // the drive prefix comes from the render call, not from the walk
        assert!(render(&w.idx, 'F', &["readme".into()], &[]).starts_with("F:\\Users\\readme.txt\n"));
    }

    #[test]
    fn the_walk_never_descends_a_reparse_point_and_honors_the_cap() {
        assert!(WalkIndex::descends(FILE_ATTRIBUTE_DIRECTORY), "a plain directory is walked");
        assert!(!WalkIndex::descends(FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT), "a junction is listed but not descended");
        assert!(!WalkIndex::descends(FILE_ATTRIBUTE_NORMAL), "files are not descended");
        assert!(!WalkIndex::descends(0), "no attributes means no descent");

        let mut capped = WalkIndex::new();
        capped.next = (WALK_MAX - 1) as u32;
        assert_eq!(capped.insert_entry("", "last.txt", false).map(|r| r as usize), Some(WALK_MAX - 1));
        assert_eq!(capped.insert_entry("", "one more.txt", false), None, "the cap stops feeding entries");
    }

    #[test]
    fn the_system_drive_is_ntfs_and_the_filters_agree() {
        assert!(is_ntfs('C'), "C: is NTFS on any normal Windows");
        assert!(fs_of('C').is_some());
        assert!(!fixed_non_ntfs_drives().contains(&'C'), "C: must not appear in the walk list");
        assert!(!fixed_ntfs_drives().contains(&'Q'), "a missing drive letter is neither list");
    }

    /// Live, only while the FAT32 test VHD of the walk tests is mounted as W: with a file containing
    /// "walkme" (see ROADMAP): content search does not care where the index came from — the served
    /// walk index answers `content:` queries exactly like the MFT one.
    #[test]
    fn content_query_runs_over_the_walk_index() {
        if fs_of('W').map(|fs| !fs.eq_ignore_ascii_case("FAT32")).unwrap_or(true) {
            return;
        }
        let idx = walk_index('W').unwrap();
        assert!(idx.len() >= 3, "the test volume holds at least the readme, a folder and the report");
        let sh = Mutex::new(Shared { idx, jid: 0, usn: 0, dirty: false, sleeping: false });
        let out = handle_content_query('W', &sh, "walkme", &[]);
        assert!(out.contains("readme"), "the readme with 'walkme' inside is a content hit: {out}");
    }

    #[test]
    fn corrupt_snapshots_are_rejected_not_trusted() {
        let good = snapshot(&sample());
        assert!(Index::read_from(&good).is_some());
        assert!(Index::read_from(&good[..good.len() - 1]).is_none(), "truncated");
        assert!(Index::read_from(&[good.clone(), vec![0]].concat()).is_none(), "trailing bytes");
        let mut bad_magic = good.clone();
        bad_magic[0] ^= 0xff;
        assert!(Index::read_from(&bad_magic).is_none(), "magic");
        let mut bad_utf8 = good.clone();
        *bad_utf8.last_mut().unwrap() = 0xff; // last byte of the arena: not valid UTF-8 (read back unchecked otherwise)
        assert!(Index::read_from(&bad_utf8).is_none(), "utf-8");
        let mut bad_count = good.clone();
        bad_count[8 + 4 * 8] ^= 1; // the `live` counter no longer matches the slots
        assert!(Index::read_from(&bad_count).is_none(), "live count");
        assert!(Index::read_from(&[]).is_none());
    }

    #[test]
    fn start_menu_shortcuts_come_first() {
        let mut idx = sample();
        idx.insert(30, 0, "ProgramData");
        idx.insert(31, 30, "Start Menu");
        idx.insert(32, 31, "Programs");
        idx.insert(33, 32, "My Editor.lnk");
        idx.insert(34, 6, "editor"); // exact name match, but not an app shortcut
        idx.insert(35, 6, "My Editor.lnk"); // .lnk outside the Start Menu (not Recent): second tier, after the apps
        let (p, _) = query(&idx, 'C', &["editor".into()], &[]);
        assert_eq!(p[0], "C:\\ProgramData\\Start Menu\\Programs\\My Editor.lnk");
        assert!(p[1].ends_with("My Editor.lnk") && !p[1].contains("Start Menu"), "other shortcuts come right after the apps");
        assert_eq!(p[2], "C:\\Users\\Docs\\editor");
    }

    #[test]
    fn contains_ascii_ci_handles_case_and_length() {
        assert!(contains_ascii_ci("Report Final.TXT", "final"));
        assert!(!contains_ascii_ci("abc", "abcd"));
        assert!(contains_ascii_ci("anything", ""));
    }

    #[test]
    fn bounded_candidates_match_a_full_sort() {
        let mut idx = Index::new();
        let mut expected = Vec::new();
        for i in 1..=24_000u32 {
            let name = match i % 101 {
                0 => "Tool.EXE",
                1 => "My Tool.LNK",
                2 => "tool",
                3 => "工具 TOOL.txt",
                4 => "unrelated",
                _ => "Tool README.md",
            };
            idx.insert(i as u64, 0, name);
            let n = name.to_lowercase();
            if n.contains("tool") {
                let rank = if n == "tool" { 0 } else if n.starts_with("tool") { 1 } else { 2 };
                expected.push((!(n.ends_with(".lnk") || n.ends_with(".exe")), rank, n.len(), i));
            }
        }
        let (mut hits, total) = idx.candidates(&split_terms("Tool"));
        assert_eq!(total, expected.len());
        expected.sort_unstable();
        hits.sort_unstable();
        assert_eq!(hits, &expected[..CAND]);
    }

    #[test]
    fn recent_shortcuts_do_not_push_apps_out_of_the_reply() {
        let mut idx = Index::new();
        idx.insert(1, 0, "Windows");
        idx.insert(2, 1, "Recent");
        for i in 0..SHOW as u64 {
            idx.insert(i + 3, 2, &format!("Code {i}.lnk"));
        }
        idx.insert(1001, 0, "Code.EXE");
        let reply = render(&idx, 'C', &split_terms("CODE"), &[]);
        assert_eq!(reply.lines().next(), Some(r"C:\Code.EXE"));
        assert_eq!(reply.lines().count(), SHOW + 1);
        assert!(reply.ends_with("... 1 more (page:2)\n"));
    }

    #[test]
    fn mixed_terms_match_the_lowercased_name_and_keep_original_spelling() {
        let mut idx = Index::new();
        idx.insert(1, 0, "报告 ÄPFEL.TXT");
        idx.insert(2, 0, "Äpfel.txt");
        idx.insert(3, 0, "报告.txt");
        idx.insert(4, 0, "REPORT.TXT");
        idx.insert(5, 0, "Kelvin.exe");
        let (paths, total) = query(&idx, 'D', &split_terms("  TXT  报告 Äpfel "), &[]);
        assert_eq!(total, 1);
        assert_eq!(paths, [r"D:\报告 ÄPFEL.TXT"]);
        assert_eq!(query(&idx, 'D', &split_terms("kelvin"), &[]).1, 1);
    }

    #[test]
    fn leading_star_matches_a_name_suffix() {
        assert!(term_matches("report123", "*123"));
        assert!(!term_matches("report123.xls", "*123"));
        assert!(term_matches("report123.xls", "123"));
        assert!(term_matches("RÉSUMÉ", "*mé"));
        assert!(!term_matches("report123", "*"));
        assert!(term_matches("Song.MP3", "*.mp3"));
        assert!(!term_matches("song.mp3.txt", "*.mp3"));
        assert!(!term_matches("a", "*.mp3"));
        assert!(term_matches("my.mp3.bak", ".mp3"));
    }

    // cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_query_over_1_5m_names() {
        let mut idx = Index::new();
        for i in 1..=1_500_000u64 {
            let prefix = if i % 100 == 0 { "报告" } else { "Some" };
            idx.insert(i, 0, &format!("{prefix}_File_Name_{i}.dat"));
        }
        for q in ["name_77", "报告", "file 报告", "dat"] {
            let terms = split_terms(q);
            let (_, total) = query(&idx, 'C', &terms, &[]);
            let mut times = [Duration::ZERO; 9];
            for elapsed in &mut times {
                let t = Instant::now();
                let (_, hits) = query(&idx, 'C', &terms, &[]);
                *elapsed = t.elapsed();
                assert_eq!(hits, total);
            }
            times.sort_unstable();
            eprintln!("{q:?} over {} names: median {:?}, {total} hits", idx.len(), times[times.len() / 2]);
        }
    }

    // cargo test --release bench_exclusions -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_exclusions_over_1_5m_names_six_folders_deep() {
        let mut idx = Index::new();
        for (i, n) in ["Users", "Alice", "src", "app", "node_modules", "pkg"].iter().enumerate() {
            idx.insert(10 + i as u64, if i == 0 { 0 } else { 9 + i as u64 }, n);
        }
        for i in 100..1_500_000u64 {
            idx.insert(i, 15, &format!("Some_File_Name_{i}.dat"));
        }
        // none of them matches: the worst case, every hit is walked up to the root and kept
        let rules = parse_excludes("C:\\Temp\nbuild\n.git\nAppData\\Local\\Temp");
        for terms in [["name_77".to_string()], ["file".to_string()]] {
            let t = Instant::now();
            let (_, all) = query(&idx, 'C', &terms, &[]);
            let plain = t.elapsed();
            let t = Instant::now();
            let (_, left) = query(&idx, 'C', &terms, &rules);
            eprintln!("{terms:?}: {all} hits in {plain:?}; with 4 exclusions {left} hits in {:?}", t.elapsed());
        }
    }

    #[test]
    #[ignore]
    fn bench_snapshot_of_1_5m_names() {
        let mut idx = Index::new();
        for i in 1..1_500_000u64 {
            idx.insert(i, 5, &format!("Some_File_Name_{i}.dat"));
        }
        let (t, b) = (Instant::now(), snapshot(&idx));
        let w = t.elapsed();
        let t = Instant::now();
        assert!(Index::read_from(&b).is_some());
        eprintln!("snapshot {} MB: write {w:?}, load+validate {:?}", b.len() >> 20, t.elapsed());
    }

    #[test]
    fn compaction_keeps_live_names() {
        let mut idx = sample();
        let big = "x".repeat(1000);
        for _ in 0..9000 {
            idx.insert(20, 6, &big); // each rewrite orphans 1000 bytes -> triggers compact() past 8 MB
        }
        assert!(idx.arena.len() < 4 << 20, "arena was not compacted: {}", idx.arena.len());
        assert_eq!(idx.get(20).unwrap().1, big);
        assert_eq!(full_path(&idx, 'C', 12), "C:\\Users\\Docs\\hosts");
    }

    #[test]
    fn os_component_stores_rank_last_within_a_tie() {
        let (p, total) = query(&sample(), 'C', &["hosts".into()], &[]);
        assert_eq!(total, 2);
        assert_eq!(p, vec!["C:\\Users\\Docs\\hosts", "C:\\WinSxS\\hosts"]);
    }

    #[test]
    fn exe_files_rank_first() {
        let mut idx = sample();
        idx.insert(20, 6, "tool.txt");
        idx.insert(21, 0, "tooling.exe"); // longer name and path than tool.txt, must still be first
        let (p, _) = query(&idx, 'C', &["tool".into()], &[]);
        assert_eq!(p[0], "C:\\tooling.exe");
    }

    #[test]
    fn url_and_bat_files_survive_caps_and_outrank_folders() {
        let mut idx = Index::new();
        idx.insert(1, 0, "Users");
        idx.insert(2, 1, "Desktop");
        idx.insert(6000, 2, "Marvel Rivals.url");
        idx.insert(6001, 2, "Grammar Correct.bat");
        idx.insert(6002, 2, "grammar.cmd");
        for i in 0..1050u64 {
            idx.insert(10 + i, 0, &format!("d{i}"));
            idx.insert(2000 + i, 10 + i, "grammar");
            idx.insert(4000 + i, 10 + i, "Marvel Rivals");
        }
        let (p, _) = query(&idx, 'C', &["grammar".into()], &[]);
        assert_eq!(p[0], "C:\\Users\\Desktop\\grammar.cmd");
        assert_eq!(p[1], "C:\\Users\\Desktop\\Grammar Correct.bat");
        let (p, _) = query(&idx, 'C', &["marvel".into(), "rivals".into()], &[]);
        assert_eq!(p[0], "C:\\Users\\Desktop\\Marvel Rivals.url");
    }

    #[test]
    fn content_search_lists_files_under_the_folder_by_extension() {
        let out = list_files(&sample(), 'C', "c:\\users\u{2}txt", &[]);
        assert_eq!(out, "\u{2}ok\nC:\\Users\\Docs\\Report Final.TXT");
        assert_eq!(list_files(&sample(), 'C', "C:\\WinSxS\u{2}txt", &[]), "\u{2}ok\n");
    }

    #[test]
    fn resolves_paths() {
        assert_eq!(full_path(&sample(), 'C', 7), "C:\\Users\\Docs\\Report Final.TXT");
    }

    #[test]
    fn ranks_exact_then_prefix_and_requires_all_terms() {
        let idx = sample();
        let (p, total) = query(&idx, 'C', &["report".into()], &[]);
        assert_eq!(total, 2);
        assert_eq!(p[0], "C:\\Users\\Docs\\report");
        assert_eq!(p[1], "C:\\Users\\Docs\\Report Final.TXT");
        assert_eq!(query(&idx, 'C', &["report".into(), "txt".into()], &[]).1, 1);
        assert_eq!(query(&idx, 'C', &["nope".into()], &[]).1, 0);
    }

    #[test]
    fn rebuild_backoff_grows_and_resets_after_stable_run() {
        let b = next_backoff(15, Duration::from_secs(2));
        assert_eq!(b, 30);
        let b = next_backoff(b, Duration::from_secs(5));
        assert_eq!(b, 60);
        let b = next_backoff(b, Duration::from_secs(5));
        assert_eq!(b, 120);
        let b = next_backoff(b, Duration::from_secs(5));
        assert_eq!(b, 120);
        assert_eq!(next_backoff(b, Duration::from_secs(60)), 15);
    }

    #[test]
    fn filename_pages_reach_every_match_across_candidate_blocks() {
        let mut idx = sample();
        for i in 0..3939 {
            idx.insert(100 + i, 6, &format!("photo-{i:04}.jpg"));
        }
        let search = |q: &str| render(&idx, 'C', &split_terms(q), &[]);
        let first = search("photo *.jpg");
        assert_eq!(first, search("page:1 photo *.jpg"));
        assert!(first.ends_with("... 3839 more (page:2)\n"));
        let mut all = std::collections::HashSet::new();
        for page in 1..=40 {
            let reply = search(&format!("page:{page} photo *.jpg"));
            let paths: Vec<_> = reply.lines().filter(|l| !l.starts_with("... ")).collect();
            assert_eq!(paths.len(), if page == 40 { 39 } else { SHOW });
            for path in paths { assert!(all.insert(path.to_string()), "{path} listed twice"); }
        }
        assert_eq!(all.len(), 3939);
        assert!(search("page:41 photo").is_empty());
        assert_eq!(search("page:11 photo"), search("page:11 photo"));
    }

    #[test]
    fn pages_validate_offsets_and_exclude_before_counting() {
        let mut idx = sample();
        idx.insert(40, 0, "Tmp");
        for i in 0..202 {
            idx.insert(100 + i, if i % 2 == 0 { 40 } else { 6 }, &format!("photo-{i}.jpg"));
        }
        let search = |q: &str| render(&idx, 'C', &split_terms(q), &parse_excludes(r"C:\Tmp"));
        for bad in ["page:0 photo", "page:-1 photo", "page:no photo", "page:2", "page:18446744073709551615 photo"] {
            assert!(search(bad).is_empty());
        }
        let second = search("PAGE:2 photo");
        assert_eq!(second.lines().count(), 1);
        assert!(second.starts_with(r"C:\Users\Docs\photo-"));
        assert!(search("page:3 photo").is_empty());
    }

    #[test]
    fn excluded_folders_are_not_hits_and_cannot_crowd_out_the_rest() {
        let mut idx = sample();
        idx.insert(40, 0, "Tmp");
        for i in 0..150u64 {
            idx.insert(100 + i, 40, &format!("r{i}.json")); // C:\Tmp\r0.json: shorter than any real hit, so it fills the rows
        }
        idx.insert(41, 6, "real.json");
        let json = [".json".to_string()];
        let (p, total) = query(&idx, 'C', &json, &[]);
        assert_eq!((total, p.len()), (151, SHOW));
        assert!(!p.iter().any(|p| p.ends_with("real.json")), "without exclusions the folder takes every row");

        let (p, total) = query(&idx, 'C', &json, &parse_excludes(r"C:\Tmp"));
        assert_eq!((total, p), (1, vec![r"C:\Users\Docs\real.json".to_string()]));
        assert_eq!(query(&idx, 'C', &["tmp".into()], &parse_excludes(r"c:\tmp")).1, 0, "the folder itself");
        assert_eq!(query(&idx, 'C', &json, &parse_excludes(r"D:\Tmp")).1, 151, "another drive's folder");
        assert_eq!(query(&idx, 'C', &json, &parse_excludes("tmp")).1, 1, "a name without a drive: anywhere");
        assert_eq!(query(&idx, 'C', &["report".into()], &parse_excludes(r"Users\Docs")).1, 0);
        assert!(excluded(&idx, 'C', 7, &parse_excludes("docs")) && !excluded(&idx, 'C', 11, &parse_excludes("docs")));
    }

    #[test]
    fn reinstall_keeps_disabled_drive_tasks_off() {
        let s = task_script(&['C', 'W'], r"C:\Program Files\rs-search\rs.exe", "S-1-5-21-1-2-3-1001");
        let (off, reg) = (s.find("$off = ").unwrap(), s.find("Register-ScheduledTask").unwrap());
        assert!(off < reg, "the disabled tasks are read before they are replaced");
        assert!(s[..reg].contains("Where-Object State -eq 'Disabled'"));
        assert!(s.contains("foreach ($d in 'C','W')"));
        assert!(s[reg..].contains("if ($off -contains $n) { Disable-ScheduledTask -TaskName $n"), "{s}");
        assert!(s.contains(r#"-Execute 'C:\Program Files\rs-search\rs.exe' -Argument "-d $d --serve --allow S-1-5-21-1-2-3-1001""#), "{s}");
    }
}
