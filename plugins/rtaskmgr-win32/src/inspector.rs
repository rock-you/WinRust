//! On-demand process inspection: modules (DLLs), threads, network endpoints, security token, env vars, open files.
use std::{
    collections::HashMap,
    ffi::c_void,
    mem::size_of,
    ptr::null_mut,
    sync::Mutex,
};
use crate::suspect::Sig;
use winapi::um::{
    handleapi::CloseHandle as CloseWinApiHandle,
    libloaderapi::{GetModuleHandleW, GetProcAddress},
    processthreadsapi::{OpenProcess, OpenProcessToken, ProcessIdToSessionId},
    securitybaseapi::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation},
    winnt::{
        HANDLE, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
        TOKEN_ELEVATION, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenElevation, TokenIntegrityLevel,
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::{Debug::ReadProcessMemory, ToolHelp::*},
        Threading::IsWow64Process,
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum InspectTab {
    #[default]
    Overview,
    Modules,
    Threads,
    Network,
    Env,
    Files,
    Handles,
}

impl InspectTab {
    pub const ALL: [InspectTab; 7] = [
        InspectTab::Overview,
        InspectTab::Modules,
        InspectTab::Threads,
        InspectTab::Network,
        InspectTab::Env,
        InspectTab::Files,
        InspectTab::Handles,
    ];

    pub fn label(self) -> &'static str {
        match self {
            InspectTab::Overview => t!("Обзор", "Overview", zh: "概览", tw: "概覽"),
            InspectTab::Modules => t!("Модули", "Modules", zh: "模块", tw: "模組"),
            InspectTab::Threads => t!("Потоки", "Threads", zh: "线程", tw: "執行緒"),
            InspectTab::Network => t!("Сеть", "Net", zh: "网络", tw: "網路"),
            InspectTab::Env => t!("Среда", "Env", zh: "环境", tw: "環境"),
            InspectTab::Files => t!("Файлы", "Files", zh: "文件", tw: "檔案"),
            InspectTab::Handles => t!("Дескрипторы", "Handles", zh: "句柄", tw: "控制代碼"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProcSecurity {
    pub integrity: &'static str,
    pub elevated: Option<bool>,
    pub arch: &'static str,
    pub session_id: Option<u32>,
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleEntry {
    pub name: String,
    pub path: String,
    pub size_kb: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadEntry {
    pub tid: u32,
    pub prio: i32,
}

#[derive(Clone, Debug, Default)]
pub struct ProcDeep {
    pub pid: u32,
    pub birth: u64,
    pub security: ProcSecurity,
    pub modules: Vec<ModuleEntry>,
    pub threads: Vec<ThreadEntry>,
    pub conns: Vec<String>,
    pub env: Vec<(String, String)>,
    pub open_files: Vec<String>,
    pub open_files_loaded: bool,
    pub handles: Vec<(String, u32)>,
    pub handles_loaded: bool,
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn utf16_z(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn detect_arch(h: HANDLE) -> &'static str {
    unsafe {
        let k32 = GetModuleHandleW(wide_z("kernel32.dll").as_ptr());
        if !k32.is_null() {
            let p = GetProcAddress(k32, c"IsWow64Process2".as_ptr());
            if !p.is_null() {
                type Fn = unsafe extern "system" fn(HANDLE, *mut u16, *mut u16) -> i32;
                let f: Fn = std::mem::transmute(p);
                let (mut proc_m, mut nat_m) = (0u16, 0u16);
                if f(h, &mut proc_m, &mut nat_m) != 0 {
                    return match proc_m {
                        0 => match nat_m {
                            0xAA64 => "ARM64",
                            0x014C => "x86",
                            _ => "x64",
                        },
                        0x014C => "x86 (WoW64)",
                        0x01C4 => "ARM32 (WoW64)",
                        _ => "WoW64",
                    };
                }
            }
        }
        let mut wow = 0i32;
        if IsWow64Process(h as _, &mut wow) != 0 {
            return if wow != 0 { "x86 (WoW64)" } else { "x64" };
        }
    }
    "—"
}

fn query_security(pid: u32, exe: Option<&str>) -> ProcSecurity {
    let mut sec = ProcSecurity {
        integrity: "—",
        arch: "—",
        ..Default::default()
    };
    let mut sid_val = 0u32;
    if unsafe { ProcessIdToSessionId(pid, &mut sid_val) } != 0 {
        sec.session_id = Some(sid_val);
    }

    let ph = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if !ph.is_null() {
        sec.arch = detect_arch(ph);
        let mut tok: HANDLE = null_mut();
        if unsafe { OpenProcessToken(ph, TOKEN_QUERY, &mut tok) } != 0 && !tok.is_null() {
            let mut need = 0u32;
            unsafe { GetTokenInformation(tok, TokenIntegrityLevel, null_mut(), 0, &mut need) };
            if need >= size_of::<TOKEN_MANDATORY_LABEL>() as u32 && need <= 4096 {
                let mut buf = vec![0u64; (need as usize).div_ceil(8)];
                if unsafe { GetTokenInformation(tok, TokenIntegrityLevel, buf.as_mut_ptr() as *mut _, need, &mut need) } != 0 {
                    let lbl = unsafe { &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL) };
                    if !lbl.Label.Sid.is_null() {
                        let cnt = unsafe { *GetSidSubAuthorityCount(lbl.Label.Sid) };
                        if cnt > 0 {
                            let rid = unsafe { *GetSidSubAuthority(lbl.Label.Sid, cnt as u32 - 1) };
                            sec.integrity = match rid {
                                ..0x1000 => "Untrusted",
                                0x1000..0x2000 => "Low",
                                0x2000..0x3000 => "Medium",
                                0x3000..0x4000 => "High",
                                _ => "System",
                            };
                        }
                    }
                }
            }
            let mut elev: TOKEN_ELEVATION = unsafe { std::mem::zeroed() };
            let mut elen = 0u32;
            if unsafe { GetTokenInformation(tok, TokenElevation, &mut elev as *mut _ as *mut _, size_of::<TOKEN_ELEVATION>() as u32, &mut elen) } != 0 {
                sec.elevated = Some(elev.TokenIsElevated != 0);
            }
            unsafe { CloseWinApiHandle(tok) };
        }
        unsafe { CloseWinApiHandle(ph) };
    }

    if let Some(path) = exe
        && let Ok(meta) = std::fs::metadata(path)
        && meta.len() <= 64 * 1024 * 1024
        && let Ok(bytes) = std::fs::read(path)
    {
        sec.sha256 = Some(winrust_common::store::sha256_hex(&bytes));
    }
    sec
}

#[repr(C)]
struct ProcessBasicInfo {
    reserved1: usize,
    peb_base_address: usize,
    reserved2: [usize; 2],
    unique_process_id: usize,
    reserved3: usize,
}

fn read_remote<T: Copy + Default>(ph: HANDLE, addr: usize) -> Option<T> {
    if addr == 0 {
        return None;
    }
    let mut val = T::default();
    let mut read = 0usize;
    let ok = unsafe {
        ReadProcessMemory(
            ph as _,
            addr as *const c_void,
            &mut val as *mut T as *mut c_void,
            size_of::<T>(),
            &mut read,
        )
    };
    (ok != 0 && read == size_of::<T>()).then_some(val)
}

fn read_process_env(pid: u32, arch: &str) -> Vec<(String, String)> {
    if pid <= 4 || arch.contains("WoW64") || arch == "x86" {
        return Vec::new();
    }
    let nt = unsafe { GetModuleHandleW(wide_z("ntdll.dll").as_ptr()) };
    if nt.is_null() {
        return Vec::new();
    }
    let qip = unsafe { GetProcAddress(nt, c"NtQueryInformationProcess".as_ptr()) };
    if qip.is_null() {
        return Vec::new();
    }
    type QipFn = unsafe extern "system" fn(HANDLE, u32, *mut c_void, u32, *mut u32) -> i32;
    let query_info: QipFn = unsafe { std::mem::transmute(qip) };

    let ph = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
    if ph.is_null() {
        return Vec::new();
    }
    let mut pbi: ProcessBasicInfo = unsafe { std::mem::zeroed() };
    let mut ret_len = 0u32;
    let st = unsafe { query_info(ph, 0, &mut pbi as *mut _ as *mut c_void, size_of::<ProcessBasicInfo>() as u32, &mut ret_len) };
    if st < 0 || pbi.peb_base_address == 0 {
        unsafe { CloseWinApiHandle(ph) };
        return Vec::new();
    }
    // x64 PEB.ProcessParameters is at +0x20; RTL_USER_PROCESS_PARAMETERS.Environment is at +0x80.
    let params_ptr: usize = match read_remote(ph, pbi.peb_base_address + 0x20) {
        Some(v) => v,
        None => {
            unsafe { CloseWinApiHandle(ph) };
            return Vec::new();
        }
    };
    let env_ptr: usize = match read_remote(ph, params_ptr + 0x80) {
        Some(v) => v,
        None => {
            unsafe { CloseWinApiHandle(ph) };
            return Vec::new();
        }
    };

    const MAX_ENV_BYTES: usize = 262_144;
    const CHUNK_BYTES: usize = 4096;
    let mut units: Vec<u16> = Vec::new();
    let mut offset = 0usize;
    let mut ended = false;
    while offset < MAX_ENV_BYTES && !ended {
        let mut chunk = [0u16; CHUNK_BYTES / 2];
        let mut read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                ph as _,
                (env_ptr + offset) as *const c_void,
                chunk.as_mut_ptr() as *mut c_void,
                CHUNK_BYTES,
                &mut read,
            )
        };
        if ok == 0 || read < 2 {
            break;
        }
        let n_u16 = read / 2;
        for &u in &chunk[..n_u16] {
            if u == 0 && units.last().copied() == Some(0) {
                units.push(0);
                ended = true;
                break;
            }
            units.push(u);
        }
        offset += read;
        if read < CHUNK_BYTES {
            break;
        }
    }
    unsafe { CloseWinApiHandle(ph) };

    let mut out = Vec::new();
    for entry in units.split(|&c| c == 0) {
        if entry.is_empty() {
            break;
        }
        let line = String::from_utf16_lossy(entry);
        if let Some((k, v)) = line.split_once('=')
            && !k.is_empty()
        {
            out.push((k.to_string(), v.to_string()));
        }
    }
    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    out
}

#[cfg(test)]
pub fn inspect_process(pid: u32, birth: u64) -> ProcDeep {
    inspect_process_with_exe(pid, birth, None)
}

pub fn inspect_process_with_exe(pid: u32, birth: u64, exe: Option<&str>) -> ProcDeep {
    let mut modules = Vec::new();
    let mut threads = Vec::new();
    let security = query_security(pid, exe);
    let env = read_process_env(pid, security.arch);

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
        if snap != INVALID_HANDLE_VALUE && !snap.is_null() {
            let mut me: MODULEENTRY32W = std::mem::zeroed();
            me.dwSize = size_of::<MODULEENTRY32W>() as u32;
            if Module32FirstW(snap, &mut me) != 0 {
                loop {
                    modules.push(ModuleEntry {
                        name: utf16_z(&me.szModule),
                        path: utf16_z(&me.szExePath),
                        size_kb: (me.modBaseSize / 1024).max(1),
                    });
                    if Module32NextW(snap, &mut me) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }

        let tsnap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if tsnap != INVALID_HANDLE_VALUE && !tsnap.is_null() {
            let mut te: THREADENTRY32 = std::mem::zeroed();
            te.dwSize = size_of::<THREADENTRY32>() as u32;
            if Thread32First(tsnap, &mut te) != 0 {
                loop {
                    if te.th32OwnerProcessID == pid {
                        threads.push(ThreadEntry {
                            tid: te.th32ThreadID,
                            prio: te.tpBasePri,
                        });
                    }
                    if Thread32Next(tsnap, &mut te) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(tsnap);
        }
    }

    let conns = crate::sys::connections()
        .into_iter()
        .filter(|c| c.pid == pid)
        .map(|c| {
            let local = match c.local_addr {
                std::net::IpAddr::V4(v4) => format!("{v4}:{}", c.local_port),
                std::net::IpAddr::V6(v6) => format!("[{v6}]:{}", c.local_port),
            };
            let remote = match c.remote_addr {
                Some(a) if !(c.remote_port == 0 && a.is_unspecified()) => match a {
                    std::net::IpAddr::V4(v4) => format!(" -> {v4}:{}", c.remote_port),
                    std::net::IpAddr::V6(v6) => format!(" -> [{v6}]:{}", c.remote_port),
                },
                _ => String::new(),
            };
            let st = crate::sys::tcp_state_name(c.state);
            if st.is_empty() {
                format!("{} {local}{remote}", c.proto.label())
            } else {
                format!("{} {local}{remote} ({st})", c.proto.label())
            }
        })
        .collect();

    ProcDeep {
        pid,
        birth,
        security,
        modules,
        threads,
        conns,
        env,
        open_files: Vec::new(),
        open_files_loaded: false,
        handles: Vec::new(),
        handles_loaded: false,
    }
}

pub fn load_open_files(deep: &mut ProcDeep) {
    if !deep.open_files_loaded {
        deep.open_files = winrust_common::locksmith::list_process_files(deep.pid, 80);
        deep.open_files_loaded = true;
    }
}

/// Handle counts by kernel object type, loaded on demand (the scan walks the whole system handle table).
pub fn load_handle_types(deep: &mut ProcDeep) {
    if !deep.handles_loaded {
        deep.handles = winrust_common::locksmith::handle_types_of(deep.pid)
            .into_iter()
            .map(|t| (if t.name.is_empty() { format!("type {}", t.index) } else { t.name.clone() }, t.count))
            .collect();
        deep.handles_loaded = true;
    }
}

// ---------- module signatures ----------
//
// WinVerifyTrust costs tens of milliseconds per file, and a process links dozens: the check runs on a
// background thread and fills a cache keyed by (pid, birth, module index). The draw loop asks the cache
// every repaint, so the marks appear one by one; a change of selection (new pid or birth) starts fresh.

pub static MODULE_SIGS: std::sync::LazyLock<Mutex<HashMap<(u32, u64, usize), Sig>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static SIGS_BUSY: Mutex<Option<(u32, u64)>> = Mutex::new(None);

/// Queues the not-yet-checked modules of this process for signature verification, one background
/// thread per process; a thread already running for the same (pid, birth) is not duplicated.
pub fn start_module_sigs(deep: &ProcDeep) {
    let key = (deep.pid, deep.birth);
    let mut busy = SIGS_BUSY.lock().unwrap();
    if *busy == Some(key) {
        return;
    }
    let todo: Vec<(usize, String)> = deep
        .modules
        .iter()
        .enumerate()
        .filter(|(i, _)| MODULE_SIGS.lock().unwrap().get(&(key.0, key.1, *i)).copied().unwrap_or(Sig::Unknown) == Sig::Unknown)
        .map(|(i, m)| (i, m.path.clone()))
        .filter(|(_, p)| !p.is_empty())
        .collect();
    if todo.is_empty() {
        return;
    }
    *busy = Some(key);
    std::thread::spawn(move || {
        for (i, path) in todo {
            let sig = crate::suspect::verify(&path);
            MODULE_SIGS.lock().unwrap().insert((key.0, key.1, i), sig);
        }
        *SIGS_BUSY.lock().unwrap() = None;
    });
}

/// The verified signature of module `i`, Unknown while the background thread has not reached it.
pub fn module_sig(pid: u32, birth: u64, i: usize) -> Sig {
    MODULE_SIGS.lock().unwrap().get(&(pid, birth, i)).copied().unwrap_or(Sig::Unknown)
}

pub fn format_report(name: &str, pid: u32, pairs: &[(&str, String)], deep: Option<&ProcDeep>) -> String {
    let mut out = format!("{name} (PID {pid})\n");
    for (k, v) in pairs {
        if !v.is_empty() {
            out.push_str(&format!("{k}: {v}\n"));
        }
    }
    if let Some(d) = deep {
        out.push_str(&format!(
            "\nSecurity: Integrity={}, Elevated={}, Arch={}, Session={}\n",
            d.security.integrity,
            d.security.elevated.map_or("—", |e| if e { "Yes" } else { "No" }),
            d.security.arch,
            d.security.session_id.map_or_else(|| "—".into(), |s| s.to_string())
        ));
        if let Some(sha) = &d.security.sha256 {
            out.push_str(&format!("SHA-256: {sha}\n"));
        }
        out.push_str(&format!("\nModules ({}):\n", d.modules.len()));
        for m in d.modules.iter().take(60) {
            out.push_str(&format!("  {} ({} KB) {}\n", m.name, m.size_kb, m.path));
        }
        out.push_str(&format!("\nThreads ({}):\n", d.threads.len()));
        for t in d.threads.iter().take(60) {
            out.push_str(&format!("  TID {} (prio {})\n", t.tid, t.prio));
        }
        if !d.conns.is_empty() {
            out.push_str(&format!("\nConnections ({}):\n", d.conns.len()));
            for c in d.conns.iter().take(60) {
                out.push_str(&format!("  {c}\n"));
            }
        }
        if !d.env.is_empty() {
            out.push_str(&format!("\nEnvironment ({}):\n", d.env.len()));
            for (k, v) in d.env.iter().take(80) {
                out.push_str(&format!("  {k}={v}\n"));
            }
        }
        if !d.open_files.is_empty() {
            out.push_str(&format!("\nOpen files ({}):\n", d.open_files.len()));
            for f in d.open_files.iter().take(80) {
                out.push_str(&format!("  {f}\n"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_current_process_finds_modules_and_threads() {
        let deep = inspect_process(std::process::id(), 0);
        assert!(!deep.modules.is_empty(), "current process must have loaded modules");
        assert!(!deep.threads.is_empty(), "current process must have at least one thread");
    }

    #[test]
    fn inspect_current_process_reads_security_and_env() {
        let exe = std::env::current_exe().ok().map(|p| p.display().to_string());
        let mut deep = inspect_process_with_exe(std::process::id(), 0, exe.as_deref());
        assert_ne!(deep.security.integrity, "—");
        assert!(deep.security.elevated.is_some());
        let want_arch = if cfg!(target_arch = "x86_64") { "x64" } else { "ARM64" };
        assert_eq!(deep.security.arch, want_arch);
        assert!(deep.security.session_id.is_some());
        assert!(deep.security.sha256.as_ref().is_some_and(|s| s.len() == 64));
        assert!(deep.env.iter().any(|(k, _)| k.eq_ignore_ascii_case("PATH") || k.eq_ignore_ascii_case("SystemRoot")));
        load_open_files(&mut deep);
        assert!(deep.open_files_loaded);
    }
}
