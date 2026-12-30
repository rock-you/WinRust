//! One value a minute, kept for a week, and for every drive its free space for a fortnight: what the baselines, the trends and the
//! daily review are read from. An append-only file of fixed 16-byte records, written at a very low I/O priority every few
//! minutes (a hard disk never seeks for it), compacted to the newest `cap` records when it outgrows them. A torn tail (power
//! loss while writing) is dropped on load.
use std::{
    collections::VecDeque,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{FileIoPriorityHintInfo, SetFileInformationByHandle},
};

pub const LEN: usize = 16;
const HEADER: usize = 8;

/// A little-endian integer out of a fixed-width slice of a record.
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b.try_into().unwrap())
}

fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes(b.try_into().unwrap())
}

/// A minute's means: what the detectors read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    /// Unix minutes.
    pub minute: u32,
    pub cpu: u8,
    pub mem: u8,
    pub commit: u8,
    /// Kilobytes over the minute.
    pub net_in_kb: u32,
    pub net_out_kb: u32,
}

impl Point {
    pub fn encode(p: Point) -> [u8; LEN] {
        let mut b = [0u8; LEN];
        b[0..4].copy_from_slice(&p.minute.to_le_bytes());
        b[4] = p.cpu;
        b[5] = p.mem;
        b[6] = p.commit;
        b[8..12].copy_from_slice(&p.net_in_kb.to_le_bytes());
        b[12..16].copy_from_slice(&p.net_out_kb.to_le_bytes());
        b
    }

    pub fn decode(b: [u8; LEN]) -> Option<Point> {
        (b[7] == 0).then(|| Point { minute: le32(&b[0..4]), cpu: b[4], mem: b[5], commit: b[6], net_in_kb: le32(&b[8..12]), net_out_kb: le32(&b[12..16]) })
    }

    pub fn minute(p: Point) -> u32 {
        p.minute
    }

    pub fn lane(_: Point) -> u16 {
        0
    }
}

/// A drive's free space at one minute.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VolPoint {
    pub minute: u32,
    pub letter: char,
    pub free_mb: u32,
}

impl VolPoint {
    pub fn encode(v: VolPoint) -> [u8; LEN] {
        let mut b = [0u8; LEN];
        b[0..4].copy_from_slice(&v.minute.to_le_bytes());
        b[4..6].copy_from_slice(&(v.letter as u16).to_le_bytes());
        b[8..12].copy_from_slice(&v.free_mb.to_le_bytes());
        b
    }

    pub fn decode(b: [u8; LEN]) -> Option<VolPoint> {
        if b[6] != 0 || b[7] != 0 || b[12..16] != [0; 4] {
            return None;
        }
        let letter = char::from_u32(le16(&b[4..6]) as u32)?;
        Some(VolPoint { minute: le32(&b[0..4]), letter, free_mb: le32(&b[8..12]) })
    }

    pub fn minute(v: VolPoint) -> u32 {
        v.minute
    }

    pub fn lane(v: VolPoint) -> u16 {
        v.letter as u16
    }
}

#[derive(Clone)]
pub struct Series<T: Copy> {
    pub items: VecDeque<T>,
    pending: Vec<T>,
    path: PathBuf,
    cap: usize,
    /// How many of the stream's records the file holds (the file is never behind what is in memory).
    written: usize,
    encode: fn(T) -> [u8; LEN],
    minute: fn(T) -> u32,
    /// What else tells two records of one minute apart: 0 for the machine, the drive letter for a drive.
    lane: fn(T) -> u16,
}

/// Background work must not make a busy disk seek: its writes go to the queue's very low end (see `docs/agents/windows-internals-and-hdd.md`).
fn low_priority(f: &File) {
    #[repr(C)]
    struct IoPriority {
        hint: i32,
    }
    let io = IoPriority { hint: 0 /* IoPriorityHintVeryLow */ };
    unsafe { SetFileInformationByHandle(f.as_raw_handle() as HANDLE, FileIoPriorityHintInfo, (&io as *const IoPriority).cast(), size_of::<IoPriority>() as u32) };
}

impl<T: Copy> Series<T> {
    /// Nothing on disk yet: what is pushed is kept in memory and written at the first flush.
    pub fn empty(path: &Path, cap: usize, encode: fn(T) -> [u8; LEN], minute: fn(T) -> u32, lane: fn(T) -> u16) -> Self {
        Self { items: VecDeque::new(), pending: Vec::new(), path: path.to_path_buf(), cap, written: 0, encode, minute, lane }
    }

    /// Reads what the file holds; a file of another kind, or none, starts empty.
    pub fn open(path: &Path, cap: usize, magic: &[u8; 4], encode: fn(T) -> [u8; LEN], decode: fn([u8; LEN]) -> Option<T>, minute: fn(T) -> u32, lane: fn(T) -> u16) -> io::Result<Self> {
        let mut s = Self::empty(path, cap, encode, minute, lane);
        if let Ok(mut f) = File::open(path) {
            let mut bytes = Vec::new();
            if f.read_to_end(&mut bytes).is_ok() && bytes.get(..4) == Some(magic) && bytes.len() >= HEADER {
                let mut last = 0u32;
                for raw in bytes[HEADER..].chunks_exact(LEN) {
                    let Ok(b) = <[u8; LEN]>::try_from(raw) else { continue };
                    match decode(b) {
                        Some(item) if minute(item) >= last => {
                            last = minute(item);
                            s.items.push_back(item);
                        }
                        _ => break, // torn or out of order: nothing after it is trusted
                    }
                }
                s.written = s.items.len();
                while s.items.len() > cap {
                    s.items.pop_front();
                }
            }
        }
        Ok(s)
    }

    pub fn push(&mut self, item: T) {
        let (m, lane) = ((self.minute)(item), (self.lane)(item));
        let again = self.items.iter().rev().take_while(|b| (self.minute)(**b) >= m).any(|b| (self.minute)(*b) == m && (self.lane)(*b) == lane);
        if again || self.items.back().is_some_and(|b| (self.minute)(*b) > m) {
            return; // the same minute and lane again, or the clock went back: a minute is one value per lane
        }
        self.items.push_back(item);
        self.pending.push(item);
        while self.items.len() > self.cap {
            self.items.pop_front();
        }
    }

    pub fn last(&self) -> Option<T> {
        self.items.back().copied()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// The items of the last `minutes` (by their own stamps, so a gap while the machine was off shows as one).
    pub fn since(&self, minutes: u32) -> Vec<T> {
        let Some(last) = self.last() else { return Vec::new() };
        let from = ((self.minute)(last) as u64).saturating_sub(minutes as u64) as u32;
        self.items.iter().copied().filter(|i| (self.minute)(*i) >= from).collect()
    }

    /// Writes what is pending: appended, or the whole file rewritten when it would outgrow `cap` records.
    pub fn flush(&mut self, magic: &[u8; 4]) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if self.written + self.pending.len() > self.cap {
            let mut bytes = Vec::with_capacity(HEADER + self.items.len() * LEN);
            bytes.extend_from_slice(magic);
            bytes.extend_from_slice(&[1, 0, LEN as u8, 0]);
            bytes.extend(self.items.iter().flat_map(|i| (self.encode)(*i)));
            let mut f = low_first(OpenOptions::new().write(true).create(true).truncate(true).open(&self.path)?)?;
            f.write_all(&bytes)?;
            self.written = self.items.len();
        } else {
            let mut f = low_first(OpenOptions::new().append(true).create(true).open(&self.path)?)?;
            if f.metadata().map(|m| m.len() == 0).unwrap_or(true) {
                f.write_all(magic)?;
                f.write_all(&[1, 0, LEN as u8, 0])?;
            }
            f.write_all(&self.pending.iter().flat_map(|i| (self.encode)(*i)).collect::<Vec<u8>>())?;
            self.written += self.pending.len();
        }
        self.pending.clear();
        Ok(())
    }
}

fn low_first(f: File) -> io::Result<File> {
    low_priority(&f);
    Ok(f)
}

/// The readings of one minute, summed into its point. The first reading of a sampler has no rates and is skipped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Acc {
    cpu: u64,
    dt: u64,
    net_in: u64,
    net_out: u64,
    mem: u8,
    commit: u8,
    pub avail_mb: u32,
}

impl Acc {
    pub fn push(&mut self, s: &crate::sample::Sample) {
        if s.dt == 0 {
            return;
        }
        self.cpu += s.cpu as u64 * s.dt as u64;
        self.dt += s.dt as u64;
        self.net_in += s.net_in;
        self.net_out += s.net_out;
        (self.mem, self.commit, self.avail_mb) = (s.mem, s.commit, s.mem_avail_mb);
    }

    /// The minute's means, in kilobytes per minute for the network; None without a reading.
    pub fn point(&self, minute: u32) -> Option<Point> {
        (self.dt > 0).then(|| Point {
            minute,
            cpu: (self.cpu / self.dt.max(1)) as u8,
            mem: self.mem,
            commit: self.commit,
            net_in_kb: ((self.net_in as u128 * 60) / (1024 * self.dt as u128)).min(u32::MAX as u128) as u32,
            net_out_kb: ((self.net_out as u128 * 60) / (1024 * self.dt as u128)).min(u32::MAX as u128) as u32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rs-butler-{name}-{}", std::process::id()))
    }

    fn pts(n: u32, from: u32) -> Vec<Point> {
        (0..n).map(|i| Point { minute: from + i, cpu: i as u8, mem: 50, commit: 60, net_in_kb: 1, net_out_kb: 2 }).collect()
    }

    #[test]
    fn points_round_trip_through_sixteen_bytes() {
        let p = Point { minute: 0xFFFF_FFFF, cpu: 100, mem: 1, commit: 255, net_in_kb: 123_456, net_out_kb: 7 };
        assert_eq!(Point::decode(Point::encode(p)), Some(p));
        let v = VolPoint { minute: 500, letter: 'D', free_mb: 4_294_967_000 };
        assert_eq!(VolPoint::decode(VolPoint::encode(v)), Some(v));
        let mut bad = Point::encode(p);
        bad[7] = 1;
        assert_eq!(Point::decode(bad), None);
    }

    #[test]
    fn what_is_pushed_is_flushed_and_read_back() {
        let path = temp("series");
        let _ = std::fs::remove_file(&path);
        {
            let mut s: Series<Point> = Series::open(&path, 100, b"BTLH", Point::encode, Point::decode, Point::minute, Point::lane).unwrap();
            for p in pts(5, 10) {
                s.push(p);
            }
            s.push(pts(1, 14)[0]);
            s.flush(b"BTLH").unwrap();
            assert_eq!(s.len(), 5, "a minute is one value");
        }
        let s: Series<Point> = Series::open(&path, 100, b"BTLH", Point::encode, Point::decode, Point::minute, Point::lane).unwrap();
        assert_eq!(s.items.iter().map(|p| Point::minute(*p)).collect::<Vec<_>>(), (10..15).collect::<Vec<_>>());
        assert_eq!(s.since(2).len(), 3);
        assert_eq!(s.since(1000).len(), 5);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_file_that_outgrows_its_cap_is_compacted_and_a_torn_tail_is_dropped() {
        let path = temp("compact");
        let _ = std::fs::remove_file(&path);
        {
            let mut s: Series<Point> = Series::open(&path, 4, b"BTLH", Point::encode, Point::decode, Point::minute, Point::lane).unwrap();
            for p in pts(6, 0) {
                s.push(p);
            }
            s.flush(b"BTLH").unwrap();
            assert_eq!(s.items.iter().map(|p| p.minute).collect::<Vec<_>>(), (2..6).collect::<Vec<_>>());
        }
        let mut bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), HEADER + 4 * LEN, "only the newest cap records are on disk");
        bytes.extend(Point::encode(pts(1, 6)[0])[..9].iter()); // a write that did not finish
        std::fs::write(&path, &bytes).unwrap();
        let s: Series<Point> = Series::open(&path, 4, b"BTLH", Point::encode, Point::decode, Point::minute, Point::lane).unwrap();
        assert_eq!(s.len(), 4);
        bytes.truncate(3);
        std::fs::write(&path, &bytes).unwrap();
        let s: Series<Point> = Series::open(&path, 4, b"BTLH", Point::encode, Point::decode, Point::minute, Point::lane).unwrap();
        assert_eq!(s.len(), 0, "a file of another kind starts empty");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_clock_going_back_drops_the_minute() {
        let path = temp("clock");
        let mut s: Series<Point> = Series::open(&path, 10, b"BTLH", Point::encode, Point::decode, Point::minute, Point::lane).unwrap();
        for p in pts(3, 100) {
            s.push(p);
        }
        s.push(pts(1, 90)[0]);
        s.push(pts(1, 102)[0]);
        assert_eq!(s.len(), 3);
        assert_eq!(s.since(0).len(), 1, "only the last minute");
    }

    #[test]
    fn a_minutes_readings_are_averaged() {
        let mut a = Acc::default();
        assert_eq!(a.point(5), None);
        let s = |dt, cpu, net| crate::sample::Sample { dt, cpu, net_in: net, mem: 70, commit: 60, mem_avail_mb: 9000, ..Default::default() };
        a.push(&s(0, 99, 1 << 20));
        assert_eq!(a.point(5), None, "the sampler's first reading has no rate");
        a.push(&s(30, 20, 2 << 20));
        a.push(&s(30, 40, 6 << 20));
        assert_eq!(a.point(5), Some(Point { minute: 5, cpu: 30, mem: 70, commit: 60, net_in_kb: 8192, net_out_kb: 0 }));
        assert_eq!(a.avail_mb, 9000);
    }
}
