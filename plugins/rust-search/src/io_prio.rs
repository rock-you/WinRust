//! Background I/O priority hints and sequential snapshot file I/O for HDD friendliness.
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    mem::size_of,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_HANDLE, GetLastError, HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        FILE_FLAG_SEQUENTIAL_SCAN, FILE_IO_PRIORITY_HINT_INFO, FileIoPriorityHintInfo,
        IoPriorityHintVeryLow, SetFileInformationByHandle,
    },
};

/// Maximum pre-allocation cap when reading a snapshot file so a huge metadata size
/// never triggers an unbounded allocation before `read_to_end` reads actual bytes.
const MAX_READ_RESERVE: usize = 512 << 20;

/// Win32 requires `FILE_IO_PRIORITY_HINT_INFO` to be aligned on an 8-byte (`LONGLONG`) boundary,
/// even though `sizeof(FILE_IO_PRIORITY_HINT_INFO)` is 4 bytes.
#[repr(C, align(8))]
struct AlignedIoPriorityHint(FILE_IO_PRIORITY_HINT_INFO);

/// Best-effort hint lowering disk I/O priority to `IoPriorityHintVeryLow` on background handles.
/// Returns `Err(win32_error)` on failure; callers on background paths treat errors as non-fatal.
pub(crate) fn set_very_low_io_priority(handle: HANDLE) -> Result<(), u32> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(ERROR_INVALID_HANDLE);
    }
    let hint = AlignedIoPriorityHint(FILE_IO_PRIORITY_HINT_INFO {
        PriorityHint: IoPriorityHintVeryLow,
    });
    let ok = unsafe {
        SetFileInformationByHandle(
            handle,
            FileIoPriorityHintInfo,
            (&hint.0 as *const FILE_IO_PRIORITY_HINT_INFO).cast(),
            size_of::<FILE_IO_PRIORITY_HINT_INFO>() as u32,
        )
    };
    if ok != 0 { Ok(()) } else { Err(unsafe { GetLastError() }) }
}

/// Reads an `RSIDX002` snapshot sequentially using `FILE_FLAG_SEQUENTIAL_SCAN` (normal I/O priority
/// so service startup is not starved) with a bounded pre-reservation and `read_to_end`.
pub(crate) fn read_snapshot(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)?;
    let reserve = file
        .metadata()
        .ok()
        .and_then(|m| usize::try_from(m.len()).ok())
        .map_or(0, |n| n.min(MAX_READ_RESERVE));
    let mut buf = Vec::new();
    let _ = buf.try_reserve_exact(reserve);
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

fn temp_snapshot_path(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "snapshot path has no file name"))?;
    let mut tmp = name.to_os_string();
    tmp.push(".tmp");
    Ok(path.with_file_name(tmp))
}

/// Writes an `RSIDX002` snapshot to a sibling `.tmp` file with `FILE_FLAG_SEQUENTIAL_SCAN` and
/// `IoPriorityHintVeryLow`, closes the handle, and atomically replaces `path`. Cleans up `.tmp` on failure.
pub(crate) fn write_snapshot_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() && !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_snapshot_path(path)?;
    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN)
            .open(&tmp)?;
        let _ = set_very_low_io_priority(file.as_raw_handle() as HANDLE);
        file.write_all(bytes)?;
        // Handle drops here before rename: Windows refuses renaming an open file.
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Index, Shared, save_with};
    use std::{env, mem::align_of, ptr, sync::Mutex};

    fn test_dir(tag: &str) -> PathBuf {
        let d = env::temp_dir().join(format!("rs-io-prio-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn io_priority_hint_struct_is_8_byte_aligned_and_4_bytes_wide() {
        assert!(align_of::<AlignedIoPriorityHint>() >= 8);
        assert_eq!(size_of::<FILE_IO_PRIORITY_HINT_INFO>(), 4);
        let hint = AlignedIoPriorityHint(FILE_IO_PRIORITY_HINT_INFO {
            PriorityHint: IoPriorityHintVeryLow,
        });
        assert_eq!((&hint.0 as *const FILE_IO_PRIORITY_HINT_INFO as usize) % 8, 0);
    }

    #[test]
    fn set_very_low_io_priority_handles_invalid_and_real_file_handles() {
        assert_eq!(set_very_low_io_priority(ptr::null_mut()), Err(ERROR_INVALID_HANDLE));
        assert_eq!(set_very_low_io_priority(INVALID_HANDLE_VALUE), Err(ERROR_INVALID_HANDLE));

        let d = test_dir("handle");
        let p = d.join("probe.bin");
        let f = OpenOptions::new().write(true).create(true).truncate(true).open(&p).unwrap();
        assert_eq!(set_very_low_io_priority(f.as_raw_handle() as HANDLE), Ok(()));
        drop(f);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn snapshot_atomic_write_read_overwrite_and_cleanup_on_error() {
        let d = test_dir("snap");
        let path = d.join("index-C.bin");
        let tmp = temp_snapshot_path(&path).unwrap();

        let mut idx1 = Index::new();
        idx1.insert(5, 0, "Docs");
        idx1.insert(6, 5, "alpha.txt");
        let mut b1 = Vec::new();
        idx1.write_to(&mut b1, 10, 200).unwrap();

        // First write + sequential read round-trip without holding Shared mutex during I/O.
        let sh = Mutex::new(Shared { idx: idx1, jid: 10, usn: 200, saved: None });
        save_with(&sh, |bytes| {
            assert!(sh.try_lock().is_ok(), "Shared mutex must not be held during snapshot disk I/O");
            write_snapshot_atomic(&path, bytes)
        }).unwrap();
        assert!(!tmp.exists(), "temporary file must be renamed away on success");
        let raw1 = read_snapshot(&path).unwrap();
        assert_eq!(raw1, b1);
        let (back1, jid1, usn1) = Index::read_from(&raw1).unwrap();
        assert_eq!((jid1, usn1, back1.len()), (10, 200, 2));

        // Overwrite existing RSIDX002 snapshot atomically.
        let mut idx2 = Index::new();
        idx2.insert(5, 0, "Docs");
        idx2.insert(6, 5, "beta.txt");
        idx2.insert(7, 5, "gamma.txt");
        let mut b2 = Vec::new();
        idx2.write_to(&mut b2, 10, 500).unwrap();
        write_snapshot_atomic(&path, &b2).unwrap();
        assert!(!tmp.exists());
        let raw2 = read_snapshot(&path).unwrap();
        let (back2, jid2, usn2) = Index::read_from(&raw2).unwrap();
        assert_eq!((jid2, usn2, back2.len()), (10, 500, 3));

        // Failed rename (destination is an existing directory) must clean up sibling `.tmp`.
        let dir_target = d.join("blocked-dir");
        fs::create_dir_all(&dir_target).unwrap();
        let blocked_tmp = temp_snapshot_path(&dir_target).unwrap();
        assert!(write_snapshot_atomic(&dir_target, &b2).is_err());
        assert!(!blocked_tmp.exists(), "sibling .tmp must be cleaned up on rename error");

        let _ = fs::remove_dir_all(&d);
    }
}
