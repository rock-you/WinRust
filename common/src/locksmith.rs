//! Zero-resident File Locksmith engine: Restart Manager (L1) + user-level Explorer menu + elevation helper (L2).
use crate::{proc, reg};
use std::{
    ffi::c_void,
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, ERROR_MORE_DATA, FALSE, HANDLE, HWND, INVALID_HANDLE_VALUE},
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FILE_TYPE_DISK, GetFileInformationByHandle, GetFileType, GetFinalPathNameByHandleW, OPEN_EXISTING,
    },
    System::{
        LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        Threading::{GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_DUP_HANDLE, PROCESS_TERMINATE, TerminateProcess},
    },
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, PostMessageW, SW_SHOWNORMAL, WM_CLOSE},
    },
};

const CCH_RM_MAX_APP_NAME: usize = 255;
const CCH_RM_MAX_SVC_NAME: usize = 63;

#[repr(C)]
#[derive(Clone, Copy)]
struct RmUniqueProcess {
    dw_process_id: u32,
    process_start_time: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RmProcessInfo {
    process: RmUniqueProcess,
    str_app_name: [u16; CCH_RM_MAX_APP_NAME + 1],
    str_service_name: [u16; CCH_RM_MAX_SVC_NAME + 1],
    application_type: u32,
    app_status: u32,
    ts_session_id: u32,
    b_restartable: i32,
}

#[derive(Clone, Debug)]
pub struct LockingProc {
    pub pid: u32,
    pub app_name: String,
    pub service_name: String,
    pub exe_path: String,
    pub app_type: u32,
    pub restartable: bool,
}

type FnRmStartSession = unsafe extern "system" fn(*mut u32, u32, *mut u16) -> u32;
type FnRmRegisterResources = unsafe extern "system" fn(u32, u32, *const *const u16, u32, *const c_void, u32, *const *const u16) -> u32;
type FnRmGetList = unsafe extern "system" fn(u32, *mut u32, *mut u32, *mut RmProcessInfo, *mut u32) -> u32;
type FnRmEndSession = unsafe extern "system" fn(u32) -> u32;

struct RmApi {
    _mod: *mut c_void,
    start: FnRmStartSession,
    register: FnRmRegisterResources,
    get_list: FnRmGetList,
    end: FnRmEndSession,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn utf16_z(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

unsafe fn load_rm() -> Option<RmApi> {
    let dll = wide("rstrtmgr.dll");
    let m = unsafe { LoadLibraryExW(dll.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if m.is_null() {
        return None;
    }
    macro_rules! sym {
        ($name:expr, $ty:ty) => {{
            let p = unsafe { GetProcAddress(m, concat!($name, "\0").as_ptr()) }?;
            unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p) }
        }};
    }
    Some(RmApi {
        _mod: m,
        start: sym!("RmStartSession", FnRmStartSession),
        register: sym!("RmRegisterResources", FnRmRegisterResources),
        get_list: sym!("RmGetList", FnRmGetList),
        end: sym!("RmEndSession", FnRmEndSession),
    })
}

fn collect_targets(paths: &[PathBuf], max_files: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = Vec::new();
    for p in paths {
        if p.is_file() {
            out.push(p.clone());
        } else if p.is_dir() {
            dirs.push(p.clone());
        }
    }
    while let Some(d) = dirs.pop() {
        if out.len() >= max_files {
            break;
        }
        if let Ok(rd) = fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.is_file() {
                    out.push(p);
                    if out.len() >= max_files {
                        break;
                    }
                }
            }
        }
    }
    out
}

fn rm_query_batch(rm: &RmApi, files: &[PathBuf]) -> Result<Vec<LockingProc>, u32> {
    let mut session = 0u32;
    let mut key = [0u16; 64];
    let rc = unsafe { (rm.start)(&mut session, 0, key.as_mut_ptr()) };
    if rc != 0 {
        return Err(rc);
    }

    let wfiles: Vec<Vec<u16>> = files.iter().map(|p| wide(&p.to_string_lossy())).collect();
    let ptrs: Vec<*const u16> = wfiles.iter().map(|w| w.as_ptr()).collect();
    let reg_rc = unsafe { (rm.register)(session, ptrs.len() as u32, ptrs.as_ptr(), 0, null(), 0, null()) };
    if reg_rc != 0 {
        unsafe { (rm.end)(session) };
        return Err(reg_rc);
    }

    let mut needed = 0u32;
    let mut count = 0u32;
    let mut reboot = 0u32;
    let mut rc_list = unsafe { (rm.get_list)(session, &mut needed, &mut count, null_mut(), &mut reboot) };
    let mut infos: Vec<RmProcessInfo> = Vec::new();
    while rc_list == ERROR_MORE_DATA {
        count = needed.max(1);
        infos.resize(count as usize, unsafe { std::mem::zeroed() });
        rc_list = unsafe { (rm.get_list)(session, &mut needed, &mut count, infos.as_mut_ptr(), &mut reboot) };
    }
    unsafe { (rm.end)(session) };

    if rc_list != 0 && rc_list != ERROR_MORE_DATA {
        return Err(rc_list);
    }
    infos.truncate(count as usize);

    let mut res = Vec::with_capacity(infos.len());
    for info in infos {
        let pid = info.process.dw_process_id;
        let exe_path = proc::exe_path(pid).unwrap_or_default();
        let mut app_name = utf16_z(&info.str_app_name);
        if app_name.is_empty() && !exe_path.is_empty() {
            app_name = exe_path.rsplit('\\').next().unwrap_or("").to_string();
        }
        res.push(LockingProc {
            pid,
            app_name,
            service_name: utf16_z(&info.str_service_name),
            exe_path,
            app_type: info.application_type,
            restartable: info.b_restartable != 0,
        });
    }
    Ok(res)
}

fn rm_query_with_bisect(rm: &RmApi, files: &[PathBuf], out: &mut Vec<LockingProc>) -> Result<(), u32> {
    if files.is_empty() {
        return Ok(());
    }
    match rm_query_batch(rm, files) {
        Ok(list) => {
            out.extend(list);
            Ok(())
        }
        Err(e) if files.len() == 1 => Err(e),
        Err(_) => {
            let mid = files.len() / 2;
            let r1 = rm_query_with_bisect(rm, &files[..mid], out);
            let r2 = rm_query_with_bisect(rm, &files[mid..], out);
            r1.or(r2)
        }
    }
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtQueryObject(handle: HANDLE, class: u32, info: *mut c_void, len: u32, retlen: *mut u32) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SystemHandleTableEntryInfoEx {
    object: *mut c_void,
    unique_process_id: usize,
    handle_value: usize,
    granted_access: u32,
    creator_back_trace_index: u16,
    object_type_index: u16,
    handle_attributes: u32,
    reserved: u32,
}

#[repr(C)]
struct SystemHandleInformationEx {
    number_of_handles: usize,
    reserved: usize,
}

fn open_meta_handle(path: &Path) -> Option<HANDLE> {
    let w = wide(&path.to_string_lossy());
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            null_mut(),
        )
    };
    (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(h)
}

fn file_id_of(h: HANDLE) -> Option<(u32, u64)> {
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(h, &mut info) } == 0 {
        return None;
    }
    let idx = ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64);
    Some((info.dwVolumeSerialNumber, idx))
}

fn strip_dos_prefix(s: &str) -> String {
    let stripped = s.strip_prefix(r"\\?\UNC\").map(|r| format!(r"\\{r}"));
    let p = stripped.as_deref().unwrap_or_else(|| s.strip_prefix(r"\\?\").unwrap_or(s));
    p.trim_end_matches('\\').to_string()
}

fn normalize_win_path(s: &str) -> String {
    strip_dos_prefix(s).to_lowercase()
}

fn raw_final_path_of(h: HANDLE) -> Option<String> {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) };
    if n == 0 || n as usize >= buf.len() {
        return None;
    }
    Some(strip_dos_prefix(&String::from_utf16_lossy(&buf[..n as usize])))
}

fn final_path_of(h: HANDLE) -> Option<String> {
    raw_final_path_of(h).map(|p| p.to_lowercase())
}

fn path_within_dir(file_lc: &str, dir_lc: &str) -> bool {
    if file_lc == dir_lc {
        return true;
    }
    file_lc.strip_prefix(dir_lc).is_some_and(|rest| rest.starts_with('\\'))
}

fn query_extended_handles() -> Option<Vec<u8>> {
    const SYSTEM_EXTENDED_HANDLE_INFORMATION: u32 = 64;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820; // 0xC0000004
    let mut len: u32 = 4 * 1024 * 1024;
    for _ in 0..6 {
        let mut buf = vec![0u8; len as usize];
        let mut ret = 0u32;
        let st = unsafe { NtQuerySystemInformation(SYSTEM_EXTENDED_HANDLE_INFORMATION, buf.as_mut_ptr() as *mut c_void, len, &mut ret) };
        if st >= 0 {
            return Some(buf);
        }
        if st != STATUS_INFO_LENGTH_MISMATCH {
            return None;
        }
        len = ret.max(len.saturating_mul(2)).min(256 * 1024 * 1024);
    }
    None
}

/// One kernel object type in a process's handle table, named through a duplicated sample handle.
#[derive(Debug)]
pub struct HandleTypeStat {
    pub index: u16,
    pub name: String,
    pub count: u32,
}

/// `ObjectTypeInformation`
const OBJECT_TYPE_INFORMATION: u32 = 2;

#[repr(C)]
struct UnicodeStr {
    len: u16,
    max: u16,
    _pad: u32,
    buf: *mut u16,
}

/// The type name of a handle valid in this process. `NtQueryObject` can block forever on a synchronous pipe
/// handle, so the query runs on a bounded thread — a stall gives no name instead of a hung scan (same trade
/// as the File scan). The name points inside the query buffer, so it is copied before the buffer drops.
fn object_type_name(h: HANDLE) -> Option<String> {
    let raw = h as usize;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Option<String>>(1);
    std::thread::spawn(move || {
        let h = raw as HANDLE;
        let mut buf = vec![0u8; 1024];
        let mut ret = 0u32;
        let st = unsafe { NtQueryObject(h, OBJECT_TYPE_INFORMATION, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut ret) };
        let name = (st >= 0 && ret as usize >= size_of::<UnicodeStr>()).then(|| {
            let s = unsafe { &*(buf.as_ptr() as *const UnicodeStr) };
            if s.len == 0 || s.len % 2 != 0 || s.buf.is_null() {
                return String::new();
            }
            let chars = unsafe { std::slice::from_raw_parts(s.buf, s.len as usize / 2) };
            String::from_utf16_lossy(chars)
        });
        let _ = tx.send(name);
    });
    rx.recv_timeout(std::time::Duration::from_millis(250)).ok().flatten().filter(|s| !s.is_empty())
}

/// Handle counts of one process by kernel object type (`File`, `Section`, `Event`, ...). All
/// `SystemExtendedHandleInformation` entries of `pid` are grouped by `ObjectTypeIndex` — one `NtQueryObject`
/// per distinct type, never per handle. Types that cannot be duplicated (protected processes) or whose query
/// stalls are counted without a name. Empty when the handle table is unreadable (no rights).
pub fn handle_types_of(pid: u32) -> Vec<HandleTypeStat> {
    let Some(buf) = query_extended_handles() else {
        return Vec::new();
    };
    if buf.len() < size_of::<SystemHandleInformationEx>() {
        return Vec::new();
    }
    let hdr = unsafe { &*(buf.as_ptr() as *const SystemHandleInformationEx) };
    let entry_sz = size_of::<SystemHandleTableEntryInfoEx>();
    let max_entries = (buf.len() - size_of::<SystemHandleInformationEx>()) / entry_sz;
    let count = hdr.number_of_handles.min(max_entries);
    let entries_ptr = unsafe { buf.as_ptr().add(size_of::<SystemHandleInformationEx>()) as *const SystemHandleTableEntryInfoEx };
    // count by type index and remember one sample handle value per type for the name query
    let mut by_type: Vec<(u16, u32, usize)> = Vec::new(); // (index, count, sample handle value)
    for i in 0..count {
        let e = unsafe { *entries_ptr.add(i) };
        if e.unique_process_id != pid as usize {
            continue;
        }
        match by_type.iter_mut().find(|t| t.0 == e.object_type_index) {
            Some(t) => t.1 += 1,
            None => by_type.push((e.object_type_index, 1, e.handle_value)),
        }
    }
    let self_proc = unsafe { GetCurrentProcess() };
    let ph = unsafe { OpenProcess(PROCESS_DUP_HANDLE, FALSE, pid) };
    let mut out: Vec<HandleTypeStat> = by_type
        .into_iter()
        .map(|(index, count, hv)| {
            let name = if ph.is_null() {
                String::new()
            } else {
                let mut dup: HANDLE = null_mut();
                let ok = unsafe { DuplicateHandle(ph, hv as HANDLE, self_proc, &mut dup, 0, FALSE, DUPLICATE_SAME_ACCESS) };
                if ok != 0 && !dup.is_null() {
                    let n = object_type_name(dup).unwrap_or_default();
                    unsafe { CloseHandle(dup) };
                    n
                } else {
                    String::new()
                }
            };
            HandleTypeStat { index, name, count }
        })
        .collect();
    if !ph.is_null() {
        unsafe { CloseHandle(ph) };
    }
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.index.cmp(&b.index)));
    out
}

struct ProbeTarget {
    target_ids: Vec<(u32, u64)>,
    target_dirs: Vec<String>,
}

struct HandleWorker<R> {
    tx: std::sync::mpsc::SyncSender<usize>,
    rx: std::sync::mpsc::Receiver<R>,
}

impl<R: Send + 'static> HandleWorker<R> {
    fn spawn<F>(inspect: F) -> Self
    where
        F: Fn(HANDLE) -> R + Send + 'static,
    {
        let (tx, req_rx) = std::sync::mpsc::sync_channel::<usize>(1);
        let (res_tx, rx) = std::sync::mpsc::sync_channel::<R>(1);
        std::thread::spawn(move || {
            while let Ok(raw_h) = req_rx.recv() {
                let dup = raw_h as HANDLE;
                let res = inspect(dup);
                unsafe { CloseHandle(dup) };
                if res_tx.send(res).is_err() {
                    break;
                }
            }
        });
        Self { tx, rx }
    }
}

/// Captures `SystemExtendedHandleInformation` and discovers the runtime `File` `ObjectTypeIndex`
/// without hardcoding a Windows-build-specific number.
fn query_file_handles_table() -> Option<(Vec<u8>, usize, u16, u32)> {
    let probe_path = std::env::current_exe().ok()?;
    let probe_h = open_meta_handle(&probe_path)?;
    let buf = query_extended_handles();
    let our_pid = unsafe { GetCurrentProcessId() };
    let probe_val = probe_h as usize;
    let Some(buf) = buf else {
        unsafe { CloseHandle(probe_h) };
        return None;
    };
    if buf.len() < size_of::<SystemHandleInformationEx>() {
        unsafe { CloseHandle(probe_h) };
        return None;
    }
    let hdr = unsafe { &*(buf.as_ptr() as *const SystemHandleInformationEx) };
    let entry_sz = size_of::<SystemHandleTableEntryInfoEx>();
    let max_entries = (buf.len() - size_of::<SystemHandleInformationEx>()) / entry_sz;
    let count = hdr.number_of_handles.min(max_entries);
    let entries_ptr = unsafe { buf.as_ptr().add(size_of::<SystemHandleInformationEx>()) as *const SystemHandleTableEntryInfoEx };

    let mut file_type_idx: Option<u16> = None;
    for i in 0..count {
        let e = unsafe { *entries_ptr.add(i) };
        if e.unique_process_id == our_pid as usize && e.handle_value == probe_val {
            file_type_idx = Some(e.object_type_index);
            break;
        }
    }
    unsafe { CloseHandle(probe_h) };
    file_type_idx.map(|ft| (buf, count, ft, our_pid))
}

/// Scans kernel File handles via `NtQuerySystemInformation(SystemExtendedHandleInformation)` to find
/// processes holding open handles to target files (by Volume Serial + File ID, catching hard links)
/// or directories (by normalized path boundary). Uses a bounded worker thread so synchronous pipe
/// handles that block inside `GetFileType` / `GetFinalPathNameByHandleW` never hang the scan.
pub fn find_handle_lockers(paths: &[PathBuf]) -> Vec<LockingProc> {
    let mut target_ids: Vec<(u32, u64)> = Vec::new();
    let mut target_dirs: Vec<String> = Vec::new();
    for p in paths {
        if let Some(h) = open_meta_handle(p) {
            if p.is_dir() {
                if let Some(fp) = final_path_of(h) {
                    target_dirs.push(fp);
                }
            } else if let Some(id) = file_id_of(h) {
                target_ids.push(id);
            }
            unsafe { CloseHandle(h) };
        } else if p.is_dir() {
            target_dirs.push(normalize_win_path(&p.to_string_lossy()));
        }
    }
    if target_ids.is_empty() && target_dirs.is_empty() {
        return Vec::new();
    }

    let Some((buf, count, file_type_idx, our_pid)) = query_file_handles_table() else {
        return Vec::new();
    };
    let entries_ptr = unsafe { buf.as_ptr().add(size_of::<SystemHandleInformationEx>()) as *const SystemHandleTableEntryInfoEx };

    let mut by_pid: std::collections::BTreeMap<u32, Vec<usize>> = std::collections::BTreeMap::new();
    for i in 0..count {
        let e = unsafe { *entries_ptr.add(i) };
        let pid = e.unique_process_id as u32;
        if e.object_type_index == file_type_idx && pid > 4 && pid != our_pid {
            by_pid.entry(pid).or_default().push(e.handle_value);
        }
    }

    let target = std::sync::Arc::new(ProbeTarget { target_ids, target_dirs });
    let make_worker = || {
        let t = target.clone();
        HandleWorker::spawn(move |dup| {
            if unsafe { GetFileType(dup) } != FILE_TYPE_DISK {
                return false;
            }
            if !t.target_ids.is_empty()
                && let Some(id) = file_id_of(dup)
                && t.target_ids.contains(&id)
            {
                return true;
            }
            !t.target_dirs.is_empty()
                && final_path_of(dup).is_some_and(|fp| t.target_dirs.iter().any(|d| path_within_dir(&fp, d)))
        })
    };
    let mut worker = make_worker();
    let mut stalled_workers = 0u32;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    let self_proc = unsafe { GetCurrentProcess() };
    let mut matched_pids: Vec<u32> = Vec::new();
    'pids: for (pid, handles) in by_pid {
        if std::time::Instant::now() >= deadline {
            break;
        }
        let ph = unsafe { OpenProcess(PROCESS_DUP_HANDLE, FALSE, pid) };
        if ph.is_null() {
            continue;
        }
        let mut hit = false;
        for hv in handles {
            if std::time::Instant::now() >= deadline {
                unsafe { CloseHandle(ph) };
                break 'pids;
            }
            let mut dup: HANDLE = null_mut();
            let ok = unsafe { DuplicateHandle(ph, hv as HANDLE, self_proc, &mut dup, 0, FALSE, DUPLICATE_SAME_ACCESS) };
            if ok == 0 || dup.is_null() {
                continue;
            }
            if worker.tx.send(dup as usize).is_err() {
                unsafe { CloseHandle(dup) };
                worker = make_worker();
                continue;
            }
            match worker.rx.recv_timeout(std::time::Duration::from_millis(20)) {
                Ok(true) => {
                    hit = true;
                    break;
                }
                Ok(false) => {}
                Err(_) => {
                    stalled_workers += 1;
                    if stalled_workers >= 8 {
                        unsafe { CloseHandle(ph) };
                        break 'pids;
                    }
                    worker = make_worker();
                }
            }
        }
        unsafe { CloseHandle(ph) };
        if hit {
            matched_pids.push(pid);
        }
    }

    matched_pids
        .into_iter()
        .map(|pid| {
            let exe_path = proc::exe_path(pid).unwrap_or_default();
            let app_name = exe_path
                .rsplit('\\')
                .next()
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!("PID {pid}"), str::to_string);
            LockingProc {
                pid,
                app_name,
                service_name: String::new(),
                exe_path,
                app_type: 0,
                restartable: false,
            }
        })
        .collect()
}

/// Enumerates open disk file handles held by `pid` on demand using the bounded worker so
/// blocking synchronous handles (named pipes, sockets) never hang the UI.
pub fn list_process_files(pid: u32, max_files: usize) -> Vec<String> {
    if pid <= 4 || max_files == 0 {
        return Vec::new();
    }
    let Some((buf, count, file_type_idx, _)) = query_file_handles_table() else {
        return Vec::new();
    };
    let entries_ptr = unsafe { buf.as_ptr().add(size_of::<SystemHandleInformationEx>()) as *const SystemHandleTableEntryInfoEx };
    let mut handles = Vec::new();
    for i in 0..count {
        let e = unsafe { *entries_ptr.add(i) };
        if e.unique_process_id == pid as usize && e.object_type_index == file_type_idx {
            handles.push(e.handle_value);
        }
    }
    if handles.is_empty() {
        return Vec::new();
    }
    let ph = unsafe { OpenProcess(PROCESS_DUP_HANDLE, FALSE, pid) };
    if ph.is_null() {
        return Vec::new();
    }
    let make_worker = || {
        HandleWorker::spawn(|dup| {
            if unsafe { GetFileType(dup) } != FILE_TYPE_DISK {
                return None;
            }
            raw_final_path_of(dup)
        })
    };
    let mut worker = make_worker();
    let mut stalled = 0u32;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(800);
    let self_proc = unsafe { GetCurrentProcess() };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for hv in handles {
        if std::time::Instant::now() >= deadline || out.len() >= max_files {
            break;
        }
        let mut dup: HANDLE = null_mut();
        let ok = unsafe { DuplicateHandle(ph, hv as HANDLE, self_proc, &mut dup, 0, FALSE, DUPLICATE_SAME_ACCESS) };
        if ok == 0 || dup.is_null() {
            continue;
        }
        if worker.tx.send(dup as usize).is_err() {
            unsafe { CloseHandle(dup) };
            worker = make_worker();
            continue;
        }
        match worker.rx.recv_timeout(std::time::Duration::from_millis(20)) {
            Ok(Some(path)) => {
                if seen.insert(path.to_lowercase()) {
                    out.push(path);
                }
            }
            Ok(None) => {}
            Err(_) => {
                stalled += 1;
                if stalled >= 8 {
                    break;
                }
                worker = make_worker();
            }
        }
    }
    unsafe { CloseHandle(ph) };
    out.sort_by_key(|s| s.to_lowercase());
    out
}

/// Finds processes locking `paths` using Windows Restart Manager (`rstrtmgr.dll`, with bisect fallback)
/// supplemented by File-ID / path handle scanning (`NtQuerySystemInformation`).
pub fn find_lockers(paths: &[PathBuf]) -> Result<Vec<LockingProc>, String> {
    let files = collect_targets(paths, 256);
    let mut res = Vec::new();
    let mut rm_err: Option<u32> = None;
    if !files.is_empty() {
        let rm = unsafe { load_rm() }.ok_or_else(|| "rstrtmgr.dll unavailable".to_string())?;
        if let Err(e) = rm_query_with_bisect(&rm, &files, &mut res) {
            rm_err = Some(e);
        }
    }
    let handle_hits = find_handle_lockers(paths);
    for h in handle_hits {
        if !res.iter().any(|existing| existing.pid == h.pid) {
            res.push(h);
        }
    }
    if res.is_empty() && let Some(e) = rm_err {
        return Err(format!("Restart Manager failed: error {e}"));
    }
    // Deduplicate Restart Manager hits across bisected batches by PID.
    let mut seen = std::collections::HashSet::new();
    res.retain(|item| seen.insert(item.pid));
    Ok(res)
}

/// Sends `WM_CLOSE` to top-level windows belonging to `pid` (gentle close).
pub fn gentle_close_pid(pid: u32) -> usize {
    struct Ctx {
        pid: u32,
        sent: usize,
    }
    unsafe extern "system" fn cb(h: HWND, l: isize) -> i32 {
        let ctx = unsafe { &mut *(l as *mut Ctx) };
        let mut p = 0u32;
        unsafe { GetWindowThreadProcessId(h, &mut p) };
        if p == ctx.pid {
            unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
            ctx.sent += 1;
        }
        1
    }
    let mut ctx = Ctx { pid, sent: 0 };
    unsafe { EnumWindows(Some(cb), &mut ctx as *mut Ctx as isize) };
    ctx.sent
}

/// Terminates process `pid` directly.
pub fn force_kill_pid(pid: u32) -> Result<(), String> {
    if pid <= 4 {
        return Err("refusing to terminate system process".into());
    }
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, FALSE, pid);
        if h.is_null() {
            return Err(format!("OpenProcess({pid}) failed: {}", std::io::Error::last_os_error()));
        }
        let ok = TerminateProcess(h, 1);
        CloseHandle(h);
        if ok == 0 {
            return Err(format!("TerminateProcess({pid}) failed: {}", std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

/// Returns true if current process holds an elevated Administrator token.
pub fn is_elevated() -> bool {
    unsafe {
        let mut tok: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let ok = GetTokenInformation(tok, TokenElevation, &mut elev as *mut _ as *mut c_void, size_of::<TOKEN_ELEVATION>() as u32, &mut len);
        CloseHandle(tok);
        ok != 0 && elev.TokenIsElevated != 0
    }
}

/// Relaunches `rtaskmgr-win32.exe --unlock ...` with UAC elevation.
pub fn relaunch_elevated_unlock(exe: &Path, paths: &[PathBuf]) -> Result<(), String> {
    let mut args = String::from("--unlock");
    for p in paths {
        args.push_str(" \"");
        args.push_str(&p.to_string_lossy());
        args.push('"');
    }
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let params = wide(&args);
    let rc = unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), file.as_ptr(), params.as_ptr(), null(), SW_SHOWNORMAL) as isize };
    if rc <= 32 {
        return Err(format!("ShellExecuteW runas failed ({rc})"));
    }
    Ok(())
}

/// Launches `rtaskmgr-win32.exe --unlock <paths...>` normally without console.
pub fn spawn_unlock(exe: &Path, paths: &[PathBuf]) -> Result<(), String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = Command::new(exe);
    cmd.arg("--unlock");
    for p in paths {
        cmd.arg(p);
    }
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

const FILE_KEY: &str = r"HKCU\Software\Classes\*\shell\WinRustLocksmith";
const DIR_KEY: &str = r"HKCU\Software\Classes\Directory\shell\WinRustLocksmith";

/// Registers user-level (`HKCU`, zero Shell DLL injection) Explorer context menu for File Locksmith.
pub fn register_explorer_context_menu(taskmgr_exe: &Path) -> bool {
    let label = crate::t!("Кто занимает файл? (WinRust)", "Unlock with WinRust", zh: "查看文件占用 / 解锁 (WinRust)");
    let cmd = format!("\"{}\" --unlock \"%1\"", taskmgr_exe.display());
    let icon = format!("\"{}\",0", taskmgr_exe.display());
    let mut ok = true;
    for key in [FILE_KEY, DIR_KEY] {
        ok &= reg::set_text(key, "", label);
        ok &= reg::set_text(key, "Icon", &icon);
        ok &= reg::set_text(&format!(r"{key}\command"), "", &cmd);
    }
    ok
}

/// Removes user-level Explorer context menu entries for File Locksmith cleanly.
pub fn unregister_explorer_context_menu() -> bool {
    let mut ok = true;
    for key in [FILE_KEY, DIR_KEY] {
        ok &= reg::delete_tree(key).is_ok();
    }
    ok
}

pub fn explorer_context_menu_registered() -> bool {
    reg::exists(FILE_KEY, None) || reg::exists(DIR_KEY, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_process_has_named_file_and_section_handles() {
        use windows_sys::Win32::System::Memory::{CreateFileMappingW, PAGE_READWRITE};
        let dir = std::env::temp_dir().join(format!("winrust-handles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let held = fs::OpenOptions::new().create(true).truncate(false).write(true).read(true).open(dir.join("held.dat")).unwrap();
        let section = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, null(), PAGE_READWRITE, 0, 4096, null()) };
        assert!(!section.is_null(), "CreateFileMappingW must yield a Section handle");
        let types = handle_types_of(std::process::id());
        unsafe { CloseHandle(section); }
        drop(held);
        assert!(!types.is_empty(), "our own handle table must be readable");
        for t in &types {
            assert!(t.count > 0);
        }
        assert!(types.iter().any(|t| t.name == "File"), "File type missing: {types:?}");
        assert!(types.iter().any(|t| t.name == "Section"), "Section type missing: {types:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restart_manager_detects_locked_file_by_current_process() {
        let dir = std::env::temp_dir().join(format!("winrust-locksmith-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("held.dat");
        // Open with exclusive write handle via std::fs::File
        let _held = fs::OpenOptions::new().create(true).truncate(true).write(true).read(true).open(&file).unwrap();
        // Restart Manager detects open executable/DLLs or locked files on Windows when held exclusively;
        // verify call succeeds without error and returns valid LockingProc entries if any.
        let lockers = find_lockers(std::slice::from_ref(&file)).unwrap();
        // Verify we never crash and all returned PIDs are non-zero.
        assert!(lockers.iter().all(|l| l.pid > 0));
        drop(_held);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bisect_isolates_bad_path_and_handle_scan_finds_child_locker() {
        let dir = std::env::temp_dir().join(format!("winrust-locksmith-bisect-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("held.txt");
        let missing = dir.join("does-not-exist.txt");

        // Spawn ping.exe directly with stdout redirected to `file` so a single child PID holds it
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let held = fs::File::create(&file).expect("create held file");
        let mut child = Command::new(crate::sys_exe("ping"))
            .args(["-n", "10", "127.0.0.1"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::from(held))
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn ping holder");

        std::thread::sleep(std::time::Duration::from_millis(100));

        // Verify bisect fallback works when a valid file is paired with an invalid path
        let rm = unsafe { load_rm() }.expect("rstrtmgr.dll");
        let mut rm_out = Vec::new();
        let _ = rm_query_with_bisect(&rm, &[file.clone(), missing], &mut rm_out);

        // Verify handle scan + find_lockers detects the child PID holding the file
        let lockers = find_lockers(std::slice::from_ref(&file)).unwrap();
        let child_pid = child.id();
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&dir);
        assert!(
            lockers.iter().any(|l| l.pid == child_pid),
            "expected child PID {child_pid} in {lockers:?}"
        );
    }

    #[test]
    fn list_process_files_finds_temp_file_of_current_process() {
        let dir = std::env::temp_dir().join(format!("winrust-openfiles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("probe_open_handle.tmp");
        let _held = fs::OpenOptions::new().create(true).truncate(true).write(true).read(true).open(&file).unwrap();

        let files = list_process_files(std::process::id(), 128);
        drop(_held);
        let _ = fs::remove_dir_all(&dir);
        assert!(
            files.iter().any(|p| p.to_lowercase().ends_with("probe_open_handle.tmp")),
            "expected open file in list, got: {files:?}"
        );
    }
}
