//! Видеоадаптеры независимо от производителя: список через DXGI, температура через D3DKMT (так же, как у диспетчера Windows),
//! версия DirectX через D3D12 и физическое расположение через SetupAPI.
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use winapi::um::libloaderapi::{FreeLibrary, GetProcAddress, LoadLibraryExW};

#[allow(dead_code)]
pub mod filter;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adapter {
    pub name: String,
    pub vendor: u32,
    pub luid: (u32, i32), // (младшая часть, старшая часть)
    pub dedicated: u64,   // байт
    pub shared: u64,
    pub dx: String,       // «DirectX 12 (FL 12.1)»
    pub location: String, // «PCI-шина 1, устройство 0, функция 0»
    pub hybrid_discrete: bool,
    pub npu: bool,
    pub software: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NpuAdapter {
    pub name: String,
    pub luid: (u32, i32),
    pub dedicated: u64,
    pub shared: u64,
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const IID_IDXGIFACTORY1: Guid = Guid(0x770aae78, 0xf26f, 0x4dba, [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87]);
const IID_ID3D12DEVICE: Guid = Guid(0x189819f1, 0x1db6, 0x4b57, [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7]);

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory1(riid: *const Guid, out: *mut *mut c_void) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn D3DKMTOpenAdapterFromLuid(p: *mut OpenFromLuid) -> i32;
    fn D3DKMTQueryAdapterInfo(p: *mut QueryInfo) -> i32;
    fn D3DKMTCloseAdapter(p: *mut u32) -> i32;
}

#[repr(C)]
struct OpenFromLuid {
    low: u32,
    high: i32,
    handle: u32,
}

#[repr(C)]
struct QueryInfo {
    handle: u32,
    ty: u32,
    data: *mut c_void,
    size: u32,
}

/// Вызов метода COM-объекта по номеру в таблице виртуальных методов.
unsafe fn vtbl<T: Copy>(obj: *mut c_void, idx: usize) -> T {
    unsafe {
        let table = *(obj as *const *const usize);
        std::mem::transmute_copy(&*table.add(idx))
    }
}

unsafe fn release(obj: *mut c_void) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = vtbl(obj, 2);
        f(obj);
    }
}

/// Наивысший поддерживаемый уровень возможностей Direct3D для адаптера.
fn directx_level(adapter: *mut c_void) -> String {
    unsafe {
        let lib = LoadLibraryExW(wide("d3d12.dll").as_ptr(), null_mut(), 0x800 /* System32 only */);
        if lib.is_null() {
            return "DirectX 11".into();
        }
        let f = GetProcAddress(lib, c"D3D12CreateDevice".as_ptr());
        if f.is_null() {
            FreeLibrary(lib);
            return "DirectX 11".into();
        }
        let create: unsafe extern "system" fn(*mut c_void, i32, *const Guid, *mut *mut c_void) -> i32 = std::mem::transmute(f);
        let mut level = String::from("DirectX 11");
        for (fl, name) in [(0xC200, "12_2"), (0xC100, "12_1"), (0xC000, "12_0"), (0xB100, "11_1"), (0xB000, "11_0")] {
            // ppDevice = NULL: функция только проверяет, можно ли создать устройство (0 или 1 — можно)
            let hr = create(adapter, fl, &IID_ID3D12DEVICE, null_mut());
            if hr == 0 || hr == 1 {
                level = format!("DirectX {} (FL {name})", if fl >= 0xC000 { "12" } else { "11" });
                break;
            }
        }
        FreeLibrary(lib);
        level
    }
}

/// Определяет, является ли адаптер гибридной дискретной графикой (или с Runtime Power Management), чтобы не будить её в D3.
pub fn is_hybrid_adapter(luid: (u32, i32)) -> bool {
    unsafe {
        let mut open = OpenFromLuid { low: luid.0, high: luid.1, handle: 0 };
        if D3DKMTOpenAdapterFromLuid(&mut open) != 0 {
            return false;
        }
        let mut val = 0u32;
        let mut q = QueryInfo {
            handle: open.handle,
            ty: 15, // KMTQAITYPE_ADAPTERTYPE
            data: &mut val as *mut u32 as *mut c_void,
            size: 4,
        };
        let ok = D3DKMTQueryAdapterInfo(&mut q) == 0;
        let mut h = open.handle;
        D3DKMTCloseAdapter(&mut h);
        // Bit 4 = HybridDiscrete, Bit 13 = RuntimePowerManagement
        ok && (val & ((1 << 4) | (1 << 13))) != 0
    }
}

/// Проверяет по SetupAPI (`SPDRP_DEVICE_POWER_DATA`), находится ли видеоадаптер в активном состоянии D0.
pub fn adapter_in_d0(name: &str) -> bool {
    use winapi::shared::guiddef::GUID;
    use winapi::um::setupapi::*;
    let class = GUID { Data1: 0x4d36e968, Data2: 0xe325, Data3: 0x11ce, Data4: [0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18] };
    unsafe {
        let set = SetupDiGetClassDevsW(&class, null(), null_mut(), DIGCF_PRESENT);
        if set as isize == -1 {
            return true;
        }
        let mut i = 0u32;
        let mut in_d0 = true;
        loop {
            let mut dev: SP_DEVINFO_DATA = std::mem::zeroed();
            dev.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(set, i, &mut dev) == 0 {
                break;
            }
            i += 1;
            let mut desc = [0u8; 512];
            let (mut ty, mut need) = (0u32, 0u32);
            if SetupDiGetDeviceRegistryPropertyW(set, &mut dev, 0 /* SPDRP_DEVICEDESC */, &mut ty, desc.as_mut_ptr(), desc.len() as u32, &mut need) != 0 {
                let w: Vec<u16> = desc.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                if String::from_utf16_lossy(&w).eq_ignore_ascii_case(name) {
                    let mut pdata = [0u8; 64];
                    if SetupDiGetDeviceRegistryPropertyW(set, &mut dev, 0x1E /* SPDRP_DEVICE_POWER_DATA */, &mut ty, pdata.as_mut_ptr(), pdata.len() as u32, &mut need) != 0
                        && need >= 8
                    {
                        let state = u32::from_le_bytes([pdata[4], pdata[5], pdata[6], pdata[7]]);
                        in_d0 = state == 1; // PowerDeviceD0 == 1
                    }
                    break;
                }
            }
        }
        SetupDiDestroyDeviceInfoList(set);
        in_d0
    }
}

/// Перечисляет аппаратные NPU-ускорители через `dxcore.dll` (`DXCORE_HARDWARE_TYPE_ATTRIBUTE_NPU`).
pub fn npus() -> Vec<NpuAdapter> {
    const DXCORE_NPU_ATTR: Guid = Guid(0xd46140c4, 0xadd7, 0x451b, [0x9e, 0x56, 0x06, 0xfe, 0x8c, 0x3b, 0x58, 0xed]);
    const IID_FACTORY: Guid = Guid(0x78ee5945, 0xc36e, 0x4b13, [0xa6, 0x69, 0x00, 0x5d, 0xd1, 0x1c, 0x0f, 0x06]);
    const IID_LIST: Guid = Guid(0x526c7776, 0x40e9, 0x459b, [0xb7, 0x11, 0xf3, 0x2a, 0xd7, 0x6d, 0xfc, 0x28]);
    const IID_ADAPTER: Guid = Guid(0xf0db4c7f, 0xfe5a, 0x42a2, [0xbd, 0x62, 0xf2, 0xa6, 0xcf, 0x6f, 0xc8, 0x3e]);
    const PROP_LUID: u32 = 0;
    const PROP_DRIVER_DESC: u32 = 2;
    const PROP_DEDICATED_MEM: u32 = 7;
    const PROP_SHARED_MEM: u32 = 9;
    const PROP_IS_HARDWARE: u32 = 11;

    use winapi::um::libloaderapi::{FreeLibrary, GetProcAddress, LoadLibraryExW};
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
    struct LibGuard(winapi::shared::minwindef::HMODULE);
    impl Drop for LibGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { FreeLibrary(self.0) };
            }
        }
    }

    let mut out = Vec::new();
    unsafe {
        let dx = wide("dxcore.dll");
        let _lib = LibGuard(LoadLibraryExW(dx.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32));
        if _lib.0.is_null() {
            return out;
        }
        let sym = GetProcAddress(_lib.0, c"DXCoreCreateAdapterFactory".as_ptr());
        if sym.is_null() {
            return out;
        }
        let create_factory: unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32 = std::mem::transmute(sym);
        let mut factory: *mut c_void = null_mut();
        if create_factory(&IID_FACTORY, &mut factory) < 0 || factory.is_null() {
            return out;
        }
        let create_list: unsafe extern "system" fn(*mut c_void, u32, *const Guid, *const Guid, *mut *mut c_void) -> i32 = vtbl(factory, 3);
        let mut list: *mut c_void = null_mut();
        if create_list(factory, 1, &DXCORE_NPU_ATTR, &IID_LIST, &mut list) >= 0 && !list.is_null() {
            let get_count: unsafe extern "system" fn(*mut c_void) -> u32 = vtbl(list, 4);
            let get_adapter: unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> i32 = vtbl(list, 3);
            let count = get_count(list);
            for i in 0..count {
                let mut ad: *mut c_void = null_mut();
                if get_adapter(list, i, &IID_ADAPTER, &mut ad) < 0 || ad.is_null() {
                    continue;
                }
                let is_sup: unsafe extern "system" fn(*mut c_void, u32) -> bool = vtbl(ad, 5);
                let get_prop: unsafe extern "system" fn(*mut c_void, u32, usize, *mut c_void) -> i32 = vtbl(ad, 6);
                let get_size: unsafe extern "system" fn(*mut c_void, u32, *mut usize) -> i32 = vtbl(ad, 7);

                let mut is_hw = 1u8;
                if is_sup(ad, PROP_IS_HARDWARE) {
                    let _ = get_prop(ad, PROP_IS_HARDWARE, 1, &mut is_hw as *mut u8 as *mut c_void);
                }
                if is_hw != 0 {
                    let mut luid = (0u32, 0i32);
                    if is_sup(ad, PROP_LUID) {
                        let mut raw_luid = [0u8; 8];
                        if get_prop(ad, PROP_LUID, 8, raw_luid.as_mut_ptr() as *mut c_void) >= 0 {
                            luid = (
                                u32::from_le_bytes(raw_luid[0..4].try_into().unwrap()),
                                i32::from_le_bytes(raw_luid[4..8].try_into().unwrap()),
                            );
                        }
                    }
                    let mut name = String::new();
                    if is_sup(ad, PROP_DRIVER_DESC) {
                        let mut sz = 0usize;
                        if get_size(ad, PROP_DRIVER_DESC, &mut sz) >= 0 && sz > 0 && sz < 4096 {
                            let mut buf = vec![0u8; sz];
                            if get_prop(ad, PROP_DRIVER_DESC, sz, buf.as_mut_ptr() as *mut c_void) >= 0 {
                                let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                                name = String::from_utf8_lossy(&buf[..end]).trim().to_string();
                            }
                        }
                    }
                    let mut dedicated = 0u64;
                    if is_sup(ad, PROP_DEDICATED_MEM) {
                        let _ = get_prop(ad, PROP_DEDICATED_MEM, 8, &mut dedicated as *mut u64 as *mut c_void);
                    }
                    let mut shared = 0u64;
                    if is_sup(ad, PROP_SHARED_MEM) {
                        let _ = get_prop(ad, PROP_SHARED_MEM, 8, &mut shared as *mut u64 as *mut c_void);
                    }
                    out.push(NpuAdapter {
                        name: if name.is_empty() { format!("NPU {}", out.len()) } else { name },
                        luid,
                        dedicated,
                        shared,
                    });
                }
                release(ad);
            }
            release(list);
        }
        release(factory);
    }
    out
}

/// Температура ядра GPU, °C — через D3DKMT_ADAPTER_PERFDATA (работает у NVIDIA, AMD и Intel, если драйвер её отдаёт).
pub fn temperature(luid: (u32, i32)) -> Option<f32> {
    unsafe {
        let mut open = OpenFromLuid { low: luid.0, high: luid.1, handle: 0 };
        if D3DKMTOpenAdapterFromLuid(&mut open) != 0 {
            return None;
        }
        // D3DKMT_ADAPTER_PERFDATA: PhysicalAdapterIndex(4)+выравн.(4), 5×u64, затем FanRPM, Power, Temperature (в 0,1 °C), PowerStateOverride
        let mut perf = [0u8; 64];
        let mut q = QueryInfo { handle: open.handle, ty: 62 /*KMTQAITYPE_ADAPTERPERFDATA*/, data: perf.as_mut_ptr() as *mut c_void, size: perf.len() as u32 };
        let ok = D3DKMTQueryAdapterInfo(&mut q) == 0;
        let mut h = open.handle;
        D3DKMTCloseAdapter(&mut h);
        if !ok {
            return None;
        }
        let t = u32::from_le_bytes([perf[56], perf[57], perf[58], perf[59]]);
        (t > 0 && t < 1500).then_some(t as f32 / 10.0)
    }
}

/// Расположение устройства по описанию: «PCI-шина N, устройство D, функция F» (имя, адрес, текст).
type Device = (String, (u32, u32, u32), String);

fn locations() -> Vec<Device> {
    devices(winapi::shared::guiddef::GUID { Data1: 0x4d36e968, Data2: 0xe325, Data3: 0x11ce, Data4: [0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18] })
}

/// The present devices of a setup class that have a bus address.
fn devices(class: winapi::shared::guiddef::GUID) -> Vec<Device> {
    use winapi::um::setupapi::*;
    let mut out = vec![];
    unsafe {
        let set = SetupDiGetClassDevsW(&class, null(), null_mut(), DIGCF_PRESENT);
        if set as isize == -1 {
            return out;
        }
        let mut i = 0;
        loop {
            let mut dev: SP_DEVINFO_DATA = std::mem::zeroed();
            dev.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(set, i, &mut dev) == 0 {
                break;
            }
            i += 1;
            let mut prop = |code: u32, buf: &mut [u8]| -> bool {
                let (mut ty, mut need) = (0u32, 0u32);
                SetupDiGetDeviceRegistryPropertyW(set, &mut dev, code, &mut ty, buf.as_mut_ptr(), buf.len() as u32, &mut need) != 0
            };
            let mut desc = [0u8; 512];
            let (mut bus, mut addr) = ([0u8; 4], [0u8; 4]);
            if prop(SPDRP_DEVICEDESC, &mut desc) && prop(SPDRP_BUSNUMBER, &mut bus) && prop(SPDRP_ADDRESS, &mut addr) {
                let w: Vec<u16> = desc.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                let (b, a) = (u32::from_le_bytes(bus), u32::from_le_bytes(addr));
                out.push((String::from_utf16_lossy(&w), (b, (a >> 16) & 0xFFFF, a & 0xFFFF), tf!("PCI-шина {b}, устройство {}, функция {}", "PCI bus {b}, device {}, function {}", ar: "ناقل PCI {b}، الجهاز {}، الوظيفة {}", ja: "PCI バス {b}、デバイス {}、機能 {}", pt: "Barramento PCI {b}, dispositivo {}, função {}", zh: "PCI 总线 {b}，设备 {}，功能 {}", es: "Bus PCI {b}, dispositivo {}, función {}", de: "PCI-Bus {b}, Gerät {}, Funktion {}", fr: "Bus PCI {b}, périphérique {}, fonction {}", tr: "PCI veri yolu {b}, aygıt {}, işlev {}", tw: "PCI 匯流排 {b}、裝置 {}、函式 {}", uk: "PCI-шина {b}, пристрій {}, функція {}", pl: "magistrala PCI {b}, urządzenie {}, funkcja {}", (a >> 16) & 0xFFFF, a & 0xFFFF)));
            }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// PCI-адрес (шина, устройство, функция) адаптера с данным LUID через D3DKMT: то же число, что SetupAPI даёт
/// для устройства.
fn adapter_address(luid: (u32, i32)) -> Option<(u32, u32, u32)> {
    #[repr(C)]
    struct Address { bus: u32, device: u32, function: u32 }
    unsafe {
        let mut open = OpenFromLuid { low: luid.0, high: luid.1, handle: 0 };
        if D3DKMTOpenAdapterFromLuid(&mut open) != 0 {
            return None;
        }
        let mut a = Address { bus: 0, device: 0, function: 0 };
        let mut q = QueryInfo { handle: open.handle, ty: 6 /*KMTQAITYPE_ADAPTERADDRESS*/, data: &mut a as *mut _ as *mut c_void, size: std::mem::size_of::<Address>() as u32 };
        let ok = D3DKMTQueryAdapterInfo(&mut q) == 0;
        let mut h = open.handle;
        D3DKMTCloseAdapter(&mut h);
        ok.then_some((a.bus, a.device, a.function))
    }
}

/// Что отличает адаптеры друг от друга при перечислении.
#[derive(Clone, Debug, PartialEq)]
struct AdapterKey { name: String, dedicated: u64, shared: u64, address: Option<(u32, u32, u32)> }

impl AdapterKey {
    /// Одна физическая карта может показываться под несколькими adapter ID с тем же PCI-адресом (#59), а две
    /// одинаковые карты совпадают именем и памятью, но не адресом (#1152). Без адреса решают имя и память.
    fn same(&self, other: &Self) -> bool {
        match (self.address, other.address) {
            (Some(a), Some(b)) => a == b,
            _ => self.name == other.name && self.dedicated == other.dedicated && self.shared == other.shared,
        }
    }
}


/// Видеоадаптеры (кроме программного Microsoft Basic Render Driver) в порядке DXGI.
pub fn adapters() -> Vec<Adapter> {
    let mut out = vec![];
    let mut keys: Vec<AdapterKey> = vec![];
    let locs = locations();
    unsafe {
        let mut factory: *mut c_void = null_mut();
        if CreateDXGIFactory1(&IID_IDXGIFACTORY1, &mut factory) != 0 || factory.is_null() {
            return out;
        }
        let enum1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 = vtbl(factory, 12);
        let mut i = 0;
        loop {
            let mut ad: *mut c_void = null_mut();
            if enum1(factory, i, &mut ad) != 0 || ad.is_null() {
                break;
            }
            i += 1;
            // DXGI_ADAPTER_DESC1 (x64): Description[128] u16 @0, VendorId @256, DedicatedVideoMemory @272, SharedSystemMemory @288, LUID @296, Flags @304
            let mut d = [0u8; 312];
            let get_desc1: unsafe extern "system" fn(*mut c_void, *mut u8) -> i32 = vtbl(ad, 10);
            if get_desc1(ad, d.as_mut_ptr()) == 0 {
                let w: Vec<u16> = d[..256].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                let name = String::from_utf16_lossy(&w);
                let u64_at = |o: usize| u64::from_le_bytes(d[o..o + 8].try_into().unwrap());
                let flags = u32::from_le_bytes([d[304], d[305], d[306], d[307]]);
                let luid = (u32::from_le_bytes([d[296], d[297], d[298], d[299]]), i32::from_le_bytes([d[300], d[301], d[302], d[303]]));
                let key = AdapterKey { name: name.clone(), dedicated: u64_at(272), shared: u64_at(288), address: adapter_address(luid) };
                // одна карта под несколькими adapter ID — дубль; две одинаковые карты различаются адресом (#59, #1152)
                let dup = keys.iter().any(|k| k.same(&key));
                if flags & 2 == 0 && !dup && !name.to_lowercase().contains("basic render") {
                    let luid = (u32::from_le_bytes([d[296], d[297], d[298], d[299]]), i32::from_le_bytes([d[300], d[301], d[302], d[303]]));
                    let location = key.address.and_then(|a| locs.iter().find(|l| l.1 == a)).or_else(|| locs.iter().find(|l| l.0.eq_ignore_ascii_case(&name))).map(|l| l.2.clone()).unwrap_or_default();
                    keys.push(key);
                    out.push(Adapter {
                        location,
                        dx: directx_level(ad),
                        vendor: u32::from_le_bytes([d[256], d[257], d[258], d[259]]),
                        luid,
                        hybrid_discrete: is_hybrid_adapter(luid),
                        dedicated: u64_at(272),
                        shared: u64_at(288),
                        name,
                        npu: false,
                        software: (flags & 3) != 0,
                    });
                }
            }
            release(ad);
        }
        release(factory);
    }
    out
}

// ---------------- 每进程 GPU 引擎占用（"GPU Engine" 性能计数器，与任务管理器同源） ----------------

/// One snapshot of the "\GPU Engine(...)" counter set: cumulative engine RunningTime in 100 ns units per
/// process, plus how many engine instances it holds right now. None = the counter set is missing (VMs,
/// counters disabled) — callers must treat that as "unknown", not zero.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuEngines {
    pub pid: u32,
    pub engines: u32,
    pub running_100ns: u64,
}

/// Instance names look like `pid_7168_luid_0x00000000_phys_0_eng_0_engtype_3D`.
fn instance_pid(inst: &str) -> Option<u32> {
    let rest = inst.strip_prefix("pid_")?;
    let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok().filter(|p| *p > 0)
}

/// GPU utilization in percent, computed the way Task Manager does for a single-node adapter: the engine
/// RunningTime a process accumulated during the measured wall time, as a fraction of that wall time. Several
/// engines (3D, Copy, VideoDecode) run concurrently, so the raw fraction can pass 100 — clamped, because more
/// than 100% of one GPU node is not a thing a user can act on. No measurable wall time → None (the first tick
/// of a sample pair has no delta to divide by).
pub fn gpu_percent(delta_100ns: u64, wall_100ns: u64) -> Option<f64> {
    if wall_100ns == 0 {
        return None;
    }
    Some((delta_100ns as f64 / wall_100ns as f64 * 100.0).clamp(0.0, 100.0))
}

/// The resident query for engine RunningTime, opened once: a wildcard path is accepted by PdhAddEnglishCounterW
/// (the topbar's Utilization Percentage has worked this way for a long time), so there is no enumeration and no
/// per-instance counter each tick — those cost several milliseconds on the window's thread with a GPU busy.
static RUNNING_Q: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();

pub fn gpu_engine_running() -> Option<Vec<GpuEngines>> {
    use windows_sys::Win32::System::Performance::*;
    let &Some((q, counter)) = RUNNING_Q.get_or_init(|| unsafe {
        let (mut q, mut c) = (null_mut(), null_mut());
        if PdhOpenQueryW(null(), 0, &mut q) != 0 {
            return None;
        }
        let path = wide(r"\GPU Engine(*)\RunningTime");
        if PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) != 0 {
            PdhCloseQuery(q);
            return None;
        }
        Some((q as usize, c as usize))
    }) else { return None };
    unsafe {
        if PdhCollectQueryData(q as _) != 0 {
            return None;
        }
        // per-process sum of the engines' raw RunningTime (100 ns), like the per-instance query before it
        let mut out: Vec<GpuEngines> = Vec::new();
        let mut by_pid: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        for (name, running) in running_array(counter) {
            let Some(pid) = instance_pid(&name) else { continue };
            let running = running as u64;
            match by_pid.get(&pid).copied() {
                Some(idx) => {
                    out[idx].engines += 1;
                    out[idx].running_100ns += running;
                }
                None => {
                    by_pid.insert(pid, out.len());
                    out.push(GpuEngines { pid, engines: 1, running_100ns: running });
                }
            }
        }
        out.sort_by(|a, b| b.running_100ns.cmp(&a.running_100ns));
        (!out.is_empty()).then_some(out)
    }
}

/// (instance name, LARGE raw value) of a wildcard counter: the PDH_MORE_DATA sizing round trip of perf's
/// array reader, kept local so the two stay independent.
fn running_array(counter: usize) -> Vec<(String, i64)> {
    use windows_sys::Win32::System::Performance::*;
    unsafe {
        let (mut size, mut count) = (0u32, 0u32);
        let rc = PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_LARGE, &mut size, &mut count, null_mut());
        if rc != PDH_MORE_DATA || size == 0 {
            return vec![];
        }
        let mut buf = vec![0u64; size as usize / 8 + 8]; // u64 — выравнивание под структуры
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_LARGE, &mut size, &mut count, items) != 0 {
            return vec![];
        }
        (0..count as usize)
            .filter_map(|i| {
                let it = &*items.add(i);
                if it.szName.is_null() || it.FmtValue.CStatus != 0 {
                    return None;
                }
                let mut n = 0;
                while *it.szName.add(n) != 0 {
                    n += 1;
                }
                Some((String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n)), it.FmtValue.Anonymous.largeValue))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str, address: Option<(u32, u32, u32)>) -> AdapterKey {
        AdapterKey { name: name.into(), dedicated: 4 << 30, shared: 8 << 30, address }
    }

    #[test]
    fn one_card_under_several_ids_stays_one_and_twins_stay_two() {
        // #59: one physical GPU listed under several adapter IDs: the same PCI address
        assert!(key("Intel Arc B580", Some((3, 0, 0))).same(&key("Intel Arc B580", Some((3, 0, 0)))));
        // #1152: two identical cards: same name and memory, different addresses
        assert!(!key("Intel Arc B580", Some((3, 0, 0))).same(&key("Intel Arc B580", Some((4, 0, 0)))));
        // no address reported: fall back to name and memory, as before
        assert!(key("NVIDIA GeForce RTX 4090", None).same(&key("NVIDIA GeForce RTX 4090", None)));
        assert!(!key("NVIDIA GeForce RTX 4090", None).same(&key("NVIDIA GeForce RTX 4080", None)));
        // one side without an address: the name decides, never a crash or a false merge of different cards
        assert!(key("Intel Arc B580", Some((3, 0, 0))).same(&key("Intel Arc B580", None)));
        assert!(!key("Intel Arc B580", Some((3, 0, 0))).same(&key("Intel Arc A770", None)));
    }

    #[test]
    fn gpu_percent_scales_the_delta_by_wall_and_clamps() {
        assert_eq!(gpu_percent(2_500_000, 10_000_000), Some(25.0)); // 0.25 s of engine time in 1 s
        assert_eq!(gpu_percent(20_000_000, 10_000_000), Some(100.0)); // three busy engines clamp, no 200%
        assert_eq!(gpu_percent(0, 10_000_000), Some(0.0));
        assert_eq!(gpu_percent(1, 0), None, "the first tick has no wall time to divide by");
    }

    #[test]
    fn gpu_engine_counter_collects_or_is_absent() {
        if std::env::var_os("CI").is_some() {
            return; // GitHub's VMs have no GPU Engine counter set
        }
        match gpu_engine_running() {
            Some(list) => eprintln!("gpu engine pids: {}, ours: {:?}", list.len(), list.iter().find(|g| g.pid == std::process::id())),
            None => eprintln!("no GPU Engine counter set on this machine"),
        }
    }
}
