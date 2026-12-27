//! NTFS stores a copy of the size in each directory entry. Writing through
//! another hard link does not necessarily refresh that copy. Read metadata
//! by name on cold scans only, with one reusable UTF-16 buffer per folder.
use std::{
    ffi::OsString,
    fs::File,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    sync::OnceLock,
};
use windows_sys::Win32::{
    Storage::FileSystem::*,
    System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
};

#[repr(C)]
#[derive(Default)]
struct Basic {
    id: u64,
    times: [i64; 4],
    allocation: i64,
    bytes: u64,
    attributes: u32,
    tag: u32,
    links: u32,
    device: u32,
    flags: u32,
    reserved: u32,
    volume: i64,
    extended: [u8; 16],
}
type ByName = unsafe extern "system" fn(*const u16, i32, *mut Basic, u32) -> i32;

fn query(path: &[u16]) -> Option<(u64, u64, u32)> {
    static FAST: OnceLock<Option<ByName>> = OnceLock::new();
    let fast = FAST.get_or_init(|| unsafe {
        let module = GetModuleHandleW(crate::w("kernelbase.dll").as_ptr());
        let addr = GetProcAddress(module, c"GetFileInformationByName".as_ptr().cast())?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, ByName>(addr))
    });
    let mut info = Basic::default();
    if let Some(get) = fast
        && unsafe { get(path.as_ptr(), 3, &mut info, size_of::<Basic>() as u32) } != 0
    {
        return (info.attributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) == 0)
            .then_some((info.bytes, info.id, info.links));
    }
    // Older builds without FileStatBasicByNameInfo.
    let f = File::options()
        .read(true)
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(OsString::from_wide(&path[..path.len() - 1]))
        .ok()?;
    let mut i: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0
        || i.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
    {
        return None;
    }
    Some((
        (u64::from(i.nFileSizeHigh) << 32) | u64::from(i.nFileSizeLow),
        (u64::from(i.nFileIndexHigh) << 32) | u64::from(i.nFileIndexLow),
        i.nNumberOfLinks,
    ))
}

pub(super) fn size(path: &mut Vec<u16>, name: &[u16]) -> Option<(u64, u64, u32)> {
    let len = path.len();
    path.push(b'\\' as u16);
    path.extend(name.iter().take_while(|&&ch| ch != 0));
    path.push(0);
    let result = query(path);
    path.truncate(len);
    result
}
