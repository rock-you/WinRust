// Shared by rs and rs-launcher: drive discovery and the pipe client.
#![allow(dead_code)]
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};

const DRIVE_FIXED: u32 = 3;

#[allow(unused_imports)] // each binary uses its own part
pub use winrust_common::search::{ask, ask_excluding, drive_letters, excludes, parse_excludes, pipe_name, Exclude, REQUEST_MAX};

fn root(drive: char) -> Vec<u16> {
    format!("{drive}:\\").encode_utf16().chain([0]).collect()
}

/// The volume's filesystem name ("NTFS", "exFAT", "FAT32"...), None when the letter has no mounted root
/// (an empty card reader, an unformatted volume).
pub fn fs_of(drive: char) -> Option<String> {
    let mut fs = [0u16; 16];
    let ok = unsafe {
        GetVolumeInformationW(root(drive).as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 16)
    };
    if ok == 0 {
        return None;
    }
    // the buffer is NUL-terminated, the tail is undefined: take up to the first NUL
    let end = fs.iter().position(|&c| c == 0).unwrap_or(fs.len());
    Some(String::from_utf16_lossy(&fs[..end]))
}

pub fn is_ntfs(drive: char) -> bool {
    fs_of(drive).is_some_and(|fs| fs.eq_ignore_ascii_case("NTFS"))
}

/// Fixed (non-removable, non-network) drives formatted as NTFS: the ones the service can index.
pub fn fixed_ntfs_drives() -> Vec<char> {
    drive_letters().into_iter().filter(|d| unsafe { GetDriveTypeW(root(*d).as_ptr()) } == DRIVE_FIXED && is_ntfs(*d)).collect()
}

/// Fixed drives the MFT reader cannot index (exFAT, FAT32, CDFS...): the one-shot search walks them
/// with directory enumeration instead. Removable volumes are only searched when asked for explicitly.
pub fn fixed_non_ntfs_drives() -> Vec<char> {
    drive_letters()
        .into_iter()
        .filter(|d| unsafe { GetDriveTypeW(root(*d).as_ptr()) } == DRIVE_FIXED && fs_of(*d).is_some_and(|fs| !fs.eq_ignore_ascii_case("NTFS")))
        .collect()
}
