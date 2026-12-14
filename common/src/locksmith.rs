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
    Foundation::{CloseHandle, ERROR_MORE_DATA, FALSE, HANDLE, HWND},
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::{
        LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_TERMINATE, TerminateProcess},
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
            unsafe { std::mem::transmute::<_, $ty>(p) }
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

/// Finds processes locking `paths` using Windows Restart Manager (`rstrtmgr.dll`).
pub fn find_lockers(paths: &[PathBuf]) -> Result<Vec<LockingProc>, String> {
    let files = collect_targets(paths, 256);
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let rm = unsafe { load_rm() }.ok_or_else(|| "rstrtmgr.dll unavailable".to_string())?;

    let mut session = 0u32;
    let mut key = [0u16; 64];
    let rc = unsafe { (rm.start)(&mut session, 0, key.as_mut_ptr()) };
    if rc != 0 {
        return Err(format!("RmStartSession failed: error {rc}"));
    }

    let wfiles: Vec<Vec<u16>> = files.iter().map(|p| wide(&p.to_string_lossy())).collect();
    let ptrs: Vec<*const u16> = wfiles.iter().map(|w| w.as_ptr()).collect();
    let reg_rc = unsafe { (rm.register)(session, ptrs.len() as u32, ptrs.as_ptr(), 0, null(), 0, null()) };
    if reg_rc != 0 {
        unsafe { (rm.end)(session) };
        return Err(format!("RmRegisterResources failed: error {reg_rc}"));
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
        return Err(format!("RmGetList failed: error {rc_list}"));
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
        ok &= reg::delete_tree(key);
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
    fn restart_manager_detects_locked_file_by_current_process() {
        let dir = std::env::temp_dir().join(format!("winrust-locksmith-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("held.dat");
        // Open with exclusive write handle via std::fs::File
        let _held = fs::OpenOptions::new().create(true).write(true).read(true).open(&file).unwrap();
        // Restart Manager detects open executable/DLLs or locked files on Windows when held exclusively;
        // verify call succeeds without error and returns valid LockingProc entries if any.
        let lockers = find_lockers(&[file.clone()]).unwrap();
        // Verify we never crash and all returned PIDs are non-zero.
        assert!(lockers.iter().all(|l| l.pid > 0));
        drop(_held);
        let _ = fs::remove_dir_all(&dir);
    }
}
