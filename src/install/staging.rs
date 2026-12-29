//! Shared by the standalone installer copy and updater swap test targets.
use std::{fs, path::{Path, PathBuf}};

pub(crate) const SLOTS: u8 = 100;

// A scheduled sweep can overlap an install. If access is denied or a PID has
// been reused, leave the file for another sweep rather than guessing.
pub(crate) fn owner_gone(pid: u32) -> bool {
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> RawHandle;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return std::io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER);
    }
    // OpenProcess returned a new, non-null handle owned by this call.
    drop(unsafe { OwnedHandle::from_raw_handle(handle) });
    false
}

/// Only regular files with the exact suffix reserved by put, for this target alone.
pub(crate) fn leftovers(dst: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (dst.parent(), dst.file_name()) else { return vec![] };
    let prefix = format!("{}.install-", name.to_string_lossy()).to_lowercase();
    fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let suffix = name.strip_prefix(&prefix)?;
        let (pid, slot) = suffix.split_once('-')?;
        let pid = pid.parse::<u32>().ok()?;
        let slot = slot.parse::<u8>().ok()?;
        if pid == 0 || slot >= SLOTS || suffix != format!("{pid}-{slot}") { return None; }
        (entry.file_type().ok()?.is_file() && owner_gone(pid)).then(|| entry.path())
    }).collect()
}
