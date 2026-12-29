//! Starting UIAccess executables (osk.exe) through the shell.
//!
//! Only the shell's AppInfo service grants UIAccess; CreateProcess starts the app only to exit at once (#4011).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

type ComPtr = *mut core::ffi::c_void;

const IID_ISHELL_LINK_W: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x000214F9_0000_0000_C000_000000000046);
const IID_IPERSIST_FILE: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

static NEXT_SHORTCUT: AtomicU64 = AtomicU64::new(0);
const CLEANUP_AFTER: Duration = Duration::from_secs(30);
const STALE_AFTER: Duration = Duration::from_secs(120);

/// Starts a UIAccess executable. An unelevated caller uses `ShellExecuteW` with its own normal token. An elevated
/// caller hands a temporary `.lnk` (target, arguments, working folder) to `explorer.exe` with the desktop user's
/// normal token, so the app starts through the shell and never inherits the bar's admin rights.
pub(super) fn shell_start_exe(exe: &Path, args: &str) -> bool {
    if !super::elevated() {
        return super::shell_execute_args(&exe.to_string_lossy(), args);
    }
    let Some(lnk) = save_temp_shortcut(exe, args) else { return false };
    let explorer = super::system_program("explorer.exe");
    let started = super::executable_args(Path::new(&explorer), &[lnk.to_string_lossy().as_ref()]);
    if started {
        // explorer.exe reads the shortcut on its own time; remove it later (best effort).
        let _ = std::thread::spawn(move || {
            std::thread::sleep(CLEANUP_AFTER);
            let _ = std::fs::remove_file(lnk);
        });
    } else {
        let _ = std::fs::remove_file(&lnk);
    }
    started
}

fn save_temp_shortcut(exe: &Path, args: &str) -> Option<PathBuf> {
    let dir = std::env::temp_dir();
    sweep_stale_shortcuts(&dir);
    let n = NEXT_SHORTCUT.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("winrust-uiaccess-{}-{n}.lnk", std::process::id()));
    if !save_shortcut(exe, args, &path) {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some(path)
}

fn is_our_shortcut(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("winrust-uiaccess-").and_then(|r| r.strip_suffix(".lnk")) else { return false };
    let Some((pid, n)) = rest.split_once('-') else { return false };
    !pid.is_empty() && !n.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && n.bytes().all(|b| b.is_ascii_digit())
}

/// Removes leftover shortcuts from earlier runs, in case the process exited before its cleanup thread ran.
fn sweep_stale_shortcuts(dir: &Path) {
    sweep_stale_at(dir, SystemTime::now(), STALE_AFTER);
}

fn sweep_stale_at(dir: &Path, now: SystemTime, min_age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if !is_our_shortcut(&entry.file_name().to_string_lossy()) { continue; }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
        if !meta.file_type().is_file() { continue; }
        if meta.modified().ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age >= min_age) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn slot(ptr: ComPtr, index: usize) -> *const () {
    unsafe {
        let vtable = *(ptr as *const *const core::ffi::c_void) as *const usize;
        *vtable.add(index) as *const ()
    }
}

fn call_u16ptr(ptr: ComPtr, index: usize, arg: &[u16]) -> bool {
    let f: unsafe extern "system" fn(ComPtr, *const u16) -> i32 = unsafe { std::mem::transmute(slot(ptr, index)) };
    unsafe { f(ptr, arg.as_ptr()) >= 0 }
}

fn query_interface(ptr: ComPtr, iid: &windows_sys::core::GUID, out: *mut ComPtr) -> i32 {
    let f: unsafe extern "system" fn(ComPtr, *const windows_sys::core::GUID, *mut ComPtr) -> i32 =
        unsafe { std::mem::transmute(slot(ptr, 0)) };
    unsafe { f(ptr, iid, out) }
}

fn save_file(ptr: ComPtr, path: &[u16]) -> bool {
    let f: unsafe extern "system" fn(ComPtr, *const u16, i32) -> i32 = unsafe { std::mem::transmute(slot(ptr, 6)) };
    unsafe { f(ptr, path.as_ptr(), 1) >= 0 }
}

fn release(ptr: ComPtr) {
    if ptr.is_null() { return; }
    let f: unsafe extern "system" fn(ComPtr) -> u32 = unsafe { std::mem::transmute(slot(ptr, 2)) };
    unsafe { f(ptr); }
}

fn save_shortcut(exe: &Path, args: &str, path: &Path) -> bool {
    use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::UI::Shell::ShellLink;
    let exe_w = wide_path(exe);
    let args_w = wide(args);
    let path_w = wide_path(path);
    let dir_w = exe.parent().filter(|p| !p.as_os_str().is_empty()).map(wide_path);
    unsafe {
        let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let initialized = hr >= 0;
        let mut ok = false;
        let mut link: ComPtr = std::ptr::null_mut();
        let created = CoCreateInstance(&ShellLink, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELL_LINK_W, &mut link);
        if created >= 0 && !link.is_null() {
            let mut good = call_u16ptr(link, 20, &exe_w);
            if good && !args.is_empty() { good = call_u16ptr(link, 11, &args_w); }
            if let Some(dir) = &dir_w { good = call_u16ptr(link, 9, dir) && good; }
            if good {
                let mut file: ComPtr = std::ptr::null_mut();
                if query_interface(link, &IID_IPERSIST_FILE, &mut file) >= 0 && !file.is_null() {
                    ok = save_file(file, &path_w);
                    release(file);
                }
            }
            release(link);
        }
        if initialized { CoUninitialize(); }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded_link(path: &Path) -> (String, String) {
        use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, CoUninitialize};
        use windows_sys::Win32::UI::Shell::ShellLink;
        let text = |buf: &[u16]| {
            let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..n])
        };
        let path_w = wide_path(path);
        unsafe {
            let hr = CoInitializeEx(std::ptr::null(), 2); // COINIT_APARTMENTTHREADED
            let initialized = hr >= 0;
            let (mut target, mut arguments) = (String::new(), String::new());
            let mut link: ComPtr = std::ptr::null_mut();
            if CoCreateInstance(&ShellLink, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELL_LINK_W, &mut link) >= 0 && !link.is_null() {
                let mut file: ComPtr = std::ptr::null_mut();
                if query_interface(link, &IID_IPERSIST_FILE, &mut file) >= 0 && !file.is_null() {
                    let load: unsafe extern "system" fn(ComPtr, *const u16, u32) -> i32 = std::mem::transmute(slot(file, 5));
                    if load(file, path_w.as_ptr(), 0) >= 0 {
                        let mut buf = [0u16; 520];
                        let get_path: unsafe extern "system" fn(ComPtr, *mut u16, i32, *mut core::ffi::c_void, u32) -> i32 =
                            std::mem::transmute(slot(link, 3));
                        if get_path(link, buf.as_mut_ptr(), buf.len() as i32, std::ptr::null_mut(), 4) >= 0 {
                            target = text(&buf);
                        }
                        let get_args: unsafe extern "system" fn(ComPtr, *mut u16, i32) -> i32 = std::mem::transmute(slot(link, 10));
                        if get_args(link, buf.as_mut_ptr(), buf.len() as i32) >= 0 {
                            arguments = text(&buf);
                        }
                    }
                    release(file);
                }
                release(link);
            }
            if initialized { CoUninitialize(); }
            (target, arguments)
        }
    }

    #[test]
    fn a_saved_shortcut_keeps_spaces_quotes_percent_and_operators_in_its_arguments() {
        let exe = std::env::current_exe().unwrap();
        let args = r#"--flag "a b" %PATH% & | < > ^ !"#;
        let file = std::env::temp_dir().join(format!("winrust-uiaccess-test-{}.lnk", std::process::id()));
        assert!(save_shortcut(&exe, args, &file), "shortcut saved");
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(super::super::lnk::shortcut_arguments(&bytes), args);
        if let Some(parent) = exe.parent() {
            assert_eq!(super::super::lnk::working_dir(&file), Some(parent.to_path_buf()));
        }
        let (target, arguments) = loaded_link(&file);
        assert!(target.eq_ignore_ascii_case(&exe.to_string_lossy()), "target: {target}");
        assert_eq!(arguments, args, "the shell reads the arguments back verbatim");
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn only_old_shortcuts_of_our_own_name_are_swept() {
        let dir = std::env::temp_dir().join(format!("winrust-uiaccess-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ours = dir.join("winrust-uiaccess-42-7.lnk");
        let other_name = dir.join("winrust-uiaccess-test-42.lnk");
        let other_ext = dir.join("winrust-uiaccess-42-8.txt");
        for f in [&ours, &other_name, &other_ext] { std::fs::write(f, b"x").unwrap(); }
        let now = SystemTime::now();
        sweep_stale_at(&dir, now + Duration::from_secs(60), STALE_AFTER);
        assert!(ours.exists(), "a fresh shortcut is kept for explorer.exe to read");
        let later = now + STALE_AFTER + Duration::from_secs(1);
        sweep_stale_at(&dir, later, STALE_AFTER);
        assert!(!ours.exists(), "an old shortcut of ours is removed");
        assert!(other_name.exists(), "other names are left alone");
        assert!(other_ext.exists(), "other extensions are left alone");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
