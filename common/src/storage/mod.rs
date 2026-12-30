//! Physical storage topology and media classification (NVMe / SSD / HDD / Unknown).
//! All Win32 device queries open handles with `desired_access = 0` (no administrator rights required).
mod parse;
mod temperature;
pub use parse::{
    MediaKind, PhysicalDiskProfile, bus_name, classify_media, parse_adapter_descriptor, parse_alignment_descriptor,
    parse_bool_descriptor, parse_device_descriptor, parse_disk_extents,
};
pub use temperature::disk_temperature;

use parse::{MAX_EXTENTS, u32_at};
use std::{mem::size_of, path::{Component, Path, Prefix}, ptr, sync::Mutex};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Ioctl::*},
};

const DRIVE_NO_ROOT_DIR: u32 = 1;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;

struct DeviceHandle(HANDLE);
impl Drop for DeviceHandle {
    fn drop(&mut self) { unsafe { CloseHandle(self.0) }; }
}

fn open_device(path: &str) -> Result<DeviceHandle, u32> {
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let h = unsafe {
        CreateFileW(wide.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, ptr::null(), OPEN_EXISTING, 0, ptr::null_mut())
    };
    if h == INVALID_HANDLE_VALUE { Err(unsafe { GetLastError() }) } else { Ok(DeviceHandle(h)) }
}

fn query_property(h: HANDLE, id: STORAGE_PROPERTY_ID, cap: usize) -> Result<Vec<u8>, u32> {
    let q = STORAGE_PROPERTY_QUERY { PropertyId: id, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut buf = vec![0u8; cap];
    let mut n = 0u32;
    let ok = unsafe {
        DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, &q as *const _ as _, size_of::<STORAGE_PROPERTY_QUERY>() as u32, buf.as_mut_ptr() as _, cap as u32, &mut n, ptr::null_mut())
    };
    if ok == 0 { return Err(unsafe { GetLastError() }); }
    buf.truncate((n as usize).min(cap));
    Ok(buf)
}

fn drive_index(drive: char) -> Option<(char, usize)> {
    let u = drive.to_ascii_uppercase();
    u.is_ascii_uppercase().then(|| (u, (u as u8 - b'A') as usize))
}

fn is_skipped_drive_type(drive_type: u32) -> bool {
    matches!(drive_type, DRIVE_NO_ROOT_DIR | DRIVE_REMOTE | DRIVE_CDROM)
}

fn drive_type(drive: char) -> u32 {
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    unsafe { GetDriveTypeW(root.as_ptr()) }
}

/// Extracts an ASCII drive letter (`'A'..='Z'`) from `C:\...`, `c:/...`, or `\\?\C:\...`.
/// Returns `None` for UNC shares, `\\?\UNC\...`, relative paths, or device paths without a drive letter.
pub fn drive_letter_for_path(path: &Path) -> Option<char> {
    let b = match path.components().next()? {
        Component::Prefix(pre) => match pre.kind() {
            Prefix::Disk(b) | Prefix::VerbatimDisk(b) => b,
            _ => return None,
        },
        _ => return None,
    };
    let u = b.to_ascii_uppercase();
    u.is_ascii_uppercase().then_some(u as char)
}

/// Queries the physical disk numbers backing `drive` via `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS` (no admin).
/// Handles `ERROR_MORE_DATA` with a bounded 2-attempt retry capped at `MAX_EXTENTS`.
pub fn volume_physical_disks(drive: char) -> Result<Vec<u32>, u32> {
    const EXTENTS_OFF: usize = std::mem::offset_of!(VOLUME_DISK_EXTENTS, Extents);
    const EXTENT_SIZE: usize = size_of::<DISK_EXTENT>();
    let (letter, _) = drive_index(drive).ok_or(ERROR_INVALID_PARAMETER)?;
    if is_skipped_drive_type(drive_type(letter)) { return Err(ERROR_NOT_SUPPORTED); }
    let h = open_device(&format!(r"\\.\{letter}:"))?;
    let mut cap = 8usize;
    for attempt in 0..2 {
        let byte_len = EXTENTS_OFF + cap * EXTENT_SIZE;
        let mut aligned = vec![0u64; byte_len.div_ceil(8)];
        let mut n = 0u32;
        let ok = unsafe {
            DeviceIoControl(h.0, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, ptr::null(), 0, aligned.as_mut_ptr() as _, byte_len as u32, &mut n, ptr::null_mut())
        };
        let bytes = unsafe { std::slice::from_raw_parts(aligned.as_ptr() as *const u8, (n as usize).min(byte_len)) };
        if ok != 0 {
            return parse_disk_extents(bytes).ok_or(ERROR_INVALID_DATA);
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_MORE_DATA && attempt == 0 {
            let hinted = u32_at(bytes, 0).filter(|&c| (c as usize) > cap).map(|c| c as usize);
            cap = hinted.unwrap_or(MAX_EXTENTS).min(MAX_EXTENTS);
            continue;
        }
        return Err(err);
    }
    Err(ERROR_MORE_DATA)
}

fn probe_handle(h: HANDLE, disk_number: Option<u32>) -> Result<PhysicalDiskProfile, u32> {
    let dev_res = query_property(h, StorageDeviceProperty, 1024);
    let seek_res = query_property(h, StorageDeviceSeekPenaltyProperty, 64);
    let seek = seek_res.as_deref().ok().and_then(parse_bool_descriptor);
    let trim_res = if seek.is_none() { Some(query_property(h, StorageDeviceTrimProperty, 64)) } else { None };
    let trim = trim_res.as_ref().and_then(|r| r.as_deref().ok()).and_then(parse_bool_descriptor);
    let (model, bus_type) = match dev_res.as_deref().ok().and_then(parse_device_descriptor) {
        Some((m, b)) => (m, Some(b)),
        None => (None, None),
    };
    if bus_type.is_none() && seek.is_none() && trim.is_none() {
        let err = seek_res.err().or_else(|| dev_res.err()).or_else(|| trim_res.and_then(Result::err)).unwrap_or(ERROR_INVALID_DATA);
        return Err(err);
    }
    let media = classify_media(bus_type, seek, trim);
    Ok(PhysicalDiskProfile { disk_number, media, bus_type, model, bytes_per_physical_sector: None, max_transfer_length: None })
}

/// Probes `\\.\PhysicalDrive{disk_number}` without admin rights.
pub fn probe_physical_disk(disk_number: u32) -> Result<PhysicalDiskProfile, u32> {
    let h = open_device(&format!(r"\\.\PhysicalDrive{disk_number}"))?;
    probe_handle(h.0, Some(disk_number))
}

fn resolve_volume_profile<FDisks, FDisk, FVol>(disks: FDisks, mut probe_disk: FDisk, probe_vol: FVol) -> Result<PhysicalDiskProfile, u32>
where
    FDisks: FnOnce() -> Result<Vec<u32>, u32>,
    FDisk: FnMut(u32) -> Result<PhysicalDiskProfile, u32>,
    FVol: FnOnce() -> Result<PhysicalDiskProfile, u32>,
{
    if let Ok(list) = disks() {
        let mut combined: Option<PhysicalDiskProfile> = None;
        for &n in &list {
            if let Ok(p) = probe_disk(n) {
                combined = Some(match combined {
                    None => p,
                    Some(mut acc) => {
                        acc.media = acc.media.conservative(p.media);
                        acc.disk_number = None;
                        acc
                    }
                });
            }
        }
        if let Some(mut profile) = combined {
            if list.len() > 1 { profile.disk_number = None; }
            return Ok(profile);
        }
    }
    probe_vol()
}

/// Probes the physical disk(s) behind `drive`. Returns `Err(ERROR_NOT_SUPPORTED)` for network/optical/missing
/// drives (matching `volume_physical_disks`) without opening them. Falls back to querying the volume handle
/// directly when `PhysicalDrive{N}` is unavailable (e.g. VeraCrypt / RAMDisk).
pub fn probe_volume(drive: char) -> Result<PhysicalDiskProfile, u32> {
    let (letter, _) = drive_index(drive).ok_or(ERROR_INVALID_PARAMETER)?;
    if is_skipped_drive_type(drive_type(letter)) { return Err(ERROR_NOT_SUPPORTED); }
    resolve_volume_profile(
        || volume_physical_disks(letter),
        probe_physical_disk,
        || {
            let h = open_device(&format!(r"\\.\{letter}:"))?;
            probe_handle(h.0, None)
        },
    )
}

static VOLUME_CACHE: Mutex<[Option<PhysicalDiskProfile>; 26]> = Mutex::new([const { None }; 26]);
static EXTENTS_CACHE: Mutex<[Option<Vec<u32>>; 26]> = Mutex::new([const { None }; 26]);

/// Clears cached volume profiles and disk extents. Call on `WM_DEVICECHANGE` so USB drives
/// reconnected under the same drive letter are re-probed.
pub fn clear_cache() {
    *VOLUME_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = [const { None }; 26];
    *EXTENTS_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = [const { None }; 26];
}

/// Cached `probe_volume` by drive letter. Transient probe errors return `UnknownConservative`
/// without caching so a one-off failure does not stick until `clear_cache()`.
pub fn cached_volume_profile(drive: char) -> PhysicalDiskProfile {
    let Some((letter, idx)) = drive_index(drive) else { return PhysicalDiskProfile::unknown(None) };
    if let Some(p) = VOLUME_CACHE.lock().unwrap_or_else(|e| e.into_inner())[idx].clone() { return p; }
    match probe_volume(letter) {
        Ok(profile) => {
            VOLUME_CACHE.lock().unwrap_or_else(|e| e.into_inner())[idx] = Some(profile.clone());
            profile
        }
        Err(_) => PhysicalDiskProfile::unknown(None),
    }
}

/// Cached physical disk numbers for `path` (fixed/removable drive letters only).
pub fn physical_disks_for_path(path: &Path) -> Option<Vec<u32>> {
    let letter = drive_letter_for_path(path)?;
    let (_, idx) = drive_index(letter)?;
    if let Some(v) = EXTENTS_CACHE.lock().unwrap_or_else(|e| e.into_inner())[idx].clone() { return Some(v); }
    let disks = volume_physical_disks(letter).ok()?;
    EXTENTS_CACHE.lock().unwrap_or_else(|e| e.into_inner())[idx] = Some(disks.clone());
    Some(disks)
}

/// Single physical disk number backing `path`, or `None` for UNC/relative/spanned/unprobed paths.
pub fn disk_number_for_path(path: &Path) -> Option<u32> {
    let disks = physical_disks_for_path(path)?;
    (disks.len() == 1).then(|| disks[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_letter_parsing_handles_standard_verbatim_and_rejects_unc() {
        assert_eq!(drive_letter_for_path(Path::new(r"C:\Windows")), Some('C'));
        assert_eq!(drive_letter_for_path(Path::new("d:/games/test")), Some('D'));
        assert_eq!(drive_letter_for_path(Path::new(r"\\?\E:\data")), Some('E'));
        assert_eq!(drive_letter_for_path(Path::new(r"\\?\f:\sub")), Some('F'));
        assert_eq!(drive_letter_for_path(Path::new(r"\\server\share\file")), None);
        assert_eq!(drive_letter_for_path(Path::new(r"\\?\UNC\server\share\file")), None);
        assert_eq!(drive_letter_for_path(Path::new(r"\\.\PhysicalDrive0")), None);
        assert_eq!(drive_letter_for_path(Path::new(r"relative\path")), None);
    }

    #[test]
    fn skipped_drive_types_avoid_network_optical_and_missing() {
        assert!(is_skipped_drive_type(DRIVE_NO_ROOT_DIR));
        assert!(is_skipped_drive_type(DRIVE_REMOTE));
        assert!(is_skipped_drive_type(DRIVE_CDROM));
        assert!(!is_skipped_drive_type(3)); // DRIVE_FIXED
        assert!(!is_skipped_drive_type(2)); // DRIVE_REMOVABLE
    }

    #[test]
    fn resolve_volume_falls_back_to_volume_handle_and_aggregates_multi_extent() {
        // Fallback when PhysicalDrive{N} fails (e.g. VeraCrypt / RAMDisk)
        let fb = resolve_volume_profile(
            || Ok(vec![0]),
            |_| Err(ERROR_ACCESS_DENIED),
            || Ok(PhysicalDiskProfile { media: MediaKind::Ssd, ..PhysicalDiskProfile::unknown(None) }),
        ).unwrap();
        assert_eq!(fb.media, MediaKind::Ssd);
        assert_eq!(fb.disk_number, None);

        // Multi-extent spanned volume (NVMe + HDD) picks the most conservative kind (HDD)
        let spanned = resolve_volume_profile(
            || Ok(vec![0, 1]),
            |n| Ok(PhysicalDiskProfile {
                disk_number: Some(n),
                media: if n == 0 { MediaKind::Nvme } else { MediaKind::Hdd },
                ..PhysicalDiskProfile::unknown(Some(n))
            }),
            || Err(ERROR_GEN_FAILURE),
        ).unwrap();
        assert_eq!(spanned.media, MediaKind::Hdd);
        assert_eq!(spanned.disk_number, None);
    }
}
