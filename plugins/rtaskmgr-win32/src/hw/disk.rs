use std::ptr::null_mut;
use winapi::um::{
    fileapi::{CreateFileW, GetDiskFreeSpaceExW, OPEN_EXISTING},
    handleapi::{CloseHandle, INVALID_HANDLE_VALUE},
    ioapiset::DeviceIoControl,
    winnt::{FILE_SHARE_READ, FILE_SHARE_WRITE},
};
use super::wide;

// ======================= диск =======================
#[derive(Clone, Default, Debug)]
pub struct DiskInfo {
    pub number: u32,
    pub model: String,
    pub kind: String, // SSD / HDD
    pub bus: String,  // NVMe / SATA / USB ...
    pub capacity: u64,
    pub formatted: u64,
}

/// Whether Windows has a page file on one of the volumes `letters` ("D: E:"): it can be on any of them, or nowhere.
pub fn has_page_file(letters: &str) -> bool {
    page_file_on(&winrust_common::reg::get_multi(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management", "ExistingPageFiles"), letters)
}

/// `files` as Windows lists them: `\??\D:\pagefile.sys`.
fn page_file_on(files: &[String], letters: &str) -> bool {
    files.iter().any(|f| letters.split_whitespace().any(|l| f.trim_start_matches(r"\??\").get(..l.len()).is_some_and(|d| d.eq_ignore_ascii_case(l))))
}

#[cfg(test)]
#[test]
fn page_file_is_found_on_its_own_disk() {
    let files = [r"\??\D:\pagefile.sys".to_string()];
    assert!(page_file_on(&files, "d: E:"));
    assert!(!page_file_on(&files, "C:"));
    assert!(!page_file_on(&files, ""));
    assert!(!page_file_on(&[], "C:"));
}

pub(super) fn open_device(path: &str) -> Option<winapi::um::winnt::HANDLE> {
    let h = unsafe { CreateFileW(wide(path).as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null_mut(), OPEN_EXISTING, 0, null_mut()) };
    (h != INVALID_HANDLE_VALUE).then_some(h)
}

pub(super) fn ioctl(h: winapi::um::winnt::HANDLE, code: u32, input: &[u8], out: &mut [u8]) -> bool {
    let mut ret = 0u32;
    unsafe { DeviceIoControl(h, code, input.as_ptr() as *mut _, input.len() as u32, out.as_mut_ptr() as *mut _, out.len() as u32, &mut ret, null_mut()) != 0 }
}

/// Queries the raw vendor + product model string for physical disk `number` via `winrust_common::storage`.
pub(super) fn query_disk_model(number: u32) -> String {
    winrust_common::storage::probe_physical_disk(number).ok().and_then(|p| p.model).unwrap_or_default()
}

/// Размер форматированных томов по буквам вида «C: D:», байт.
pub fn volumes_total(letters: &str) -> u64 {
    use winapi::shared::ntdef::ULARGE_INTEGER;
    let mut sum = 0u64;
    for l in letters.split_whitespace() {
        unsafe {
            let (mut a, mut b, mut c): (ULARGE_INTEGER, ULARGE_INTEGER, ULARGE_INTEGER) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
            if GetDiskFreeSpaceExW(wide(&format!(r"{l}\")).as_ptr(), &mut a, &mut b, &mut c) != 0 {
                sum += *b.QuadPart();
            }
        }
    }
    sum
}


/// Сведения о системном диске (на котором лежит C:).
#[cfg(test)] // the app asks per disk number (disk_info_for); the hardware test checks C:
pub fn disk_info() -> DiskInfo {
    let number = winrust_common::storage::volume_physical_disks('C').ok().and_then(|v| v.first().copied()).unwrap_or(0);
    disk_info_for(number)
}

/// Модель, тип (SSD/HDD), шина и ёмкость физического диска по его номеру.
pub fn disk_info_for(number: u32) -> DiskInfo {
    let formatted = super::drivepool::disk_formatted_bytes(number, &super::drivepool::enumerate_fixed_volumes());
    disk_info_for_formatted(number, Some(formatted))
}

/// Same as `disk_info_for`, reusing an already-discovered per-disk formatted byte count when available.
pub fn disk_info_for_formatted(number: u32, formatted: Option<u64>) -> DiskInfo {
    use winrust_common::storage::{MediaKind, bus_name, probe_physical_disk};
    let mut d = DiskInfo { number, ..Default::default() };
    if let Ok(profile) = probe_physical_disk(number) {
        d.model = profile.model.unwrap_or_default();
        d.bus = profile.bus_type.map(bus_name).unwrap_or("").into();
        d.kind = match profile.media {
            MediaKind::Hdd => "HDD",
            MediaKind::Ssd | MediaKind::Nvme => "SSD",
            MediaKind::UnknownConservative => "",
        }
        .into();
    }
    if let Some(h) = open_device(&format!(r"\\.\PhysicalDrive{}", d.number)) {
        // DISK_GEOMETRY_EX: 24 байта геометрии, затем DiskSize (i64) — размер диска без повышенных прав
        let mut geo = [0u8; 128];
        if ioctl(h, 0x0007_00A0 /*IOCTL_DISK_GET_DRIVE_GEOMETRY_EX*/, &[], &mut geo) {
            d.capacity = i64::from_le_bytes([geo[24], geo[25], geo[26], geo[27], geo[28], geo[29], geo[30], geo[31]]).max(0) as u64;
        }
        unsafe { CloseHandle(h) };
    }
    d.formatted = formatted.unwrap_or(0);
    d
}
