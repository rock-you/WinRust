//! topbar flyouts: Bluetooth paired devices and connect / disconnect (#768).
//! (split out of fly.rs; shares its items through `super::*`).

use super::*;
use winrust_common::bt::{ConnectOutcome, active_audio_endpoints, bt_dev_connected, format_mac, toggle_audio_connection};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BtDev {
    pub id: String,
    pub name: String,
    pub mac: String,
    pub connected: bool,
}

pub(super) struct BtSnapshot {
    pub on: Option<bool>,
    pub devs: Vec<BtDev>,
}

/// Bluetooth panel rows in logical px: (top, bottom) per paired device (connected ones get taller cards),
/// y of the "Paired devices" label when disconnected ones are present, and the panel height.
pub(super) fn bt_rows_for(devs: &[BtDev]) -> (Vec<(i32, i32)>, Option<i32>, i32) {
    let (mut y, mut rows, mut label) = (64, Vec::with_capacity(devs.len()), None);
    for dev in devs {
        if dev.connected {
            rows.push((y, y + 60));
            y += 70;
        } else {
            if label.is_none() {
                label = Some(y);
                y += 26;
            }
            rows.push((y, y + 46));
            y += 46;
        }
    }
    (rows, label, y + if devs.is_empty() { 70 } else { 10 } + 44)
}

pub(super) fn bt_rows() -> (Vec<(i32, i32)>, Option<i32>, i32) {
    BT_DEVS.with_borrow(|d| bt_rows_for(d))
}

fn bt_api_available() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| unsafe {
        let h = windows_sys::Win32::System::LibraryLoader::LoadLibraryExW(wide("bluetoothapis.dll").as_ptr(), null_mut(), 0x800 /* System32 only */);
        if !h.is_null() {
            windows_sys::Win32::Foundation::FreeLibrary(h);
            true
        } else {
            false
        }
    })
}

unsafe fn win32_bt_radio_on() -> bool {
    use windows_sys::Win32::Devices::Bluetooth::*;
    let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
    let mut radio = null_mut();
    let find = unsafe { BluetoothFindFirstRadio(&params, &mut radio) };
    if find.is_null() {
        return false;
    }
    if !radio.is_null() {
        unsafe { CloseHandle(radio); }
    }
    unsafe { BluetoothFindRadioClose(find); }
    true
}

/// Reads the Bluetooth radio state and paired devices using synchronous Win32 Bluetooth APIs
/// plus active Core Audio Bluetooth endpoints (avoids WinRT broker stalls when elevated).
/// Always called on a worker thread.
pub(super) fn read_bt() -> BtSnapshot {
    use windows_sys::Win32::Devices::Bluetooth::*;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    if !bt_api_available() {
        return BtSnapshot { on: crate::quick::bluetooth(), devs: Vec::new() };
    }
    let radio_on = unsafe { win32_bt_radio_on() };
    if !radio_on {
        return BtSnapshot { on: crate::quick::bluetooth().map(|_| false), devs: Vec::new() };
    }
    let active_audio = active_audio_endpoints();
    let params = BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize: size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnAuthenticated: 1,
        fReturnRemembered: 1,
        fReturnUnknown: 0,
        fReturnConnected: 1,
        fIssueInquiry: 0,
        cTimeoutMultiplier: 0,
        hRadio: null_mut(),
    };
    let mut info = BLUETOOTH_DEVICE_INFO { dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
    let mut devs = Vec::new();
    let mut seen = HashSet::new();
    unsafe {
        let find = BluetoothFindFirstDevice(&params, &mut info);
        if !find.is_null() {
            loop {
                let name = wstr(&info.szName);
                let mac = format_mac(info.Address.Anonymous.ullLong);
                if !name.trim().is_empty() && seen.insert(mac.clone()) {
                    let connected = bt_dev_connected(info.fConnected != 0, &mac, &name, None, &active_audio);
                    devs.push(BtDev { id: mac.clone(), name, mac, connected });
                }
                if BluetoothFindNextDevice(find, &mut info) == 0 {
                    break;
                }
            }
            BluetoothFindDeviceClose(find);
        }
    }
    devs.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    devs.truncate(8);
    BtSnapshot { on: Some(true), devs }
}

pub(super) fn bt_toggle_conn(dev: BtDev, connect: bool) {
    let started = unsafe { now_ms() };
    BT_BUSY.set(Some((dev.id.clone(), connect, started)));
    NOTE.set(String::new());
    std::thread::spawn(move || {
        match toggle_audio_connection(&dev.mac, &dev.name, None, connect) {
            ConnectOutcome::Initiated => {
                thread::sleep(std::time::Duration::from_secs(2));
            }
            ConnectOutcome::NotAudio => {
                let msg = if connect {
                    tf!(
                        "«{}» подключается сам, когда включён",
                        "\"{}\" connects by itself when it is on", ar: "يتصل \"{}\" تلقائيًا عند تشغيله",
                        ja: "「{}」は電源が入っていると自動で接続されます",
                        pt: "\"{}\" conecta sozinho quando está ligado",
                        zh: "“{}”开启后会自行连接",
                        es: "«{}» se conecta solo cuando está encendido",
                        de: "„{}“ verbindet sich selbst, wenn eingeschaltet",
                        fr: "« {} » se connecte seul lorsqu’il est allumé",
                        tr: "\"{}\" açıkken kendisi bağlanır",
                        tw: "「{}」開啟後會自行連線", uk: "«{}» підключається автоматично, коли увімкнено", pl: "„{}” łączy się samo, gdy jest włączone",
                        dev.name
                    )
                } else {
                    tf!(
                        "Не удалось отключить «{}»",
                        "Could not disconnect \"{}\"", ar: "تعذر قطع اتصال \"{}\"",
                        ja: "「{}」を切断できませんでした",
                        pt: "Não foi possível desconectar \"{}\"",
                        zh: "无法断开“{}”",
                        es: "No se pudo desconectar «{}»",
                        de: "„{}“ konnte nicht getrennt werden",
                        fr: "Impossible de déconnecter « {} »",
                        tr: "\"{}\" bağlantısı kesilemedi",
                        tw: "無法中斷「{}」的連線", uk: "Не вдалося від'єднати «{}»", pl: "Nie udało się rozłączyć „{}”",
                        dev.name
                    )
                };
                if let Ok(mut slot) = BT_NOTE.lock() {
                    *slot = Some(msg);
                }
            }
            ConnectOutcome::Failed => {
                let msg = if connect {
                    tf!(
                        "Не удалось подключить «{}»",
                        "Could not connect \"{}\"", ar: "تعذر الاتصال بـ\"{}\"",
                        ja: "「{}」に接続できませんでした",
                        pt: "Não foi possível conectar \"{}\"",
                        zh: "无法连接“{}”",
                        es: "No se pudo conectar «{}»",
                        de: "„{}“ konnte nicht verbunden werden",
                        fr: "Impossible de connecter « {} »",
                        tr: "\"{}\" bağlanamadı",
                        tw: "無法連線至「{}」", uk: "Не вдалося підключити «{}»", pl: "Nie udało się połączyć z „{}”",
                        dev.name
                    )
                } else {
                    tf!(
                        "Не удалось отключить «{}»",
                        "Could not disconnect \"{}\"", ar: "تعذر قطع اتصال \"{}\"",
                        ja: "「{}」を切断できませんでした",
                        pt: "Não foi possível desconectar \"{}\"",
                        zh: "无法断开“{}”",
                        es: "No se pudo desconectar «{}»",
                        de: "„{}“ konnte nicht getrennt werden",
                        fr: "Impossible de déconnecter « {} »",
                        tr: "\"{}\" bağlantısı kesilemedi",
                        tw: "無法中斷「{}」的連線", uk: "Не вдалося від'єднати «{}»", pl: "Nie udało się rozłączyć „{}”",
                        dev.name
                    )
                };
                if let Ok(mut slot) = BT_NOTE.lock() {
                    *slot = Some(msg);
                }
            }
        }
        bt_changed();
    });
}

#[cfg(test)]
mod tests {
    use super::{BtDev, bt_rows_for, read_bt};

    fn dev(id: &str, name: &str, connected: bool) -> BtDev {
        BtDev { id: id.into(), name: name.into(), mac: "00112233AABB".into(), connected }
    }

    #[test]
    fn bt_rows_layout_matches_connected_and_paired_sections() {
        let (empty, lbl, h) = bt_rows_for(&[]);
        assert!(empty.is_empty());
        assert_eq!(lbl, None);
        assert_eq!(h, 64 + 70 + 44);

        let (rows, lbl, h) = bt_rows_for(&[dev("1", "Buds", true), dev("2", "Speaker", false), dev("3", "Mouse", false)]);
        assert_eq!(rows, vec![(64, 124), (160, 206), (206, 252)]);
        assert_eq!(lbl, Some(134));
        assert_eq!(h, 252 + 10 + 44);
    }

    #[test]
    #[ignore = "reads live Bluetooth hardware"]
    fn live_read_bt_lists_paired_devices() {
        let snap = read_bt();
        println!("on={:?} devs={:?}", snap.on, snap.devs);
    }
}
