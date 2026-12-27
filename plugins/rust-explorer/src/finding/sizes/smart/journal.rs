//! Only read the unprivileged journal. Never create or resize one, or request elevation.
use super::{Index, cancelled};
use std::{
    fs::File,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::{
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Ioctl::*},
};

pub(super) fn directory(path: &Path) -> Option<(File, u32, u64)> {
    let f = File::options()
        .access_mode(0)
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != FILE_ATTRIBUTE_DIRECTORY
    {
        return None;
    }
    Some((f, info.dwVolumeSerialNumber, (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow)))
}

fn ioctl(f: &File, code: u32, input: Option<&READ_USN_JOURNAL_DATA_V1>, buf: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    let (ptr, len) = input.map_or((std::ptr::null(), 0), |i| (std::ptr::from_ref(i).cast(), size_of_val(i) as u32));
    let ok = unsafe {
        DeviceIoControl(f.as_raw_handle(), code, ptr, len, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n, std::ptr::null_mut())
    };
    (ok != 0 && n as usize <= buf.len()).then_some(n as usize)
}

pub(super) struct Journal {
    root: File,
    pub serial: u32,
}

impl Journal {
    pub fn open(letter: char) -> Option<Self> {
        let (root, serial, _) = directory(Path::new(&format!("{letter}:\\")))?;
        Some(Self { root, serial })
    }

    pub fn query(&self) -> Option<USN_JOURNAL_DATA_V0> {
        let mut buf = [0u8; 128];
        if ioctl(&self.root, FSCTL_QUERY_USN_JOURNAL, None, &mut buf)? < size_of::<USN_JOURNAL_DATA_V0>() {
            return None;
        }
        Some(unsafe { buf.as_ptr().cast::<USN_JOURNAL_DATA_V0>().read_unaligned() })
    }

    // Consume a bounded snapshot. Unsupported records, rollover and lost continuity
    // are cache misses. No blocking wait for future journal entries.
    pub fn advance(&self, index: &mut Index, era: u32) -> bool {
        let Some(end) = self.query() else { return false };
        if !continuous(index, &end) {
            return false;
        }
        if index.next == end.NextUsn {
            return true;
        }
        if index.nodes.is_empty() {
            index.next = end.NextUsn;
            return true;
        }
        let mut buf = vec![0u8; 64 * 1024];
        let mut changed = Vec::new();
        while index.next < end.NextUsn {
            if cancelled(era) {
                return false;
            }
            let req = READ_USN_JOURNAL_DATA_V1 {
                StartUsn: index.next,
                ReasonMask: u32::MAX,
                UsnJournalID: index.journal,
                MinMajorVersion: 2,
                MaxMajorVersion: 2,
                ..Default::default()
            };
            let Some(n) = ioctl(&self.root, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, Some(&req), &mut buf) else { return false };
            if n < 8 {
                return false;
            }
            let next = i64::from_le_bytes(buf[..8].try_into().unwrap());
            if next <= index.next || !invalidate_records(index, &buf[8..n], &mut changed) {
                return false;
            }
            index.next = next;
        }
        index.invalidate_new_links(&mut changed);
        true
    }
}

fn continuous(idx: &Index, end: &USN_JOURNAL_DATA_V0) -> bool {
    idx.journal == end.UsnJournalID
        && idx.next >= end.FirstUsn.max(end.LowestValidUsn)
        && idx.next <= end.NextUsn
        && end.NextUsn.saturating_sub(idx.next) <= 16 * 1024 * 1024
}

fn invalidate_records(idx: &mut Index, mut data: &[u8], changed: &mut Vec<u32>) -> bool {
    while !data.is_empty() {
        if data.len() < 60 {
            return false;
        }
        let n = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        if n < 60 || n > data.len() || data[4..6] != 2u16.to_le_bytes() {
            return false;
        }
        let reason = u32::from_le_bytes(data[40..44].try_into().unwrap());
        let file = u64::from_le_bytes(data[8..16].try_into().unwrap());
        if reason & USN_REASON_HARD_LINK_CHANGE != 0 {
            changed.push(super::tag(file));
        }
        // A move has two records. Invalidate the old chain and the new parent.
        idx.invalidate_file(file);
        idx.invalidate(u64::from_le_bytes(data[16..24].try_into().unwrap()));
        data = &data[n..];
    }
    true
}

pub(super) struct Meter {
    volume: File,
    prev: Option<(i64, i64)>,
}

impl Meter {
    pub fn open(letter: char) -> Option<Self> {
        let volume = File::options().read(true).access_mode(0).open(format!(r"\\.\{letter}:")).ok()?;
        Some(Self { volume, prev: None })
    }

    pub fn busy(&mut self) -> bool {
        let mut buf = [0u8; size_of::<DISK_PERFORMANCE>()];
        if ioctl(&self.volume, IOCTL_DISK_PERFORMANCE, None, &mut buf) != Some(buf.len()) {
            return false;
        }
        let p = unsafe { buf.as_ptr().cast::<DISK_PERFORMANCE>().read_unaligned() };
        let prev = self.prev.replace((p.QueryTime, p.IdleTime));
        busy_sample(p.QueueDepth, p.QueryTime, p.IdleTime, prev)
    }
}

fn busy_sample(depth: u32, now: i64, idle_now: i64, prev: Option<(i64, i64)>) -> bool {
    depth >= 3
        || prev.is_some_and(|(t, idle)| {
            let span = now.saturating_sub(t);
            span > 0 && idle_now >= idle && idle_now.saturating_sub(idle) < span / 5
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pauses_and_resumes_with_load() {
        assert!(busy_sample(3, 10, 5, None));
        assert!(busy_sample(1, 110, 15, Some((10, 5))));
        assert!(!busy_sample(1, 210, 105, Some((110, 15))));
        assert!(!busy_sample(0, 1, 1, Some((210, 105))));
    }
    #[test]
    fn rejects_gaps_and_malformed_records() {
        let mut idx = Index { next: 10, journal: 1, ..Default::default() };
        let mut end = USN_JOURNAL_DATA_V0 { FirstUsn: 10, NextUsn: 20, UsnJournalID: 1, ..Default::default() };
        assert!(continuous(&idx, &end));
        end.FirstUsn = 11;
        assert!(!continuous(&idx, &end));
        end.FirstUsn = 0;
        end.UsnJournalID = 2;
        assert!(!continuous(&idx, &end));
        assert!(!invalidate_records(&mut idx, &[0; 64], &mut vec![]));
        assert!(!invalidate_records(&mut idx, &[1; 16], &mut vec![]));
    }
}
