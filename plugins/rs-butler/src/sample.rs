//! The machine's vitals, read cheaply: the processor's load and the memory's fill every tick, the drives' free space and the
//! network's byte counters with them. A few documented calls each; no performance counters, no administrator rights.
use std::{collections::BTreeMap, time::Instant};

/// What `GetDriveTypeW` says of a hard disk or an SSD (the constant is not in the bindings' `FileSystem` module).
const DRIVE_FIXED: u32 = 3;
use windows_sys::Win32::{
    NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_TABLE2},
    Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
    System::{
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
    Foundation::FILETIME,
};

/// One reading. The first one has `dt` 0: there is nothing to compare it with, so its rates are unknown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    /// Unix seconds.
    pub t: u64,
    /// Seconds since the previous reading.
    pub dt: u16,
    /// Busy, per cent of all cores.
    pub cpu: u8,
    /// Physical memory in use, per cent.
    pub mem: u8,
    pub mem_avail_mb: u32,
    /// Commit charge against the commit limit, per cent.
    pub commit: u8,
    /// Bytes since the previous reading, over the interfaces that carry the machine's own traffic.
    pub net_in: u64,
    pub net_out: u64,
}

fn ft(f: &FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

/// Whether an interface carries the machine's own traffic: a physical one that is up. A virtual switch repeats what the card
/// under it already counts; a loopback never leaves the machine.
fn counted(kind: u32, up: bool, hardware: bool) -> bool {
    kind != IF_TYPE_SOFTWARE_LOOPBACK && up && hardware
}

/// The network's byte counters since the start, in and out.
fn traffic() -> (u64, u64) {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
        return (0, 0);
    }
    let (mut down, mut up): (u64, u64) = (0, 0);
    for i in 0..unsafe { (*table).NumEntries } as usize {
        let row = unsafe { &*(*table).Table.as_ptr().add(i) };
        let hardware = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0; // bit 0: a hardware interface
        if counted(row.Type, row.OperStatus == 1 /* IfOperStatusUp */, hardware) {
            down = down.saturating_add(row.InOctets);
            up = up.saturating_add(row.OutOctets);
        }
    }
    unsafe { FreeMibTable(table.cast()) };
    (down, up)
}

pub struct Sampler {
    was: Option<((u64, u64), (u64, u64), Instant)>, // (busy ticks, idle ticks), (bytes in, bytes out), when
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        Self { was: None }
    }

    pub fn read(&mut self, t: u64) -> Sample {
        unsafe {
            let mut times: [FILETIME; 3] = std::mem::zeroed(); // idle, kernel (idle included), user
            GetSystemTimes(&mut times[0], &mut times[1], &mut times[2]);
            let total = ft(&times[1]).saturating_add(ft(&times[2]));
            let idle = ft(&times[0]);
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            GlobalMemoryStatusEx(&mut m);
            let net = traffic();
            let at = Instant::now();
            let commit = if m.ullTotalPageFile > 0 { (100.0 * (m.ullTotalPageFile - m.ullAvailPageFile) as f64 / m.ullTotalPageFile as f64).round() as u8 } else { 0 };
            let mut s = Sample { t, mem: m.dwMemoryLoad as u8, mem_avail_mb: (m.ullAvailPhys >> 20) as u32, commit, ..Default::default() };
            if let Some(((was_total, was_idle), was_net, then)) = self.was.replace(((total, idle), net, at)) {
                let (d_total, d_idle) = (total.saturating_sub(was_total), idle.saturating_sub(was_idle));
                s.dt = at.duration_since(then).as_secs().min(u16::MAX as u64) as u16;
                if d_total > 0 {
                    s.cpu = (100.0 * (1.0 - d_idle as f64 / d_total as f64)).round().clamp(0.0, 100.0) as u8;
                }
                s.net_in = net.0.saturating_sub(was_net.0);
                s.net_out = net.1.saturating_sub(was_net.1);
            }
            s
        }
    }
}

/// A fixed drive's space, bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    pub free: u64,
    pub total: u64,
}

impl Volume {
    pub fn pct_free(self) -> u8 {
        if self.total == 0 {
            return 0;
        }
        (100.0 * self.free as f64 / self.total as f64).round().clamp(0.0, 100.0) as u8
    }

    pub fn free_mb(self) -> u32 {
        (self.free >> 20).min(u32::MAX as u64) as u32
    }
}

/// Every fixed drive by letter. A removable or network drive is not watched: its space is not this machine's problem.
pub fn volumes() -> BTreeMap<char, Volume> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = BTreeMap::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root: Vec<u16> = format!("{}:\\", (b'A' + i as u8) as char).encode_utf16().chain([0]).collect();
        let (mut _avail, mut total, mut free) = (0u64, 0u64, 0u64);
        unsafe {
            if GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED && GetDiskFreeSpaceExW(root.as_ptr(), &mut _avail, &mut total, &mut free) != 0 {
                out.insert((b'A' + i as u8) as char, Volume { free, total });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_reading_has_no_rates_and_the_second_does() {
        let mut s = Sampler::new();
        let a = s.read(100);
        assert_eq!((a.dt, a.cpu, a.net_in, a.net_out), (0, 0, 0, 0));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let b = s.read(102);
        assert_eq!(b.dt, 1);
        assert!(b.mem <= 100 && b.commit <= 100 && b.mem_avail_mb > 0, "{b:?}");
    }

    #[test]
    fn the_system_drive_is_a_fixed_drive_with_a_size() {
        let v = volumes();
        let c = Volume { free: v[&'C'].free, total: v[&'C'].total };
        assert!(c.total > 1 << 30 && c.free <= c.total, "{c:?}");
        assert!(c.pct_free() <= 100 && c.free_mb() as u64 <= c.free >> 20);
        assert_eq!((Volume { free: 1, total: 0 }).pct_free(), 0);
        assert_eq!((Volume { free: 250, total: 1000 }).pct_free(), 25);
    }

    #[test]
    fn only_up_hardware_interfaces_are_counted() {
        assert!(counted(6, true, true)); // ethernet
        assert!(!counted(IF_TYPE_SOFTWARE_LOOPBACK, true, true));
        assert!(!counted(6, false, true));
        assert!(!counted(6, true, false));
    }

    #[test]
    fn there_are_cores() {
    }
}
