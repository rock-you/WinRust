//! Сведения об «железе» для страниц «Память», «Диск» и GPU: таблица SMBIOS, запросы к диску, NVML (температура NVIDIA), реестр видеоадаптера.
use std::ptr::null_mut;
use winapi::um::{
    fileapi::{CreateFileW, GetDiskFreeSpaceExW, OPEN_EXISTING},
    handleapi::{CloseHandle, INVALID_HANDLE_VALUE},
    ioapiset::DeviceIoControl,
    libloaderapi::GetProcAddress,
    winnt::{FILE_SHARE_READ, FILE_SHARE_WRITE},
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

// ======================= память: SMBIOS =======================
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Dimm {
    pub size_mb: u64,
    pub form: &'static str,
    pub kind: &'static str,
    pub speed: u16,     // МТ/с по паспорту модуля
    pub cfg_speed: u16, // МТ/с, на которой модуль реально работает
    pub locator: String,
    pub mfr: String,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct MemHw {
    pub dimms: Vec<Dimm>,
    pub slots: u32,
}

impl MemHw {
    pub fn installed_mb(&self) -> u64 {
        self.dimms.iter().map(|d| d.size_mb).sum()
    }
    pub fn kind(&self) -> &'static str {
        self.dimms.first().map_or("", |d| d.kind)
    }
    pub fn speed(&self) -> u16 {
        self.dimms.iter().map(|d| if d.cfg_speed > 0 { d.cfg_speed } else { d.speed }).max().unwrap_or(0)
    }
    pub fn form(&self) -> &'static str {
        self.dimms.first().map_or("", |d| d.form)
    }
}

fn form_name(v: u8) -> &'static str {
    match v {
        0x09 => "DIMM",
        0x0C => "RIMM",
        0x0D => "SODIMM",
        0x0F => "FB-DIMM",
        0x03 => "SIMM",
        0x10 => "Die",
        _ => "—",
    }
}

fn kind_name(v: u8) -> &'static str {
    match v {
        0x13 => "DDR",
        0x14 => "DDR2",
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "",
    }
}

/// Разбор таблицы SMBIOS (без 8-байтового заголовка RawSMBIOSData): типы 16 (массив памяти) и 17 (модуль памяти).
pub fn parse_smbios(data: &[u8]) -> MemHw {
    let mut hw = MemHw::default();
    let mut i = 0;
    while i + 4 <= data.len() {
        let (ty, l) = (data[i], data[i + 1] as usize);
        if l < 4 || i + l > data.len() {
            break;
        }
        let f = &data[i..i + l];
        // строки идут сразу за форматированной частью и заканчиваются двумя нулями
        let start = i + l;
        let mut j = start;
        while j + 1 < data.len() && !(data[j] == 0 && data[j + 1] == 0) {
            j += 1;
        }
        let strings: Vec<&[u8]> = if j > start { data[start..j].split(|&b| b == 0).collect() } else { vec![] };
        let s = |n: u8| -> String { if n == 0 { String::new() } else { strings.get(n as usize - 1).map(|b| String::from_utf8_lossy(b).trim().to_string()).unwrap_or_default() } };
        let u16_at = |o: usize| if l >= o + 2 { u16::from_le_bytes([f[o], f[o + 1]]) } else { 0 };
        match ty {
            16 => hw.slots += u16_at(0x0D) as u32,
            17 => {
                let raw = u16_at(0x0C);
                let size_mb = match raw {
                    0 | 0xFFFF => 0, // слот пуст / неизвестно
                    0x7FFF => if l >= 0x20 { u32::from_le_bytes([f[0x1C], f[0x1D], f[0x1E], f[0x1F]]) as u64 } else { 0 },
                    r if r & 0x8000 != 0 => (r & 0x7FFF) as u64 / 1024,
                    r => r as u64,
                };
                if size_mb > 0 {
                    hw.dimms.push(Dimm {
                        size_mb,
                        form: form_name(f.get(0x0E).copied().unwrap_or(0)),
                        kind: kind_name(f.get(0x12).copied().unwrap_or(0)),
                        speed: u16_at(0x15),
                        cfg_speed: u16_at(0x20),
                        locator: s(f.get(0x10).copied().unwrap_or(0)),
                        mfr: s(f.get(0x17).copied().unwrap_or(0)),
                    });
                }
            }
            127 => break,
            _ => {}
        }
        i = j + 2;
    }
    hw
}

pub fn memory_hw() -> MemHw {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemFirmwareTable(sig: u32, id: u32, buf: *mut u8, size: u32) -> u32;
    }
    let sig = u32::from_be_bytes(*b"RSMB");
    let size = unsafe { GetSystemFirmwareTable(sig, 0, null_mut(), 0) };
    if size < 8 {
        return MemHw::default();
    }
    let mut buf = vec![0u8; size as usize];
    if unsafe { GetSystemFirmwareTable(sig, 0, buf.as_mut_ptr(), size) } == 0 {
        return MemHw::default();
    }
    let len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    parse_smbios(&buf[8..(8 + len).min(buf.len())])
}

// ======================= диск =======================
#[derive(Clone, Default, Debug, PartialEq)]
pub struct DiskHealth {
    pub driver: String,
    pub serial: String,
    pub firmware: String,
    pub temp_c: Option<i16>,
    pub wear_pct: Option<u8>,
    pub spare_pct: Option<u8>,
    pub critical_warning: Option<u8>,
    pub power_on_hours: Option<u64>,
    pub data_written_gb: Option<u64>,
    pub data_read_gb: Option<u64>,
}

impl DiskHealth {
    pub fn health_status(&self) -> &'static str {
        if self.critical_warning.is_some_and(|w| w != 0)
            || self.wear_pct.is_some_and(|w| w >= 95)
            || self.spare_pct.is_some_and(|s| s <= 10)
        {
            "Critical"
        } else if self.wear_pct.is_some_and(|w| w >= 80) || self.temp_c.is_some_and(|t| t >= 70) {
            "Warning"
        } else if self.temp_c.is_some()
            || self.wear_pct.is_some()
            || self.spare_pct.is_some()
            || self.power_on_hours.is_some()
        {
            "Healthy"
        } else {
            "Unknown"
        }
    }
}

pub fn is_safe_temp_driver(drv: &str) -> bool {
    matches!(
        drv.trim().to_ascii_lowercase().as_str(),
        "stornvme" | "storahci" | "atapi" | "usbstor" | "uaspstor"
    )
}

pub fn is_nvme_smart_driver(drv: &str) -> bool {
    drv.trim().eq_ignore_ascii_case("stornvme")
}

/// Разбор 512-байтовой страницы NVMe Health / SMART Log (Log Page 0x02).
pub fn parse_nvme_smart_log(log: &[u8], out: &mut DiskHealth) {
    if log.len() < 144 {
        return;
    }
    out.critical_warning = Some(log[0]);
    let kelvin = u16::from_le_bytes([log[1], log[2]]) as i32;
    if (240..=400).contains(&kelvin) {
        out.temp_c = Some((kelvin - 273) as i16);
    }
    out.spare_pct = Some(log[3].min(100));
    out.wear_pct = Some(log[5].min(100));
    let u128_at = |o: usize| u128::from_le_bytes(log[o..o + 16].try_into().unwrap());
    let units_to_gb = |u: u128| -> u64 { ((u.saturating_mul(512_000)) / 1_000_000_000) as u64 };
    out.data_read_gb = Some(units_to_gb(u128_at(32)));
    out.data_written_gb = Some(units_to_gb(u128_at(48)));
    out.power_on_hours = Some(u128_at(128).min(u64::MAX as u128) as u64);
}

#[derive(Clone, Default, Debug)]
pub struct DiskInfo {
    pub number: u32,
    pub model: String,
    pub kind: String, // SSD / HDD
    pub bus: String,  // NVMe / SATA / USB ...
    pub capacity: u64,
    pub formatted: u64,
    pub health: DiskHealth,
}

fn open_device(path: &str) -> Option<winapi::um::winnt::HANDLE> {
    let h = unsafe { CreateFileW(wide(path).as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null_mut(), OPEN_EXISTING, 0, null_mut()) };
    (h != INVALID_HANDLE_VALUE).then_some(h)
}

fn ioctl(h: winapi::um::winnt::HANDLE, code: u32, input: &[u8], out: &mut [u8]) -> bool {
    let mut ret = 0u32;
    unsafe { DeviceIoControl(h, code, input.as_ptr() as *mut _, input.len() as u32, out.as_mut_ptr() as *mut _, out.len() as u32, &mut ret, null_mut()) != 0 }
}

fn cstr_at(buf: &[u8], off: u32) -> String {
    if off == 0 || off as usize >= buf.len() {
        return String::new();
    }
    let s = &buf[off as usize..];
    let n = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..n]).trim().to_string()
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
    let mut number = 0;
    if let Some(v) = open_device(r"\\.\C:") {
        let mut out = [0u8; 64];
        if ioctl(v, 0x0056_0000 /*IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS*/, &[], &mut out) {
            number = u32::from_le_bytes([out[8], out[9], out[10], out[11]]);
        }
        unsafe { CloseHandle(v) };
    }
    disk_info_for(number)
}

/// Определяет имя драйвера родительского контроллера диска (например, `stornvme`, `storahci`) через SetupAPI + `cfgmgr32.dll`.
pub fn controller_driver_for_disk(number: u32) -> String {
    use winapi::shared::guiddef::GUID;
    use winapi::um::setupapi::*;
    const GUID_DEVINTERFACE_DISK: GUID = GUID { Data1: 0x53f56307, Data2: 0xb6bf, Data3: 0x11d0, Data4: [0x94, 0xf2, 0x00, 0xa0, 0xc9, 0x1e, 0xfb, 0x8b] };
    use winapi::um::libloaderapi::{FreeLibrary, GetProcAddress};
    const CM_DRP_SERVICE: u32 = 5;

    let cfg = winrust_common::load_system_dll("cfgmgr32.dll") as winapi::shared::minwindef::HMODULE;
    if cfg.is_null() {
        return String::new();
    }
    struct FreeGuard(winapi::shared::minwindef::HMODULE);
    impl Drop for FreeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { FreeLibrary(self.0) };
            }
        }
    }
    let _guard = FreeGuard(cfg);
    let get_parent = unsafe { GetProcAddress(cfg, c"CM_Get_Parent".as_ptr()) };
    let get_prop = unsafe { GetProcAddress(cfg, c"CM_Get_DevNode_Registry_PropertyW".as_ptr()) };
    if get_parent.is_null() || get_prop.is_null() {
        return String::new();
    }
    let cm_get_parent: unsafe extern "system" fn(*mut u32, u32, u32) -> u32 = unsafe { std::mem::transmute(get_parent) };
    let cm_get_prop: unsafe extern "system" fn(u32, u32, *mut u32, *mut u8, *mut u32, u32) -> u32 = unsafe { std::mem::transmute(get_prop) };

    let set = unsafe { SetupDiGetClassDevsW(&GUID_DEVINTERFACE_DISK, std::ptr::null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) };
    if set as isize == -1 {
        return String::new();
    }
    let mut found = String::new();
    let mut idx = 0u32;
    loop {
        let mut ifdata: SP_DEVICE_INTERFACE_DATA = unsafe { std::mem::zeroed() };
        ifdata.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
        if unsafe { SetupDiEnumDeviceInterfaces(set, null_mut(), &GUID_DEVINTERFACE_DISK, idx, &mut ifdata) } == 0 {
            break;
        }
        idx += 1;
        let mut need = 0u32;
        unsafe { SetupDiGetDeviceInterfaceDetailW(set, &mut ifdata, null_mut(), 0, &mut need, null_mut()) };
        if need < 8 {
            continue;
        }
        let mut buf = vec![0u8; need as usize + 4];
        // x64 SP_DEVICE_INTERFACE_DETAIL_DATA_W cbSize == 8
        let cb = if cfg!(target_pointer_width = "64") { 8u32 } else { 6u32 };
        buf[..4].copy_from_slice(&cb.to_le_bytes());
        let mut devinfo: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        devinfo.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
        if unsafe { SetupDiGetDeviceInterfaceDetailW(set, &mut ifdata, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut need, &mut devinfo) } == 0 {
            continue;
        }
        let wslice: Vec<u16> = buf[4..need as usize]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&c| c != 0)
            .collect();
        let path = String::from_utf16_lossy(&wslice);
        if let Some(h) = open_device(&path) {
            let mut devnum = [0u8; 12];
            let ok = ioctl(h, 0x002D_1080 /* IOCTL_STORAGE_GET_DEVICE_NUMBER */, &[], &mut devnum);
            unsafe { CloseHandle(h) };
            if ok && u32::from_le_bytes([devnum[4], devnum[5], devnum[6], devnum[7]]) == number {
                let mut parent = 0u32;
                if unsafe { cm_get_parent(&mut parent, devinfo.DevInst, 0) } == 0 {
                    let mut ty = 0u32;
                    let mut svc_buf = [0u8; 256];
                    let mut sz = svc_buf.len() as u32;
                    if unsafe { cm_get_prop(parent, CM_DRP_SERVICE, &mut ty, svc_buf.as_mut_ptr(), &mut sz, 0) } == 0 {
                        let ws: Vec<u16> = svc_buf[..(sz as usize).min(svc_buf.len())]
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .take_while(|&c| c != 0)
                            .collect();
                        found = String::from_utf16_lossy(&ws);
                    }
                }
                break;
            }
        }
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    found
}

/// Читает температуру и SMART-сведения физического диска только для проверенных встроенных драйверов Windows.
pub fn query_disk_health(number: u32, serial: String, firmware: String) -> DiskHealth {
    let driver = controller_driver_for_disk(number);
    let mut out = DiskHealth { driver, serial, firmware, ..Default::default() };
    if !is_safe_temp_driver(&out.driver) {
        return out;
    }
    let Some(h) = open_device(&format!(r"\\.\PhysicalDrive{number}")) else {
        return out;
    };

    // 1) Температура через StorageDeviceTemperatureProperty (PropertyId = 52)
    let mut tq = [0u8; 12];
    tq[..4].copy_from_slice(&52u32.to_le_bytes());
    let mut tout = [0u8; 64];
    if ioctl(h, 0x002D_1400 /* IOCTL_STORAGE_QUERY_PROPERTY */, &tq, &mut tout) {
        let info_count = u16::from_le_bytes([tout[12], tout[13]]);
        if info_count >= 1 {
            let t = i16::from_le_bytes([tout[26], tout[27]]);
            if (-20..=120).contains(&t) {
                out.temp_c = Some(t);
            }
        }
    }

    // 2) NVMe SMART / Health Information Log (Log Page 0x02) — строго только на stornvme
    if is_nvme_smart_driver(&out.driver) {
        const SPEC_SIZE: usize = 44; // sizeof(STORAGE_PROTOCOL_SPECIFIC_DATA)
        let mut req = vec![0u8; 8 + SPEC_SIZE + 512];
        // Try StorageDeviceProtocolSpecificProperty (50), fallback to StorageAdapterProtocolSpecificProperty (49)
        for prop_id in [50u32, 49u32] {
            req.fill(0);
            req[..4].copy_from_slice(&prop_id.to_le_bytes());
            req[4..8].copy_from_slice(&0u32.to_le_bytes()); // PropertyStandardQuery
            req[8..12].copy_from_slice(&3u32.to_le_bytes()); // ProtocolTypeNvme = 3
            req[12..16].copy_from_slice(&2u32.to_le_bytes()); // NVMeDataTypeLogPage = 2
            req[16..20].copy_from_slice(&0x02u32.to_le_bytes()); // Health / SMART Log
            req[28..32].copy_from_slice(&(SPEC_SIZE as u32).to_le_bytes()); // ProtocolDataOffset
            req[32..36].copy_from_slice(&512u32.to_le_bytes()); // ProtocolDataLength
            let mut resp = vec![0u8; 8 + SPEC_SIZE + 512];
            if ioctl(h, 0x002D_1400, &req, &mut resp) {
                let data_off = 8 + u32::from_le_bytes([resp[28], resp[29], resp[30], resp[31]]) as usize;
                let data_len = u32::from_le_bytes([resp[32], resp[33], resp[34], resp[35]]) as usize;
                if data_off + 144 <= resp.len() && data_len >= 144 {
                    parse_nvme_smart_log(&resp[data_off..data_off + data_len.min(resp.len() - data_off)], &mut out);
                    break;
                }
            }
        }
    }
    unsafe { CloseHandle(h) };
    out
}

/// Модель, тип (SSD/HDD), шина и ёмкость физического диска по его номеру.
pub fn disk_info_for(number: u32) -> DiskInfo {
    let mut d = DiskInfo { number, ..Default::default() };
    let (mut serial, mut firmware) = (String::new(), String::new());
    if let Some(h) = open_device(&format!(r"\\.\PhysicalDrive{}", d.number)) {
        // STORAGE_PROPERTY_QUERY { PropertyId, QueryType(0 = StandardQuery), 1 байт параметров }
        let query = |prop: u32| -> Vec<u8> {
            let mut q = [0u8; 12];
            q[..4].copy_from_slice(&prop.to_le_bytes());
            let mut out = vec![0u8; 1024];
            if ioctl(h, 0x002D_1400 /*IOCTL_STORAGE_QUERY_PROPERTY*/, &q, &mut out) { out } else { vec![] }
        };
        let dev = query(0); // StorageDeviceProperty
        if dev.len() >= 36 {
            let off = |o: usize| u32::from_le_bytes([dev[o], dev[o + 1], dev[o + 2], dev[o + 3]]);
            let (vendor, product) = (cstr_at(&dev, off(12)), cstr_at(&dev, off(16)));
            firmware = cstr_at(&dev, off(20));
            serial = cstr_at(&dev, off(24));
            d.model = if vendor.is_empty() || product.to_lowercase().starts_with(&vendor.to_lowercase()) { product } else { format!("{vendor} {product}") };
            d.bus = match off(28) {
                17 => "NVMe",
                11 => "SATA",
                7 => "USB",
                8 => "RAID",
                3 => "ATA",
                1 => "SCSI",
                _ => "",
            }
            .into();
        }
        let seek = query(7); // StorageDeviceSeekPenaltyProperty
        if seek.len() >= 9 {
            d.kind = if seek[8] == 0 { "SSD" } else { "HDD" }.into();
        }
        // DISK_GEOMETRY_EX: 24 байта геометрии, затем DiskSize (i64) — размер диска без повышенных прав
        let mut geo = [0u8; 128];
        if ioctl(h, 0x0007_00A0 /*IOCTL_DISK_GET_DRIVE_GEOMETRY_EX*/, &[], &mut geo) {
            d.capacity = i64::from_le_bytes([geo[24], geo[25], geo[26], geo[27], geo[28], geo[29], geo[30], geo[31]]).max(0) as u64;
        }
        unsafe { CloseHandle(h) };
    }
    d.health = query_disk_health(number, serial, firmware);
    let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
    unsafe {
        use winapi::shared::ntdef::ULARGE_INTEGER;
        let (mut a, mut b, mut c): (ULARGE_INTEGER, ULARGE_INTEGER, ULARGE_INTEGER) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
        if GetDiskFreeSpaceExW(wide(r"C:\").as_ptr(), &mut a, &mut b, &mut c) != 0 {
            free = *a.QuadPart();
            total = *b.QuadPart();
            total_free = *c.QuadPart();
        }
    }
    let _ = (free, total_free);
    d.formatted = total;
    d
}

// ======================= батарея =======================
#[derive(Clone, Default, Debug, PartialEq)]
pub struct BatteryInfo {
    pub ac_online: bool,
    pub charging: bool,
    pub percent: u8,
    pub remaining_secs: Option<u32>,
    pub design_mwh: u32,
    pub full_mwh: u32,
    pub current_mwh: u32,
    pub rate_mw: i32,
    pub voltage_mv: u32,
    pub cycle_count: u32,
}

impl BatteryInfo {
    pub fn health_pct(&self) -> Option<f32> {
        (self.design_mwh > 0 && self.full_mwh > 0)
            .then(|| (self.full_mwh as f32 / self.design_mwh as f32 * 100.0).min(100.0))
    }
}

pub fn battery_info() -> Option<BatteryInfo> {
    use winapi::shared::guiddef::GUID;
    use winapi::um::setupapi::*;
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }

    let mut sps: SystemPowerStatus = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut sps) } == 0 {
        return None;
    }
    if (sps.battery_flag & 128) != 0 || sps.battery_flag == 255 {
        return None;
    }

    let mut info = BatteryInfo {
        ac_online: sps.ac_line_status == 1,
        charging: (sps.battery_flag & 8) != 0,
        percent: sps.battery_life_percent.min(100),
        remaining_secs: (sps.battery_life_time != u32::MAX).then_some(sps.battery_life_time),
        ..Default::default()
    };

    const GUID_DEVCLASS_BATTERY: GUID = GUID { Data1: 0x72631e54, Data2: 0x78a4, Data3: 0x11d0, Data4: [0xbc, 0xf7, 0x00, 0xaa, 0x00, 0xb7, 0xb3, 0x2a] };
    const IOCTL_BATTERY_QUERY_TAG: u32 = 2703424;
    const IOCTL_BATTERY_QUERY_INFORMATION: u32 = 2703428;
    const IOCTL_BATTERY_QUERY_STATUS: u32 = 2703436;

    let set = unsafe { SetupDiGetClassDevsW(&GUID_DEVCLASS_BATTERY, std::ptr::null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) };
    if set as isize == -1 {
        return Some(info);
    }

    let mut ifdata: SP_DEVICE_INTERFACE_DATA = unsafe { std::mem::zeroed() };
    ifdata.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
    if unsafe { SetupDiEnumDeviceInterfaces(set, null_mut(), &GUID_DEVCLASS_BATTERY, 0, &mut ifdata) } != 0 {
        let mut need = 0u32;
        unsafe { SetupDiGetDeviceInterfaceDetailW(set, &mut ifdata, null_mut(), 0, &mut need, null_mut()) };
        if need >= 8 {
            let mut buf = vec![0u8; need as usize + 4];
            let cb = if cfg!(target_pointer_width = "64") { 8u32 } else { 6u32 };
            buf[..4].copy_from_slice(&cb.to_le_bytes());
            if unsafe { SetupDiGetDeviceInterfaceDetailW(set, &mut ifdata, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut need, null_mut()) } != 0 {
                let wslice: Vec<u16> = buf[4..need as usize]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&c| c != 0)
                    .collect();
                let path = String::from_utf16_lossy(&wslice);
                if let Some(h) = open_device(&path) {
                    let wait_ms = 0u32.to_le_bytes();
                    let mut tag_buf = [0u8; 4];
                    if ioctl(h, IOCTL_BATTERY_QUERY_TAG, &wait_ms, &mut tag_buf) {
                        let tag = u32::from_le_bytes(tag_buf);
                        if tag != 0 {
                            let mut bqi = [0u8; 12];
                            bqi[..4].copy_from_slice(&tag.to_le_bytes());
                            bqi[4..8].copy_from_slice(&0i32.to_le_bytes()); // BatteryInformation = 0
                            let mut bi = [0u8; 40];
                            if ioctl(h, IOCTL_BATTERY_QUERY_INFORMATION, &bqi, &mut bi) {
                                let design = u32::from_le_bytes([bi[12], bi[13], bi[14], bi[15]]);
                                let full = u32::from_le_bytes([bi[16], bi[17], bi[18], bi[19]]);
                                let cycles = u32::from_le_bytes([bi[36], bi[37], bi[38], bi[39]]);
                                if design != u32::MAX { info.design_mwh = design; }
                                if full != u32::MAX { info.full_mwh = full; }
                                info.cycle_count = cycles;
                            }
                            bqi[4..8].copy_from_slice(&8i32.to_le_bytes()); // BatteryEstimatedTime = 8
                            let mut est = [0u8; 4];
                            if info.remaining_secs.is_none() && ioctl(h, IOCTL_BATTERY_QUERY_INFORMATION, &bqi, &mut est) {
                                let s = u32::from_le_bytes(est);
                                if s != u32::MAX { info.remaining_secs = Some(s); }
                            }
                            let mut bws = [0u8; 20];
                            bws[..4].copy_from_slice(&tag.to_le_bytes());
                            let mut bs = [0u8; 16];
                            if ioctl(h, IOCTL_BATTERY_QUERY_STATUS, &bws, &mut bs) {
                                let pstate = u32::from_le_bytes([bs[0], bs[1], bs[2], bs[3]]);
                                let cap = u32::from_le_bytes([bs[4], bs[5], bs[6], bs[7]]);
                                let volt = u32::from_le_bytes([bs[8], bs[9], bs[10], bs[11]]);
                                let rate = i32::from_le_bytes([bs[12], bs[13], bs[14], bs[15]]);
                                info.charging = (pstate & 4) != 0;
                                if cap != u32::MAX { info.current_mwh = cap; }
                                if volt != u32::MAX { info.voltage_mv = volt; }
                                if rate != i32::MIN { info.rate_mw = rate; }
                            }
                        }
                    }
                    unsafe { CloseHandle(h) };
                }
            }
        }
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    Some(info)
}

// ======================= GPU: реестр и NVML =======================
#[derive(Clone, Default, Debug)]
pub struct GpuReg {
    pub driver_version: String,
    pub driver_date: String,
    pub vram: u64, // выделенная память, байт
}

pub fn gpu_registry(name: &str) -> GpuReg {
    use winapi::um::winreg::{RegGetValueW, HKEY_LOCAL_MACHINE};
    let class = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let get_str = |sub: &str, val: &str| -> Option<String> {
        let (s, v) = (wide(sub), wide(val));
        let mut buf = vec![0u16; 256];
        let mut size = (buf.len() * 2) as u32;
        let rc = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, s.as_ptr(), v.as_ptr(), 0x2, null_mut(), buf.as_mut_ptr() as *mut _, &mut size) };
        (rc == 0).then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
    };
    for i in 0..8 {
        let sub = format!(r"{class}\{i:04}");
        if get_str(&sub, "DriverDesc").as_deref() == Some(name) {
            let (s, v) = (wide(&sub), wide("HardwareInformation.qwMemorySize"));
            let (mut q, mut size) = (0u64, 8u32);
            let rc = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, s.as_ptr(), v.as_ptr(), 0xFFFF /*RRF_RT_ANY: у NVIDIA значение хранится как бинарное, у других — как QWORD*/, null_mut(), &mut q as *mut u64 as *mut _, &mut size) };
            return GpuReg { driver_version: get_str(&sub, "DriverVersion").unwrap_or_default(), driver_date: get_str(&sub, "DriverDate").unwrap_or_default(), vram: if rc == 0 { q } else { 0 } };
        }
    }
    GpuReg::default()
}

/// NVML (драйвер NVIDIA): температура и память видеокарты. Подгружается динамически; без NVIDIA — None.
pub struct Nvml {
    device: usize,
    get_temp: unsafe extern "C" fn(usize, u32, *mut u32) -> i32,
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

impl Nvml {
    pub fn new() -> Option<Nvml> {
        use winapi::um::libloaderapi::{FreeLibrary, LoadLibraryExW};
        unsafe {
            // Never bare LoadLibraryW("nvml.dll"): elevated rtaskmgr must not search cwd or PATH for nvml.dll.
            let lib = LoadLibraryExW(wide(r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll").as_ptr(), null_mut(), 0);
            if lib.is_null() {
                return None;
            }
            let sym = |n: &str| GetProcAddress(lib, format!("{n}\0").as_ptr() as *const i8);
            let (init, by_index, temp) = (sym("nvmlInit_v2"), sym("nvmlDeviceGetHandleByIndex_v2"), sym("nvmlDeviceGetTemperature"));
            if init.is_null() || by_index.is_null() || temp.is_null() {
                FreeLibrary(lib);
                return None;
            }
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(init);
            let by_index: unsafe extern "C" fn(u32, *mut usize) -> i32 = std::mem::transmute(by_index);
            if init() != 0 {
                FreeLibrary(lib);
                return None;
            }
            let mut device = 0usize;
            if by_index(0, &mut device) != 0 {
                FreeLibrary(lib);
                return None;
            }
            Some(Nvml { device, get_temp: std::mem::transmute::<winapi::shared::minwindef::FARPROC, unsafe extern "C" fn(usize, u32, *mut u32) -> i32>(temp) })
        }
    }

    /// Температура ядра GPU, °C.
    pub fn temp(&self) -> Option<u32> {
        let mut t = 0u32;
        (unsafe { (self.get_temp)(self.device, 0 /*NVML_TEMPERATURE_GPU*/, &mut t) } == 0).then_some(t)
    }
}

#[allow(dead_code)]
fn _size_check() -> usize {
    std::mem::size_of::<NvmlMemory>()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Синтетическая таблица: массив памяти на 2 слота + два модуля (один пустой слот не считается).
    fn table() -> Vec<u8> {
        let mut t = vec![];
        // Type 16, длина 0x17
        let mut a = vec![0u8; 0x17];
        a[0] = 16;
        a[1] = 0x17;
        a[0x0D] = 2;
        t.extend(a);
        t.extend([0, 0]);
        // Type 17, DDR5 SODIMM 16 ГБ, 5600/5600, с двумя строками
        let mut m = vec![0u8; 0x22];
        m[0] = 17;
        m[1] = 0x22;
        m[0x0C] = 0x00;
        m[0x0D] = 0x40; // 16384 МБ
        m[0x0E] = 0x0D;
        m[0x10] = 1;
        m[0x12] = 0x22;
        m[0x15] = 0xE0;
        m[0x16] = 0x15; // 5600
        m[0x17] = 2;
        m[0x20] = 0xE0;
        m[0x21] = 0x15;
        t.extend(m);
        t.extend(b"DIMM A\0Samsung\0\0");
        // пустой слот
        let mut e = vec![0u8; 0x22];
        e[0] = 17;
        e[1] = 0x22;
        t.extend(e);
        t.extend([0, 0]);
        // Type 127 — конец таблицы
        t.extend([127, 4, 0, 0, 0, 0]);
        t
    }

    #[test]
    fn smbios_parser_reads_modules_slots_and_strings() {
        let hw = parse_smbios(&table());
        assert_eq!(hw.slots, 2);
        assert_eq!(hw.dimms.len(), 1, "пустой слот не считается модулем");
        let d = &hw.dimms[0];
        assert_eq!((d.size_mb, d.form, d.kind, d.speed, d.cfg_speed), (16384, "SODIMM", "DDR5", 5600, 5600));
        assert_eq!((d.locator.as_str(), d.mfr.as_str()), ("DIMM A", "Samsung"));
        assert_eq!(hw.installed_mb(), 16384);
    }

    #[test]
    fn smbios_parser_survives_garbage() {
        assert_eq!(parse_smbios(&[]), MemHw::default());
        assert_eq!(parse_smbios(&[17, 200, 0, 0, 1, 2, 3]), MemHw::default());
    }

    #[test]
    fn nvme_smart_log_parser_reads_fields() {
        let mut log = vec![0u8; 512];
        log[0] = 0; // no critical warning
        log[1..3].copy_from_slice(&315u16.to_le_bytes()); // 42 °C
        log[3] = 98; // available spare 98%
        log[5] = 4; // 4% used -> 96% remaining
        log[32..48].copy_from_slice(&2_000_000u128.to_le_bytes()); // 1,024 GB read
        log[48..64].copy_from_slice(&4_000_000u128.to_le_bytes()); // 2,048 GB written
        log[128..144].copy_from_slice(&1234u128.to_le_bytes()); // 1234 power-on hours
        let mut h = DiskHealth::default();
        parse_nvme_smart_log(&log, &mut h);
        assert_eq!(h.temp_c, Some(42));
        assert_eq!(h.spare_pct, Some(98));
        assert_eq!(h.wear_pct, Some(4));
        assert_eq!(h.data_read_gb, Some(1024));
        assert_eq!(h.data_written_gb, Some(2048));
        assert_eq!(h.power_on_hours, Some(1234));
        assert_eq!(h.health_status(), "Healthy");
    }

    #[test]
    fn storage_driver_allowlist_blocks_third_party_raid() {
        assert!(is_safe_temp_driver("stornvme"));
        assert!(is_safe_temp_driver("StorAHCI"));
        assert!(is_nvme_smart_driver("stornvme"));
        assert!(!is_nvme_smart_driver("storahci"));
        assert!(!is_safe_temp_driver("iaStorVD"));
        assert!(!is_safe_temp_driver("megaraid"));
    }

    #[test]
    fn real_hardware_is_readable() {
        if std::env::var_os("CI").is_some() {
            return; // GitHub's VMs vary: virtual disks without a type, no GPU memory; this checks real machines
        }
        let m = memory_hw();
        assert!(m.installed_mb() >= 1024, "память из SMBIOS: {m:?}");
        assert!(m.slots >= m.dimms.len() as u32);
        let d = disk_info();
        assert!(d.capacity > 10_000_000_000 && d.formatted > 10_000_000_000, "{d:?}");
        assert!(!d.model.is_empty(), "{d:?}");
        assert!(d.kind == "SSD" || d.kind == "HDD", "{d:?}");
        eprintln!("RAM: {:?}\nDISK: {:?}", m, d);
        let name = crate::perf::static_info().gpu_name;
        let g = gpu_registry(&name);
        eprintln!("GPU reg: {:?}", g);
        if !name.is_empty() {
            assert!(!g.driver_version.is_empty(), "{g:?}");
        }
        if let Some(n) = Nvml::new() {
            let t = n.temp().expect("температура");
            assert!((15..=110).contains(&t), "t={t}");
            eprintln!("GPU temp: {t} °C");
        }
    }
}
