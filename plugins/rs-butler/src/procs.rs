//! What every process uses, from one call into the kernel (opening them one by one costs several calls each and says nothing
//! about the protected ones). The layout is `SYSTEM_PROCESS_INFORMATION` without the threads that follow it; the task manager
//! reads the same structure (`rtaskmgr-win32/src/sys/usage.rs`) and checks it against `GetProcessTimes`.
use std::{collections::HashMap, mem::size_of};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    /// When it was started: tells a PID used again from the process that had it before.
    pub born: u64,
    /// Kernel and user time since it started, in 100 ns units.
    pub cpu: u64,
    /// Private memory, bytes (the commit charge: what the process has really taken).
    pub private: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Unix seconds.
    pub t: u64,
    pub procs: Vec<Proc>,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, info: *mut std::ffi::c_void, len: u32, ret: *mut u32) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Spi {
    next: u32,
    threads: u32,
    private_ws: u64,
    faults: [u32; 2],
    cycles: u64,
    created: u64,
    user: u64,
    kernel: u64,
    name: (usize, usize),
    priority: usize,
    pid: usize,
    parent: usize,
    handles: [u32; 2], // and the session
    key: usize,
    virt: [usize; 2],
    page_faults: usize,
    ws: [usize; 2],
    pools: [usize; 4],
    pagefile: usize,
    pagefile_peak: usize,
    private_pages: usize,
    ops: [u64; 3],
    read: u64,
    written: u64,
    other: u64,
}

/// Every process now. Empty: the kernel did not answer.
pub fn snapshot(t: u64) -> Snapshot {
    let mut buf = vec![0u64; 1 << 16];
    for _ in 0..4 {
        let (len, mut need) = (buf.len() * 8, 0u32);
        let st = unsafe { NtQuerySystemInformation(5 /* SystemProcessInformation */, buf.as_mut_ptr().cast(), len as u32, &mut need) };
        if st as u32 == 0xC000_0004 /* STATUS_INFO_LENGTH_MISMATCH */ {
            buf = vec![0; need as usize / 8 + (1 << 13)]; // more may start before the next try
            continue;
        }
        if st < 0 {
            break;
        }
        let mut procs = Vec::with_capacity(256);
        let mut at = 0usize;
        while at + size_of::<Spi>() <= len {
            let p = unsafe { buf.as_ptr().cast::<u8>().add(at).cast::<Spi>().read_unaligned() };
            procs.push(Proc {
                pid: p.pid as u32,
                name: unsafe { image_name(p.name) },
                born: p.created,
                cpu: p.kernel.saturating_add(p.user),
                private: p.private_pages as u64, // bytes: what Task Manager shows as the commit size
            });
            if p.next == 0 {
                break;
            }
            at += p.next as usize;
        }
        return Snapshot { t, procs };
    }
    Snapshot { t, procs: vec![] }
}

/// The image name out of the `UNICODE_STRING` at the struct's offset: its length in bytes, and the buffer. The idle process and
/// the kernel's own one have none in the struct; they get the names Task Manager shows.
unsafe fn image_name((len, buffer): (usize, usize)) -> String {
    if buffer == 0 {
        return String::new();
    }
    let units = unsafe { std::slice::from_raw_parts(buffer as *const u16, (len & 0xFFFF) / 2) };
    String::from_utf16_lossy(units)
}

/// A process over one minute: its share of the machine and how fast its memory grows. Two snapshots apart; the growth is
/// per minute, and 0 when they are closer than 20 seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Rate {
    pub pid: u32,
    pub born: u64,
    pub name: String,
    /// Of the whole machine, 0..100 (a process on one core of eight shows about 12).
    pub cpu_pct: f32,
    pub private_mb: f32,
    pub grow_mb_per_min: f32,
}

fn name_of(p: &Proc) -> String {
    match p.pid {
        0 if p.name.is_empty() => "Idle".into(),
        4 if p.name.is_empty() => "System".into(),
        _ => p.name.clone(),
    }
}

pub fn diff(was: &Snapshot, now: &Snapshot) -> Vec<Rate> {
    let before: HashMap<(u32, u64), &Proc> = was.procs.iter().map(|p| ((p.pid, p.born), p)).collect();
    let secs = now.t.saturating_sub(was.t) as f32;
    let per_min = |d: f32| if secs >= 20.0 { d * 60.0 / secs } else { 0.0 };
    now.procs
        .iter()
        .filter(|p| p.pid != 0 && p.pid != 4)
        .filter_map(|p| {
            let old = before.get(&(p.pid, p.born))?;
            let cpu = (p.cpu.saturating_sub(old.cpu)) as f32 / 1e7; // seconds
            let grew = (p.private.saturating_sub(old.private)) as f32 / (1048576.0);
            Some(Rate {
                pid: p.pid,
                born: p.born,
                name: name_of(p),
                cpu_pct: if secs > 0.0 { (100.0 * cpu / secs).clamp(0.0, 100.0) } else { 0.0 },
                private_mb: p.private as f32 / 1048576.0,
                grow_mb_per_min: per_min(grew),
            })
        })
        .collect()
}

/// The names with the largest share, the share summed over the processes of one name: `(name, per cent)`.
pub fn top_cpu(rates: &[Rate], n: usize) -> Vec<(String, f32)> {
    let mut by: Vec<(String, f32)> = Vec::new();
    for r in rates {
        match by.iter_mut().find(|(k, _)| k == &r.name) {
            Some((_, v)) => *v += r.cpu_pct,
            None => by.push((r.name.clone(), r.cpu_pct)),
        }
    }
    by.sort_by(|a, b| b.1.total_cmp(&a.1));
    by.truncate(n);
    by
}

/// The processes with the most private memory: `(name, MB)`, one line per process (a browser's helpers are separate).
pub fn top_memory(now: &Snapshot, n: usize) -> Vec<(String, u32)> {
    let mut v: Vec<(String, u32)> = now.procs.iter().filter(|p| p.pid != 0 && p.pid != 4).map(|p| (name_of(p), (p.private / 1048576).min(u32::MAX as u64) as u32)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v.truncate(n);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_and_the_process_itself_say_the_same() {
        use windows_sys::Win32::{Foundation::FILETIME, System::Threading::{GetCurrentProcess, GetProcessTimes}};
        let (born, cpu) = unsafe {
            let (mut a, mut b, mut c, mut d): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
            GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut c, &mut d);
            let f = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
            (f(a), f(c).saturating_add(f(d)))
        };
        let me = std::process::id();
        std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let all = snapshot(0);
        let mine = all.procs.iter().find(|p| p.pid == me).unwrap();
        assert_eq!(mine.born, born);
        assert!(mine.cpu >= cpu, "{} {}", mine.cpu, cpu);
        assert!(mine.name.to_lowercase().ends_with(".exe"), "{}", mine.name);
        assert!(mine.private > 1 << 20);
        // the commit charge the kernel counts for us is what GetProcessMemoryInfo calls PrivateUsage
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
        let mut pm: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        pm.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut pm as *mut _ as *mut PROCESS_MEMORY_COUNTERS, pm.cb) };
        assert!((mine.private as i64 - pm.PrivateUsage as i64).abs() < (pm.PrivateUsage as i64 / 5).max(16 << 20), "{} vs {}", mine.private, pm.PrivateUsage);
        assert!(all.procs.len() > 20 && all.procs.iter().any(|p| p.pid == 4), "{} processes", all.procs.len());
    }

    fn snap(t: u64, procs: Vec<Proc>) -> Snapshot {
        Snapshot { t, procs }
    }

    #[test]
    fn rates_need_the_same_process_not_just_the_same_pid() {
        let p = |pid, born, cpu, private| Proc { pid, name: "a.exe".into(), born, cpu, private };
        let was = snap(0, vec![p(1, 10, 0, 100 << 20), p(2, 20, 0, 100 << 20)]);
        let now = snap(60, vec![p(1, 10, 300_000_000, 160 << 20), p(2, 21, 600_000_000, 900 << 20), p(3, 30, 0, 0)]);
        let r = diff(&was, &now);
        assert_eq!(r.len(), 1, "a reused PID and a new process have no history");
        assert_eq!((r[0].pid, r[0].cpu_pct as u32, r[0].grow_mb_per_min as u32), (1, 50, 60));
        assert!(diff(&snap(0, vec![]), &now).is_empty());
    }

    #[test]
    fn the_leading_names_are_summed_per_name() {
        let r = |name: &str, cpu| Rate { pid: 1, born: 0, name: name.into(), cpu_pct: cpu, private_mb: 1.0, grow_mb_per_min: 0.0 };
        assert_eq!(top_cpu(&[r("b", 3.0), r("a", 5.0), r("a", 4.0), r("c", 1.0)], 2), vec![("a".to_string(), 9.0), ("b".to_string(), 3.0)]);
    }

    #[test]
    fn the_idle_and_system_processes_are_named_like_the_task_manager_shows_them() {
        let all = snapshot(0);
        assert!(all.procs.iter().filter(|p| p.pid == 0 || p.pid == 4).all(|p| !name_of(p).is_empty()));
    }
}
