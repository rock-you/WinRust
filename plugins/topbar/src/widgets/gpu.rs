//! topbar: widgets: GPU utilization and dedicated VRAM usage via PDH and DXGI, sampled off the bar's thread.
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock, atomic::AtomicBool};

use crate::wide;

/// Adapter memory capacities reported by DXGI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AdapterMem {
    luid: (u32, i32),
    dedicated: u64,
    shared: u64,
}

/// Threshold separating real dedicated VRAM from dummy iGPU carve-outs (e.g. 128 MiB on Intel UHD).
const REAL_VRAM_MIN: u64 = 256 * 1024 * 1024;

/// Hand back `last`'s cached value while a worker runs `sample` to refresh it; `busy` keeps the refreshes from
/// overlapping. The same shape as the network widget's `net_octets`: a slow system read stays off the caller's thread.
fn cached_sample(last: &'static Mutex<Option<u32>>, busy: &'static AtomicBool, sample: impl Fn() -> u32 + Send + 'static) -> u32 {
    crate::shared::spawn_one(busy, move || {
        let v = sample();
        *last.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
    });
    last.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or(0)
}

/// Read all formatted double instances from a wildcard PDH counter.
unsafe fn pdh_array(counter: usize) -> Vec<(String, f64)> {
    use windows_sys::Win32::System::Performance::*;
    let (mut size, mut count) = (0u32, 0u32);
    if unsafe { PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_DOUBLE, &mut size, &mut count, null_mut()) } != PDH_MORE_DATA || size == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u64; size as usize / 8 + 8]; // u64: the alignment the items need
    let buf_bytes = buf.len() * std::mem::size_of::<u64>();
    let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
    if unsafe { PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_DOUBLE, &mut size, &mut count, items) } != 0 {
        return Vec::new();
    }
    let max_items = buf_bytes / std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    let buf_start = buf.as_ptr() as usize;
    let buf_end = buf_start + buf_bytes;
    (0..(count as usize).min(max_items)).filter_map(|i| unsafe {
        let it = &*items.add(i);
        if it.szName.is_null() || (it.FmtValue.CStatus != 0 && it.FmtValue.CStatus != 1) {
            return None;
        }
        let name_addr = it.szName as usize;
        if name_addr < buf_start || name_addr >= buf_end {
            return None;
        }
        let max_u16 = (buf_end - name_addr) / 2;
        let n = (0..max_u16).take_while(|&n| *it.szName.add(n) != 0).count();
        Some((String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n)), it.FmtValue.Anonymous.doubleValue))
    }).collect()
}

/// Busy percent of the graphics card as Task Manager counts it: the processes of one engine add up, the busiest engine wins.
fn gpu_sample() -> u32 {
    use windows_sys::Win32::System::Performance::*;
    static QUERY: OnceLock<Option<(usize, usize)>> = OnceLock::new();
    let &Some((query, counter)) = QUERY.get_or_init(|| unsafe {
        let (mut q, mut c) = (null_mut(), null_mut());
        let path = wide(r"\GPU Engine(*)\Utilization Percentage");
        if PdhOpenQueryW(null(), 0, &mut q) != 0 {
            return None;
        }
        if PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) != 0 {
            PdhCloseQuery(q);
            return None;
        }
        Some((q as usize, c as usize))
    }) else { return 0 };
    unsafe {
        if PdhCollectQueryData(query as _) != 0 {
            return 0;
        }
        busiest_engine(pdh_array(counter).into_iter())
    }
}

/// The GPU percent as the bar shows it: `gpu_sample` runs on a worker, this hands back the last answer. PDH costs
/// about a millisecond and grows with the number of GPU processes, so the bar's thread must not pay it every second.
pub(super) fn gpu_load() -> u32 {
    static LAST: Mutex<Option<u32>> = Mutex::new(None);
    static BUSY: AtomicBool = AtomicBool::new(false);
    cached_sample(&LAST, &BUSY, gpu_sample)
}

/// Hardware graphics adapters with their LUIDs and DXGI memory capacities.
fn dxgi_adapters() -> Vec<AdapterMem> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_REMOTE, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
    let skip_flags = DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 | DXGI_ADAPTER_FLAG_REMOTE.0 as u32;
    let mut out = Vec::new();
    for i in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else { break };
        let Ok(d) = (unsafe { adapter.GetDesc1() }) else { continue };
        if d.Flags & skip_flags != 0 {
            continue;
        }
        let luid = (d.AdapterLuid.LowPart, d.AdapterLuid.HighPart);
        if out.iter().any(|a: &AdapterMem| a.luid == luid) {
            continue;
        }
        out.push(AdapterMem {
            luid,
            dedicated: d.DedicatedVideoMemory as u64,
            shared: d.SharedSystemMemory as u64,
        });
    }
    out
}

/// Cached DXGI adapter capacities so per-second sampling does not re-create a DXGI factory or wake idle Optimus dGPUs.
fn cached_adapters() -> Vec<AdapterMem> {
    static CACHE: Mutex<Vec<AdapterMem>> = Mutex::new(Vec::new());
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_empty() {
        *guard = dxgi_adapters();
    }
    guard.clone()
}

/// Percent of GPU memory in use, matching DXGI adapter capacities against PDH adapter memory usage by LUID.
fn vram_sample() -> u32 {
    use windows_sys::Win32::System::Performance::*;
    static QUERY: OnceLock<Option<(usize, usize, Option<usize>)>> = OnceLock::new();
    let &Some((query, ded_c, shr_c)) = QUERY.get_or_init(|| unsafe {
        let (mut q, mut ded, mut shr) = (null_mut(), null_mut(), null_mut());
        let ded_path = wide(r"\GPU Adapter Memory(*)\Dedicated Usage");
        let shr_path = wide(r"\GPU Adapter Memory(*)\Shared Usage");
        if PdhOpenQueryW(null(), 0, &mut q) != 0 {
            return None;
        }
        if PdhAddEnglishCounterW(q, ded_path.as_ptr(), 0, &mut ded) != 0 {
            PdhCloseQuery(q);
            return None;
        }
        let shr_opt = (PdhAddEnglishCounterW(q, shr_path.as_ptr(), 0, &mut shr) == 0).then_some(shr as usize);
        Some((q as usize, ded as usize, shr_opt))
    }) else { return 0 };
    let adapters = cached_adapters();
    if adapters.is_empty() {
        return 0;
    }
    unsafe {
        if PdhCollectQueryData(query as _) != 0 {
            return 0;
        }
        let ded = luid_bytes(pdh_array(ded_c));
        let shr = match shr_c {
            Some(c) if primary_vram_min(&adapters).is_none() => luid_bytes(pdh_array(c)),
            _ => HashMap::new(),
        };
        vram_percent(&adapters, &ded, &shr)
    }
}

/// The GPU memory percent as the bar shows it, sampled asynchronously off the UI thread.
pub(super) fn vram_load() -> u32 {
    static LAST: Mutex<Option<u32>> = Mutex::new(None);
    static BUSY: AtomicBool = AtomicBool::new(false);
    cached_sample(&LAST, &BUSY, vram_sample)
}

/// Instances are "pid_1_luid_A_B_phys_0_eng_3_engtype_3D": one engine is everything after the process id.
fn busiest_engine(items: impl Iterator<Item = (String, f64)>) -> u32 {
    let mut sum = HashMap::new();
    for (name, v) in items {
        let engine = name.find("luid_").map_or(name.as_str(), |i| &name[i..]).to_string();
        *sum.entry(engine).or_insert(0.0) += v;
    }
    sum.into_values().fold(0.0, f64::max).clamp(0.0, 100.0).round() as u32
}

/// Parse adapter LUID from a PDH instance name like `luid_0x00000000_0x0000E4F8_phys_0` -> `(low, high)`.
fn parse_luid(name: &str) -> Option<(u32, i32)> {
    let rest = name.split("luid_").nth(1)?;
    let mut it = rest.split('_');
    fn strip_hex(s: &str) -> Option<&str> { s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) }
    let high = u32::from_str_radix(strip_hex(it.next()?)?, 16).ok()?;
    let low = u32::from_str_radix(strip_hex(it.next()?)?, 16).ok()?;
    Some((low, high as i32))
}

/// Sum PDH byte readings per adapter LUID, ignoring non-finite or negative values.
fn luid_bytes(items: impl IntoIterator<Item = (String, f64)>) -> HashMap<(u32, i32), u64> {
    let mut out = HashMap::new();
    for (name, v) in items {
        if !v.is_finite() || v <= 0.0 {
            continue;
        }
        if let Some(luid) = parse_luid(&name) {
            let entry = out.entry(luid).or_insert(0u64);
            *entry = entry.saturating_add(v.round() as u64);
        }
    }
    out
}

fn pct(used: u64, total: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    ((used as u128 * 100 + total as u128 / 2) / total as u128).min(100) as u32
}

/// Minimum dedicated VRAM to count as a primary GPU; `None` on pure iGPU systems so shared GPU memory is used instead.
fn primary_vram_min(adapters: &[AdapterMem]) -> Option<u64> {
    let max_ded = adapters.iter().map(|a| a.dedicated).max().unwrap_or(0);
    (max_ded >= REAL_VRAM_MIN).then_some(max_ded / 2)
}

/// Highest VRAM utilization percent across primary dedicated-VRAM adapters, falling back to shared GPU memory on pure iGPUs.
fn vram_percent(adapters: &[AdapterMem], ded: &HashMap<(u32, i32), u64>, shr: &HashMap<(u32, i32), u64>) -> u32 {
    if let Some(min_ded) = primary_vram_min(adapters) {
        return adapters
            .iter()
            .filter(|a| a.dedicated >= min_ded)
            .map(|a| pct(ded.get(&a.luid).copied().unwrap_or(0), a.dedicated))
            .max()
            .unwrap_or(0);
    }
    adapters
        .iter()
        .filter(|a| a.shared > 0)
        .map(|a| pct(shr.get(&a.luid).copied().unwrap_or(0), a.shared))
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;

    #[test]
    fn processes_of_one_engine_add_up() {
        let v = [("pid_1_luid_A_eng_0_engtype_3D", 20.0), ("pid_2_luid_A_eng_0_engtype_3D", 30.0), ("pid_1_luid_A_eng_1_engtype_Copy", 40.0)];
        assert_eq!(busiest_engine(v.iter().map(|&(n, x)| (n.to_string(), x))), 50);
    }

    #[test]
    fn a_slow_read_is_handed_back_from_the_cache_while_a_worker_fills_it() {
        static LAST: Mutex<Option<u32>> = Mutex::new(None);
        static BUSY: AtomicBool = AtomicBool::new(false);
        *LAST.lock().unwrap() = Some(7); // as if an earlier sample had landed
        let start = std::time::Instant::now();
        let v = cached_sample(&LAST, &BUSY, || { std::thread::sleep(std::time::Duration::from_millis(60)); 9 });
        assert_eq!(v, 7, "the cached answer, not the slow sample");
        assert!(start.elapsed() < std::time::Duration::from_millis(60), "the read did not wait for the slow sampler");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while *LAST.lock().unwrap() != Some(9) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(*LAST.lock().unwrap(), Some(9), "the worker landed the slow sample in the background");
    }

    #[test]
    fn parse_luid_handles_pdh_adapter_memory_names() {
        assert_eq!(parse_luid("luid_0x00000000_0x0000E4F8_phys_0"), Some((0xE4F8, 0)));
        assert_eq!(parse_luid("luid_0X00000001_0X0001A2B3_phys_0"), Some((0x1A2B3, 1)));
        assert_eq!(parse_luid("garbage"), None);
    }

    #[test]
    fn hybrid_laptop_uses_discrete_vram_over_igpu_carveout() {
        let igpu = AdapterMem { luid: (0x1111, 0), dedicated: 512 * MIB, shared: 16 * GIB };
        let dgpu = AdapterMem { luid: (0x2222, 0), dedicated: 8 * GIB, shared: 16 * GIB };
        let ded = luid_bytes([
            ("luid_0x00000000_0x00001111_phys_0".into(), (480 * MIB) as f64),
            ("luid_0x00000000_0x00002222_phys_0".into(), (3 * GIB) as f64),
        ]);
        assert!(primary_vram_min(&[igpu, dgpu]).is_some());
        assert_eq!(vram_percent(&[igpu, dgpu], &ded, &HashMap::new()), 38); // 3 / 8 GiB = 37.5% -> 38%
    }

    #[test]
    fn igpu_only_falls_back_to_shared_even_with_small_dedicated_usage() {
        let igpu = AdapterMem { luid: (0x1111, 0), dedicated: 128 * MIB, shared: 8 * GIB };
        let ded = luid_bytes([("luid_0x00000000_0x00001111_phys_0".into(), (120 * MIB) as f64)]);
        let shr = luid_bytes([("luid_0x00000000_0x00001111_phys_0".into(), (2 * GIB) as f64)]);
        assert!(primary_vram_min(&[igpu]).is_none());
        assert_eq!(vram_percent(&[igpu], &ded, &shr), 25);
    }

    #[test]
    fn vram_percent_clamps_and_handles_empty_or_non_finite() {
        let dgpu = AdapterMem { luid: (0x2222, 0), dedicated: 4 * GIB, shared: 8 * GIB };
        let ded = luid_bytes([
            ("luid_0x00000000_0x00002222_phys_0".into(), (6 * GIB) as f64),
            ("luid_0x00000000_0x00002222_phys_0".into(), f64::NAN),
            ("luid_0x00000000_0x00002222_phys_0".into(), -50.0),
        ]);
        assert_eq!(vram_percent(&[dgpu], &ded, &HashMap::new()), 100);
        assert_eq!(vram_percent(&[], &ded, &HashMap::new()), 0);
    }
}
