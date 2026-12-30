//! Crash containment: a top-level SEH filter plus a panic hook leave a minidump and a one-line log when the
//! process dies, so a dead topbar or rs-shell leaves evidence instead of a black screen. One call at the top of
//! every main(): `winrust_common::crash::install("topbar")`. Dumps go to `%LOCALAPPDATA%\WinRust\crash`
//! (`<app>-<time>-<pid>.dmp`); the installer registers the same folder as WER LocalDumps, so a crash that
//! escapes this filter (or a filter that cannot write) is still caught by Windows. The filter path never
//! allocates and never locks — the heap or a lock may be the very thing that crashed — it works on stack
//! buffers and raw Win32 only. A stack overflow is best-effort: the filter then runs on the overflowed stack
//! with little room left. Rust panics never reach the filter (they unwind and abort, and fail-fast bypasses
//! handlers), so the panic hook is their whole record: the crash.log line gains raw frame addresses, and the
//! symbolized trace goes to `backtrace.log` beside it — file:line names appear there when the build's pdb sits
//! next to the exe.
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
};

// The filter's data, resolved once at install: the app name and the dump folder as leaked UTF-8 / UTF-16, so the
// crash path only reads atomics (a Mutex or a Vec there could itself be the crash).
static APP_PTR: AtomicUsize = AtomicUsize::new(0);
static APP_LEN: AtomicUsize = AtomicUsize::new(0);
static DIR_PTR: AtomicUsize = AtomicUsize::new(0);
static DIR_LEN: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);
static IN_FILTER: AtomicBool = AtomicBool::new(false);

/// Newest dumps of all apps together, kept by the install-time pruning.
const MAX_DUMPS: usize = 20;

/// The dump folder: `%LOCALAPPDATA%\WinRust\crash` (temp when LOCALAPPDATA is missing), or the WINRUST_CRASH_DIR
/// override verbatim (tests). The installer registers the same path as WER LocalDumps.
pub fn dump_dir() -> PathBuf {
    match std::env::var_os("WINRUST_CRASH_DIR") {
        Some(d) => PathBuf::from(d),
        None => crate::config::data_dir().join("crash"),
    }
}

/// Installs the filter and the panic hook. Idempotent per process; the folder is created and old dumps are
/// pruned here, so the crash path itself does neither.
pub fn install(app: &'static str) {
    if INSTALLED.swap(true, Relaxed) {
        return;
    }
    let dir = dump_dir();
    let _ = std::fs::create_dir_all(&dir);
    APP_PTR.store(app.as_ptr() as usize, Relaxed);
    APP_LEN.store(app.len(), Relaxed);
    let wide: &'static [u16] = Box::leak(dir.as_os_str().encode_wide().collect::<Vec<u16>>().into_boxed_slice());
    DIR_PTR.store(wide.as_ptr() as usize, Relaxed);
    DIR_LEN.store(wide.len(), Relaxed);
    prune_dumps(&dir);
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_panic(info);
        prev(info); // the default hook still prints to stderr for the console programs
    }));
    use windows_sys::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter;
    // dbghelp must already be in the process before the filter runs: MiniDumpWriteDump loads it on demand, and a
    // crash under the loader lock (inside DllMain) would deadlock there instead of dumping.
    // Load strictly from System32 so an elevated process never loads a planted dbghelp.dll from app dir/cwd/PATH.
    let _ = crate::load_system_dll("dbghelp.dll");
    unsafe { SetUnhandledExceptionFilter(Some(filter)) };
}

/// What the filter does, without crashing: a minidump of this very process in `dir`, plus the crash.log line.
/// Used by the tests (and handy for a `--crash-test` flag); returns the dump path.
pub fn self_dump(dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
    let mut out = None;
    if !try_dump_in(&wide, b"test", std::ptr::null(), &mut out) {
        return Err(std::io::Error::other("minidump write failed"));
    }
    out.ok_or_else(|| std::io::Error::other("no dump path"))
}

/// The filter: write the dump, log the line, then return EXCEPTION_EXECUTE_HANDLER so the process ends here —
/// no WER dialog and no JIT prompt for a shell we own. Reentered (a crash inside the filter itself) writes
/// nothing and just ends the process.
unsafe extern "system" fn filter(ep: *const windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS) -> i32 {
    unsafe {
        if !IN_FILTER.swap(true, Relaxed) {
            let (dir, dir_len) = (DIR_PTR.load(Relaxed), DIR_LEN.load(Relaxed));
            let (app, app_len) = (APP_PTR.load(Relaxed), APP_LEN.load(Relaxed));
            if dir != 0 && dir_len > 0 && app != 0 {
                let dir = std::slice::from_raw_parts(dir as *const u16, dir_len);
                let app = std::slice::from_raw_parts(app as *const u8, app_len);
                try_dump_in(dir, app, ep, &mut None);
            }
        }
    }
    windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_EXECUTE_HANDLER
}

/// The filter body, shared with `self_dump`: `<app>-<yyyymmdd>-<hhmmss>-<pid>.dmp` into `dir`, one line into
/// crash.log. false = the dump did not happen (still logged). `out` receives the dump path when wanted.
fn try_dump_in(
    dir: &[u16],
    app: &[u8],
    ep: *const windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS,
    out: &mut Option<PathBuf>,
) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ},
        System::{Diagnostics::Debug::{self, MINIDUMP_TYPE}, Threading::{GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId}},
    };
    // MINIDUMP_NORMAL (0) is not exported by windows-sys; the type alias is.
    const MINIDUMP_NORMAL: MINIDUMP_TYPE = 0;
    let mut name = [0u16; 320];
    let mut n = 0usize;
    if dir.len() + app.len() + 48 > name.len() {
        return false;
    }
    for &c in dir {
        name[n] = c;
        n += 1;
    }
    name[n] = b'\\' as u16;
    n += 1;
    put_str(&mut name, &mut n, app);
    name[n] = b'-' as u16;
    n += 1;
    let (y, mo, d, h, mi, s) = time_parts();
    let pid = unsafe { GetCurrentProcessId() };
    put_num(&mut name, &mut n, y as u64, 4);
    put_num(&mut name, &mut n, mo as u64, 2);
    put_num(&mut name, &mut n, d as u64, 2);
    name[n] = b'-' as u16;
    n += 1;
    put_num(&mut name, &mut n, h as u64, 2);
    put_num(&mut name, &mut n, mi as u64, 2);
    put_num(&mut name, &mut n, s as u64, 2);
    name[n] = b'-' as u16;
    n += 1;
    put_num(&mut name, &mut n, pid as u64, 0);
    put_str(&mut name, &mut n, b".dmp");
    name[n] = 0;

    let h = unsafe {
        CreateFileW(name.as_ptr(), GENERIC_WRITE, FILE_SHARE_READ, std::ptr::null(), CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut())
    };
    let mut dumped = false;
    if h != INVALID_HANDLE_VALUE && !h.is_null() {
        let mei = Debug::MINIDUMP_EXCEPTION_INFORMATION {
            ThreadId: unsafe { GetCurrentThreadId() },
            ExceptionPointers: ep.cast_mut(),
            ClientPointers: 0, // the exception pointers live in this process, not in the debugger's
        };
        dumped = unsafe {
            Debug::MiniDumpWriteDump(GetCurrentProcess(), pid, h, MINIDUMP_NORMAL, &mei, std::ptr::null(), std::ptr::null())
        } != 0;
        unsafe { CloseHandle(h) };
    }

    // One ASCII line (no paths, no user data) into crash.log: greppable, small, and safe to append after the dump.
    let mut line = [0u8; 160];
    let mut m = 0usize;
    put_str(&mut line, &mut m, app);
    put_str(&mut line, &mut m, b" pid=");
    put_num(&mut line, &mut m, pid as u64, 0);
    put_str(&mut line, &mut m, b" tid=");
    put_num(&mut line, &mut m, unsafe { GetCurrentThreadId() } as u64, 0);
    let (code, addr) = if ep.is_null() {
        (0u32, 0usize)
    } else {
        let r = unsafe { *(*ep).ExceptionRecord };
        (r.ExceptionCode as u32, r.ExceptionAddress as usize)
    };
    put_str(&mut line, &mut m, b" code=0x");
    put_hex(&mut line, &mut m, code as usize, 8);
    put_str(&mut line, &mut m, b" at=0x");
    put_hex(&mut line, &mut m, addr, 16);
    put_str(&mut line, &mut m, b" dump=");
    put_str(&mut line, &mut m, if dumped { b"yes" } else { b"no" });
    put_str(&mut line, &mut m, b"\r\n");
    append_log(dir, b"crash.log", &line[..m]);

    if dumped {
        *out = Some(PathBuf::from(OsString::from_wide(&name[..n])));
    }
    dumped
}

/// `<dir>\<name>`, one open-at-end + write per line: nothing needs to stay open, errors are ignored (a crash
/// log must never turn into the second crash).
fn append_log(dir: &[u16], name: &[u8], line: &[u8]) {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{FILE_END, FILE_SHARE_READ, OPEN_ALWAYS, CreateFileW, SetFilePointer, WriteFile},
    };
    let mut p = [0u16; 320];
    let mut n = 0usize;
    if dir.len() + name.len() + 1 > p.len() {
        return;
    }
    for &c in dir {
        p[n] = c;
        n += 1;
    }
    p[n] = b'\\' as u16;
    n += 1;
    put_str(&mut p, &mut n, name);
    p[n] = 0;
    let h = unsafe { CreateFileW(p.as_ptr(), GENERIC_WRITE, FILE_SHARE_READ, std::ptr::null(), OPEN_ALWAYS, 0, std::ptr::null_mut()) };
    if h != INVALID_HANDLE_VALUE && !h.is_null() {
        unsafe {
            SetFilePointer(h, 0, std::ptr::null_mut(), FILE_END);
            WriteFile(h, line.as_ptr().cast(), line.len() as u32, std::ptr::null_mut(), std::ptr::null_mut());
            CloseHandle(h);
        }
    }
}

/// The panic hook's line: panics do not reach the SEH filter (they unwind and abort in Rust), so they are logged
/// here, same file, same format minus the exception code, plus raw frame addresses; the symbolized trace goes to
/// backtrace.log. force_capture walks the stack without touching the panicking machinery; this path may allocate
/// (a logic panic means the heap is fine) where the SEH filter may not.
fn log_panic(info: &std::panic::PanicHookInfo<'_>) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| log_panic_inner(info)));
}

fn log_panic_inner(info: &std::panic::PanicHookInfo<'_>) {
    let (dir, dir_len) = (DIR_PTR.load(Relaxed), DIR_LEN.load(Relaxed));
    if dir == 0 || dir_len == 0 {
        return;
    }
    let dir = unsafe { std::slice::from_raw_parts(dir as *const u16, dir_len) };
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    let mut msg = match info.payload().downcast_ref::<&str>() {
        Some(s) => (*s).to_string(),
        None => info.payload().downcast_ref::<String>().cloned().unwrap_or_else(|| "panic".into()),
    };
    let mut cut = 200.min(msg.len());
    while cut > 0 && !msg.is_char_boundary(cut) {
        cut -= 1;
    }
    msg.truncate(cut);
    let loc = info.location().map_or("?".into(), |l| format!("{}:{}", l.file(), l.line()));
    let mut line = format!(
        "panic {} pid={} tid={} at {} msg={}",
        app_name(),
        unsafe { GetCurrentProcessId() },
        unsafe { GetCurrentThreadId() },
        loc,
        msg
    );
    let bt = std::backtrace::Backtrace::force_capture();
    // The stable Backtrace API is Display-only: frames carry symbol names when the pdb sits beside the exe,
    // bare 0x… addresses when it does not. Collect the hex tokens (newest first, capped) for the one-line
    // record either way.
    let text = format!("{bt}");
    let mut addrs = String::new();
    let mut count = 0usize;
    for tok in text.split_whitespace() {
        let hex = tok.strip_prefix("0x").unwrap_or("");
        if count < 24 && !hex.is_empty() && hex.len() <= 16 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            addrs.push(' ');
            addrs.push_str(tok);
            count += 1;
        }
    }
    if !addrs.is_empty() {
        line.push_str(" bt=");
        line.push_str(&addrs[1..]); // bt=0x… 0x…, newest frame first
    }
    // The audited RefCells of this thread (common::borrowlog): when the panic is the TLS re-entry class
    // ("already borrowed"), the open borrows and their call sites name the conflict directly.
    let borrows = crate::borrowlog::snapshot();
    if !borrows.is_empty() {
        line.push_str(" borrows=[");
        line.push_str(&borrows);
        line.push(']');
    }
    line.push_str("\r\n");
    append_log(dir, b"crash.log", line.as_bytes());
    append_log(dir, b"backtrace.log", format!("{line}{text}\r\n").as_bytes());
}

/// Install-time pruning: the newest `MAX_DUMPS` dumps of all apps together stay, the rest go (an unattended
/// install must not fill the disk). Ties fall back to the file name, so rapid dumps still sort stably.
fn prune_dumps(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut dumps: Vec<(PathBuf, std::time::SystemTime)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "dmp"))
        .filter_map(|e| {
            let t = e.metadata().ok()?.modified().ok()?;
            Some((e.path(), t))
        })
        .collect();
    if dumps.len() <= MAX_DUMPS {
        return;
    }
    dumps.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    for (p, _) in &dumps[..dumps.len() - MAX_DUMPS] {
        let _ = std::fs::remove_file(p);
    }
}

fn app_name() -> &'static str {
    let (p, l) = (APP_PTR.load(Relaxed), APP_LEN.load(Relaxed));
    if p == 0 {
        return "winrust";
    }
    unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(p as *const u8, l)) }
}

/// `s` as one element per byte (`u16` for Win32 paths, `u8` for the log line), always leaving one slot for a nul.
fn put_str<T: From<u8>>(buf: &mut [T], n: &mut usize, s: &[u8]) {
    for &c in s {
        if *n + 1 >= buf.len() {
            return;
        }
        buf[*n] = c.into();
        *n += 1;
    }
}

/// `v` as decimal, zero-padded to `width` digits (width 0: as short as the number is).
fn put_num<T: From<u8>>(buf: &mut [T], n: &mut usize, v: u64, width: usize) {
    let mut b = [0u8; 20];
    let mut i = b.len();
    let mut v = v;
    loop {
        i -= 1;
        b[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    while i + width > b.len() {
        i -= 1;
        b[i] = b'0';
    }
    put_str(buf, n, &b[i..]);
}

/// `v` as lowercase hex, zero-padded to `width` digits.
fn put_hex<T: From<u8>>(buf: &mut [T], n: &mut usize, v: usize, width: usize) {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut b = [0u8; 16];
    let mut i = b.len();
    let mut v = v;
    loop {
        i -= 1;
        b[i] = D[v & 0xf];
        v >>= 4;
        if v == 0 {
            break;
        }
    }
    while i + width > b.len() {
        i -= 1;
        b[i] = b'0';
    }
    put_str(buf, n, &b[i..]);
}

/// Local time as (y, mo, d, h, mi, s) for the dump file name.
fn time_parts() -> (u32, u32, u32, u32, u32, u32) {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    (t.wYear as u32, t.wMonth as u32, t.wDay as u32, t.wHour as u32, t.wMinute as u32, t.wSecond as u32)
}

/// What upstream's programs call first in `main`: the fork's filter and panic hook do this and more (a minidump,
/// `crash.log`, the symbolized `backtrace.log`), so the name only decides the log line.
pub fn log_panics(name: &'static str) {
    install(name);
}

/// Adds one crash to `file`: for a hook that does more than write.
pub fn record(file: &Path, what: &dyn std::fmt::Display) {
    use std::io::Write as _;
    const MAX: u64 = 256 * 1024; // past this size the file starts anew
    if let Some(dir) = file.parent() { let _ = crate::user_fs::create_dir_all(dir); }
    let anew = file.metadata().is_ok_and(|m| m.len() > MAX);
    let Ok(mut f) = crate::user_fs::run(|| std::fs::OpenOptions::new().create(true).write(true).append(!anew).truncate(anew).open(file)) else { return };
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // the text first: when memory has run out, the stack may not come
    let _ = writeln!(f, "[{secs}] {} {what}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(f, "{}", std::backtrace::Backtrace::force_capture());
}

#[cfg(test)]
mod tests {
    use super::*;

    // MiniDumpWriteDump on the current process is not thread-safe across parallel test threads.
    static DUMP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("winrust-crash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn dump_of_this_process_is_a_valid_minidump() {
        let _guard = DUMP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tmp("selfdump");
        let p = self_dump(&dir).expect("self dump");
        let b = std::fs::read(&p).unwrap();
        assert_eq!(&b[..4], b"MDMP", "the dump must start with the minidump magic");
        assert!(b.len() > 1024, "a dump of {} bytes is no dump", b.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_dump_logs_a_line() {
        let _guard = DUMP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tmp("log");
        let _ = self_dump(&dir);
        let s = std::fs::read_to_string(dir.join("crash.log")).unwrap_or_default();
        assert!(s.contains("test pid=") && s.contains("dump=yes"), "the log line is missing: {s:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pruning_keeps_the_newest() {
        let dir = tmp("prune");
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..MAX_DUMPS + 5 {
            let f = std::fs::File::create(dir.join(format!("x-20260101-0000{i:02}-1.dmp"))).unwrap();
            f.set_times(std::fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(i as u64))).unwrap();
        }
        prune_dumps(&dir);
        let left = std::fs::read_dir(&dir).unwrap().filter_map(Result::ok).count();
        assert_eq!(left, MAX_DUMPS);
        assert!(!dir.join("x-20260101-000000-1.dmp").exists(), "the oldest five must go first");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dump_dir_follows_the_override() {
        // set_var/remove_var are unsafe in edition 2024; no other test reads this variable while it is set.
        unsafe { std::env::set_var("WINRUST_CRASH_DIR", r"D:\x") };
        assert_eq!(dump_dir(), PathBuf::from(r"D:\x"));
        unsafe { std::env::remove_var("WINRUST_CRASH_DIR") };
    }
}
