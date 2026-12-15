//! High-resolution 5-second system history (`WRH2` binary log) and per-process Watch tracking.
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAGIC: &[u8; 4] = b"WRH2";
const VERSION: u16 = 2;
const HEADER_LEN: usize = 8;
const REC_LEN: usize = 64;
const NAME_MAX: usize = 37;
const TRIM_SLACK: usize = 256;

pub const MAX_FRAMES_5S: usize = 17_280; // 24 h @ 5 s
pub const MAX_WATCH_POINTS: usize = 7_200; // 2 h @ 1 s

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HistRange {
    Min15,
    #[default]
    Hour1,
    Hour6,
    Hour24,
}

impl HistRange {
    pub fn next(self) -> Self {
        match self {
            HistRange::Min15 => HistRange::Hour1,
            HistRange::Hour1 => HistRange::Hour6,
            HistRange::Hour6 => HistRange::Hour24,
            HistRange::Hour24 => HistRange::Min15,
        }
    }

    pub fn max_frames(self) -> usize {
        match self {
            HistRange::Min15 => 180,
            HistRange::Hour1 => 720,
            HistRange::Hour6 => 4_320,
            HistRange::Hour24 => MAX_FRAMES_5S,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HistRange::Min15 => "15m",
            HistRange::Hour1 => "1h",
            HistRange::Hour6 => "6h",
            HistRange::Hour24 => "24h",
        }
    }
}

/// Downsamples `frames` into at most `max_buckets` frames while preserving peak spikes in each bucket.
pub fn downsample_frames(frames: &[&Frame5s], max_buckets: usize) -> Vec<Frame5s> {
    let n = frames.len();
    if n == 0 || max_buckets == 0 {
        return Vec::new();
    }
    if n <= max_buckets {
        return frames.iter().map(|f| (*f).clone()).collect();
    }
    let mut out = Vec::with_capacity(max_buckets);
    for b in 0..max_buckets {
        let lo = b * n / max_buckets;
        let hi = ((b + 1) * n / max_buckets).max(lo + 1).min(n);
        let slice = &frames[lo..hi];
        let mut best = slice[0];
        let mut cpu_x10 = 0u16;
        let mut mem_x10 = 0u16;
        let mut gpu_x10 = 0u16;
        let mut disk_active_x10 = 0u16;
        let mut disk_kbs = 0u32;
        let mut net_kbs = 0u32;
        for &f in slice {
            cpu_x10 = cpu_x10.max(f.cpu_x10);
            mem_x10 = mem_x10.max(f.mem_x10);
            gpu_x10 = gpu_x10.max(f.gpu_x10);
            disk_active_x10 = disk_active_x10.max(f.disk_active_x10);
            disk_kbs = disk_kbs.max(f.disk_kbs);
            net_kbs = net_kbs.max(f.net_kbs);
            if f.cpu_x10 >= best.cpu_x10 {
                best = f;
            }
        }
        out.push(Frame5s {
            ts: best.ts,
            cpu_x10,
            mem_x10,
            gpu_x10,
            disk_active_x10,
            disk_kbs,
            net_kbs,
            top_cpu_x10: best.top_cpu_x10,
            top_name: best.top_name.clone(),
        });
    }
    out
}

pub fn peak_cpu_frame<'a>(frames: &'a [Frame5s]) -> Option<&'a Frame5s> {
    frames.iter().max_by_key(|f| f.cpu_x10)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame5s {
    pub ts: u64,
    pub cpu_x10: u16,
    pub mem_x10: u16,
    pub gpu_x10: u16,
    pub disk_active_x10: u16,
    pub disk_kbs: u32,
    pub net_kbs: u32,
    pub top_cpu_x10: u16,
    pub top_name: String,
}

impl Frame5s {
    pub fn cpu_pct(&self) -> f32 {
        self.cpu_x10 as f32 / 10.0
    }
    pub fn mem_pct(&self) -> f32 {
        self.mem_x10 as f32 / 10.0
    }
    pub fn gpu_pct(&self) -> f32 {
        self.gpu_x10 as f32 / 10.0
    }
    pub fn disk_active_pct(&self) -> f32 {
        self.disk_active_x10 as f32 / 10.0
    }

    fn encode(&self) -> [u8; REC_LEN] {
        let mut buf = [0u8; REC_LEN];
        buf[0..8].copy_from_slice(&self.ts.to_le_bytes());
        buf[8..10].copy_from_slice(&self.cpu_x10.to_le_bytes());
        buf[10..12].copy_from_slice(&self.mem_x10.to_le_bytes());
        buf[12..14].copy_from_slice(&self.gpu_x10.to_le_bytes());
        buf[14..16].copy_from_slice(&self.disk_active_x10.to_le_bytes());
        buf[16..20].copy_from_slice(&self.disk_kbs.to_le_bytes());
        buf[20..24].copy_from_slice(&self.net_kbs.to_le_bytes());
        buf[24..26].copy_from_slice(&self.top_cpu_x10.to_le_bytes());
        let mut cut = self.top_name.len().min(NAME_MAX);
        while cut > 0 && !self.top_name.is_char_boundary(cut) {
            cut -= 1;
        }
        buf[26] = cut as u8;
        buf[27..27 + cut].copy_from_slice(&self.top_name.as_bytes()[..cut]);
        buf
    }

    fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < REC_LEN {
            return None;
        }
        let nlen = (buf[26] as usize).min(NAME_MAX);
        let top_name = String::from_utf8_lossy(&buf[27..27 + nlen]).into_owned();
        Some(Self {
            ts: u64::from_le_bytes(buf[0..8].try_into().ok()?),
            cpu_x10: u16::from_le_bytes(buf[8..10].try_into().ok()?),
            mem_x10: u16::from_le_bytes(buf[10..12].try_into().ok()?),
            gpu_x10: u16::from_le_bytes(buf[12..14].try_into().ok()?),
            disk_active_x10: u16::from_le_bytes(buf[14..16].try_into().ok()?),
            disk_kbs: u32::from_le_bytes(buf[16..20].try_into().ok()?),
            net_kbs: u32::from_le_bytes(buf[20..24].try_into().ok()?),
            top_cpu_x10: u16::from_le_bytes(buf[24..26].try_into().ok()?),
            top_name,
        })
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn fmt_local_hms(ts: u64) -> String {
    use winapi::{
        shared::minwindef::FILETIME,
        um::{
            fileapi::FileTimeToLocalFileTime,
            minwinbase::SYSTEMTIME,
            timezoneapi::FileTimeToSystemTime,
        },
    };
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    let ticks = EPOCH_DIFF_100NS.saturating_add(ts.saturating_mul(10_000_000));
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local_ft: FILETIME = unsafe { std::mem::zeroed() };
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        if FileTimeToLocalFileTime(&ft, &mut local_ft) != 0 && FileTimeToSystemTime(&local_ft, &mut st) != 0 {
            return format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond);
        }
    }
    let s = ts % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

pub fn bin_path() -> PathBuf {
    crate::store::dir().join("history-5s.bin")
}

fn header_bytes() -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    h[0..4].copy_from_slice(MAGIC);
    h[4..6].copy_from_slice(&VERSION.to_le_bytes());
    h
}

fn header_valid(h: &[u8]) -> bool {
    h.len() >= HEADER_LEN && &h[0..4] == MAGIC && u16::from_le_bytes([h[4], h[5]]) == VERSION
}

pub fn load_frames(path: &Path, max: usize) -> VecDeque<Frame5s> {
    let Ok(mut f) = File::open(path) else {
        return VecDeque::new();
    };
    let Ok(meta) = f.metadata() else {
        return VecDeque::new();
    };
    let len = meta.len() as usize;
    if len < HEADER_LEN {
        return VecDeque::new();
    }
    let mut hdr = [0u8; HEADER_LEN];
    if f.read_exact(&mut hdr).is_err() || !header_valid(&hdr) {
        return VecDeque::new();
    }
    let total = (len - HEADER_LEN) / REC_LEN;
    let skip = total.saturating_sub(max);
    if skip > 0 && f.seek(SeekFrom::Start((HEADER_LEN + skip * REC_LEN) as u64)).is_err() {
        return VecDeque::new();
    }
    let count = total - skip;
    let mut raw = vec![0u8; count * REC_LEN];
    if f.read_exact(&mut raw).is_err() {
        return VecDeque::new();
    }
    let mut out = VecDeque::with_capacity(count);
    for chunk in raw.chunks_exact(REC_LEN) {
        if let Some(fr) = Frame5s::decode(chunk) {
            out.push_back(fr);
        }
    }
    out
}

pub fn append_frame(path: &Path, frame: &Frame5s, max: usize) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let rec = frame.encode();
    let existing = fs::metadata(path).ok().map(|m| m.len() as usize);
    let can_append = if let Some(len) = existing
        && len >= HEADER_LEN
        && (len - HEADER_LEN) % REC_LEN == 0
    {
        let count = (len - HEADER_LEN) / REC_LEN;
        if count < max + TRIM_SLACK {
            File::open(path).ok().is_some_and(|mut f| {
                let mut hdr = [0u8; HEADER_LEN];
                f.read_exact(&mut hdr).is_ok() && header_valid(&hdr)
            })
        } else {
            false
        }
    } else {
        false
    };

    if can_append
        && let Ok(mut f) = OpenOptions::new().append(true).open(path)
        && f.write_all(&rec).is_ok()
    {
        return;
    }

    let mut frames = if max > 1 { load_frames(path, max - 1) } else { VecDeque::new() };
    frames.push_back(frame.clone());
    while frames.len() > max {
        frames.pop_front();
    }
    let Ok(mut f) = OpenOptions::new().create(true).write(true).truncate(true).open(path) else {
        return;
    };
    let _ = f.write_all(&header_bytes());
    for fr in &frames {
        let _ = f.write_all(&fr.encode());
    }
}

#[derive(Default)]
pub struct Acc5s {
    n: u32,
    cpu: f32,
    mem: f32,
    gpu: f32,
    disk_active: f32,
    disk_kbs: f32,
    net_kbs: f32,
}

impl Acc5s {
    #[allow(clippy::too_many_arguments)]
    pub fn push_sample(
        &mut self,
        ts: u64,
        step: u32,
        cpu: f32,
        mem: f32,
        gpu: f32,
        disk_active: f32,
        disk_kbs: f32,
        net_kbs: f32,
        top_name: &str,
        top_cpu: f32,
    ) -> Option<Frame5s> {
        let s = step.max(1);
        let w = s as f32;
        self.n += s;
        self.cpu += cpu * w;
        self.mem += mem * w;
        self.gpu += gpu * w;
        self.disk_active += disk_active * w;
        self.disk_kbs += disk_kbs * w;
        self.net_kbs += net_kbs * w;
        if self.n < 5 {
            return None;
        }
        let n = self.n as f32;
        let to_x10 = |v: f32| (v * 10.0).round().clamp(0.0, 1000.0) as u16;
        let frame = Frame5s {
            ts,
            cpu_x10: to_x10(self.cpu / n),
            mem_x10: to_x10(self.mem / n),
            gpu_x10: to_x10(self.gpu / n),
            disk_active_x10: to_x10(self.disk_active / n),
            disk_kbs: (self.disk_kbs / n).max(0.0).round() as u32,
            net_kbs: (self.net_kbs / n).max(0.0).round() as u32,
            top_cpu_x10: (top_cpu * 10.0).round().clamp(0.0, 65535.0) as u16,
            top_name: top_name.to_string(),
        };
        *self = Self::default();
        Some(frame)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WatchPoint {
    pub ts: u64,
    pub cpu: f32,
    pub mem_mb: f32,
    pub disk_kbs: f32,
    pub net_kbs: f32,
    pub handles: u32,
    pub threads: u32,
    pub pids: u16,
}

pub struct ProcessWatch {
    pub target_key: String,
    pub display_name: String,
    pub exe_key: Option<String>,
    pub started_ts: u64,
    pub points: VecDeque<WatchPoint>,
}

impl ProcessWatch {
    pub fn new(name: &str, exe: Option<&str>) -> Self {
        let exe_key = exe.map(|s| s.to_lowercase()).filter(|s| !s.is_empty());
        let name_key = name.to_lowercase();
        let target_key = exe_key.clone().unwrap_or(name_key);
        Self {
            target_key,
            display_name: name.to_string(),
            exe_key,
            started_ts: unix_now(),
            points: VecDeque::new(),
        }
    }

    pub fn record(&mut self, ts: u64, procs: &[crate::data::Proc]) {
        let mut cpu = 0.0f32;
        let mut mem = 0u64;
        let mut disk = 0.0f64;
        let mut net = 0.0f64;
        let mut handles = 0u32;
        let mut threads = 0u32;
        let mut count = 0u16;

        for p in procs {
            let matches = match &self.exe_key {
                Some(ek) => p.exe.as_ref().is_some_and(|pe| pe.eq_ignore_ascii_case(ek)),
                None => p.name.eq_ignore_ascii_case(&self.target_key),
            };
            if matches {
                cpu += p.cpu;
                mem = mem.saturating_add(p.mem);
                disk += p.disk;
                net += p.net;
                handles = handles.saturating_add(p.handles);
                threads = threads.saturating_add(p.threads);
                count = count.saturating_add(1);
            }
        }

        if self.points.len() >= MAX_WATCH_POINTS {
            self.points.pop_front();
        }
        self.points.push_back(WatchPoint {
            ts,
            cpu,
            mem_mb: mem as f32 / 1_048_576.0,
            disk_kbs: (disk / 1024.0) as f32,
            net_kbs: (net / 1024.0) as f32,
            handles,
            threads,
            pids: count,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_proc(pid: u32, name: &str, exe: Option<&str>, cpu: f32, mem: u64, handles: u32, threads: u32) -> crate::data::Proc {
        crate::data::Proc {
            pid,
            ppid: 1,
            birth_ticks: 100,
            name: name.to_string(),
            exe: exe.map(str::to_string),
            cpu,
            avg: cpu,
            mem,
            commit: mem,
            disk: 4096.0,
            net: 2048.0,
            gpu: 0.0,
            handles,
            threads,
            reasons: vec![],
            title: None,
            user: "user".into(),
        }
    }

    #[test]
    fn binary_frames_roundtrip_and_trim() {
        let dir = std::env::temp_dir().join(format!("wr_hist_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("history-5s.bin");

        for i in 0..300u64 {
            let fr = Frame5s {
                ts: 1_700_000_000 + i * 5,
                cpu_x10: ((i * 3) % 1000) as u16,
                mem_x10: 550,
                gpu_x10: 120,
                disk_active_x10: 45,
                disk_kbs: i as u32 * 10,
                net_kbs: i as u32 * 5,
                top_cpu_x10: 150,
                top_name: format!("app_{i}_中文.exe"),
            };
            append_frame(&path, &fr, 10);
        }

        let got = load_frames(&path, 10);
        assert_eq!(got.len(), 10);
        assert_eq!(got.front().unwrap().ts, 1_700_000_000 + 290 * 5);
        assert_eq!(got.back().unwrap().ts, 1_700_000_000 + 299 * 5);
        assert_eq!(got.back().unwrap().top_name, "app_299_中文.exe");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn process_watch_aggregates_and_tracks_across_restart() {
        let mut w = ProcessWatch::new("worker.exe", Some(r"C:\App\Worker.exe"));
        w.record(
            10,
            &[
                dummy_proc(101, "worker.exe", Some(r"C:\App\worker.exe"), 12.5, 50 << 20, 120, 4),
                dummy_proc(102, "worker.exe", Some(r"c:\app\WORKER.exe"), 7.5, 30 << 20, 80, 2),
                dummy_proc(200, "other.exe", Some(r"C:\Other\other.exe"), 50.0, 100 << 20, 999, 10),
            ],
        );
        // Temporarily exited -> zeroes recorded without losing history
        w.record(11, &[dummy_proc(200, "other.exe", Some(r"C:\Other\other.exe"), 20.0, 100 << 20, 500, 8)]);
        // Restarted under new PID 555 -> automatically picked up again
        w.record(12, &[dummy_proc(555, "worker.exe", Some(r"C:\App\worker.exe"), 9.0, 40 << 20, 60, 3)]);

        assert_eq!(w.points.len(), 3);
        assert_eq!(w.points[0].pids, 2);
        assert!((w.points[0].cpu - 20.0).abs() < 0.01);
        assert!((w.points[0].mem_mb - 80.0).abs() < 0.01);
        assert_eq!(w.points[0].handles, 200);
        assert_eq!(w.points[0].threads, 6);

        assert_eq!(w.points[1].pids, 0);
        assert_eq!(w.points[1].handles, 0);

        assert_eq!(w.points[2].pids, 1);
        assert!((w.points[2].cpu - 9.0).abs() < 0.01);
    }

    #[test]
    fn downsample_preserves_peaks() {
        let frames: Vec<Frame5s> = (0..100u64)
            .map(|i| Frame5s {
                ts: 1000 + i * 5,
                cpu_x10: if i == 47 { 945 } else { (i % 50) as u16 * 10 },
                mem_x10: 500,
                gpu_x10: 100,
                disk_active_x10: 20,
                disk_kbs: 10,
                net_kbs: 5,
                top_cpu_x10: if i == 47 { 780 } else { 50 },
                top_name: if i == 47 { "spike.exe".into() } else { "idle.exe".into() },
            })
            .collect();
        let refs: Vec<&Frame5s> = frames.iter().collect();
        let down = downsample_frames(&refs, 20);
        assert_eq!(down.len(), 20);
        let peak = peak_cpu_frame(&down).unwrap();
        assert_eq!(peak.cpu_x10, 945);
        assert_eq!(peak.top_name, "spike.exe");
    }
}
