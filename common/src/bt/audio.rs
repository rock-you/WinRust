//! Core Audio + Kernel Streaming Bluetooth endpoint discovery and connect / disconnect (#768).

use std::collections::HashSet;
use std::time::Duration;
use windows::{
    Win32::{
        Devices::FunctionDiscovery::{PKEY_Device_ContainerId, PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName},
        Media::{
            Audio::{
                DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATEMASK_ALL, IDeviceTopology, IMMDevice,
                IMMDeviceEnumerator, IPart, MMDeviceEnumerator, eAll,
            },
            KernelStreaming::{IKsControl, KSIDENTIFIER, KSIDENTIFIER_0_0},
        },
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ,
            StructuredStorage::PropVariantToGUID,
        },
    },
    core::{GUID, Interface, PCWSTR},
};

use super::{AudioEndpoint, ConnectOutcome, connect_outcome, is_bt_audio_topo, match_endpoints, service};

const KSPROPSETID_BT_AUDIO: GUID = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
const KSPROPERTY_ONESHOT_RECONNECT: u32 = 0;
const KSPROPERTY_ONESHOT_DISCONNECT: u32 = 1;
const KSPROPERTY_TYPE_GET: u32 = 1;

fn enumerate_endpoints(all: &IMMDeviceEnumerator, state: DEVICE_STATE) -> Vec<AudioEndpoint> {
    let mut out = Vec::new();
    let Ok(ends) = (unsafe { all.EnumAudioEndpoints(eAll, state) }) else { return out };
    let count = unsafe { ends.GetCount() }.unwrap_or(0);
    for i in 0..count {
        let Ok(end) = (unsafe { ends.Item(i) }) else { continue };
        let (friendly_name, interface_name, container_id) = read_endpoint_props(&end);
        for dev_id in connected_topo_ids(&end) {
            out.push(AudioEndpoint {
                dev_id,
                friendly_name: friendly_name.clone(),
                interface_name: interface_name.clone(),
                container_id,
            });
        }
    }
    out
}

fn read_endpoint_props(end: &IMMDevice) -> (String, String, Option<u128>) {
    let Ok(store) = (unsafe { end.OpenPropertyStore(STGM_READ) }) else {
        return (String::new(), String::new(), None);
    };
    let friendly = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }
        .map(|v| v.to_string())
        .unwrap_or_default();
    let iface = unsafe { store.GetValue(&PKEY_DeviceInterface_FriendlyName) }
        .map(|v| v.to_string())
        .unwrap_or_default();
    let cid = unsafe { store.GetValue(&PKEY_Device_ContainerId) }
        .ok()
        .and_then(|v| unsafe { PropVariantToGUID(&v) }.ok())
        .map(|g| g.to_u128())
        .filter(|&u| u != 0);
    (friendly, iface, cid)
}

fn connected_topo_ids(end: &IMMDevice) -> Vec<String> {
    let mut ids = Vec::new();
    let Ok(topology) = (unsafe { end.Activate::<IDeviceTopology>(CLSCTX_ALL, None) }) else {
        return ids;
    };
    let count = unsafe { topology.GetConnectorCount() }.unwrap_or(0);
    for c in 0..count {
        let dev_id = (|| -> windows::core::Result<String> {
            unsafe {
                let filter: IPart = topology.GetConnector(c)?.GetConnectedTo()?.cast()?;
                let id_pwstr = filter.GetTopologyObject()?.GetDeviceId()?;
                let s = id_pwstr.to_string().unwrap_or_default();
                CoTaskMemFree(Some(id_pwstr.0 as _));
                Ok(s)
            }
        })();
        if let Ok(id) = dev_id
            && !id.is_empty()
            && !ids.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&id))
        {
            ids.push(id);
        }
    }
    ids
}

/// Returns active Bluetooth audio endpoints with friendly name, interface name, container ID, and topology device ID.
pub fn active_audio_endpoints() -> Vec<AudioEndpoint> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(all) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return Vec::new();
        };
        enumerate_endpoints(&all, DEVICE_STATE_ACTIVE)
            .into_iter()
            .filter(|ep| is_bt_audio_topo(&ep.dev_id))
            .collect()
    }
}

fn send_ks_bt_audio(all: &IMMDeviceEnumerator, dev_id: &str, connect: bool) -> bool {
    let wide: Vec<u16> = dev_id.encode_utf16().chain([0]).collect();
    unsafe {
        let Ok(driver) = all.GetDevice(PCWSTR(wide.as_ptr())) else { return false };
        let Ok(control) = driver.Activate::<IKsControl>(CLSCTX_ALL, None) else { return false };
        let mut property = KSIDENTIFIER::default();
        property.Anonymous.Anonymous = KSIDENTIFIER_0_0 {
            Set: KSPROPSETID_BT_AUDIO,
            Id: if connect { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT },
            Flags: KSPROPERTY_TYPE_GET,
        };
        let mut got = 0u32;
        control
            .KsProperty(&property, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut got)
            .is_ok()
    }
}

fn try_ks_on_matches(all: &IMMDeviceEnumerator, mac: &str, name: &str, container_id: Option<u128>, connect: bool) -> (usize, usize) {
    let eps = enumerate_endpoints(all, DEVICE_STATE(DEVICE_STATEMASK_ALL));
    let matched = match_endpoints(&eps, mac, name, container_id);
    let mut seen = HashSet::new();
    let mut accepted = 0usize;
    for &idx in &matched {
        let dev_id = &eps[idx].dev_id;
        if seen.insert(dev_id.to_ascii_lowercase()) && send_ks_bt_audio(all, dev_id, connect) {
            accepted += 1;
        }
    }
    (matched.len(), accepted)
}

/// Asks Windows to connect or disconnect a paired Bluetooth device:
/// 1. Sends `KSPROPSETID_BtAudio` to endpoints matched by container ID / MAC (falling back to exact BT name).
/// 2. On connect, if no filter accepted the request, enables missing A2DP/HFP/HSP services via `bluetoothapis.dll`,
///    waits briefly for Windows to bind audio endpoints, and retries `KSPROPERTY_ONESHOT_RECONNECT`.
/// 3. On disconnect, follows up with `IOCTL_BTH_DISCONNECT_DEVICE` (tearing down lingering AVRCP/HFP/non-audio ACL
///    links), falling back to disabling installed A2DP/HFP/HSP services only when both KS and the IOCTL fail.
pub fn toggle_audio_connection(mac: &str, name: &str, container_id: Option<u128>, connect: bool) -> ConnectOutcome {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let enumerator = unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
    let (mut matched, mut accepted) = enumerator
        .as_ref()
        .map(|all| try_ks_on_matches(all, mac, name, container_id, connect))
        .unwrap_or((0, 0));

    let mut fallback_ok = false;
    if connect && accepted == 0 && service::enable_audio_services(mac) {
        fallback_ok = true;
        std::thread::sleep(Duration::from_millis(350));
        if let Some(all) = enumerator.as_ref() {
            let (m2, a2) = try_ks_on_matches(all, mac, name, container_id, true);
            matched = matched.max(m2);
            accepted += a2;
        }
    } else if !connect {
        fallback_ok = service::disconnect_device(mac, accepted == 0);
    }
    connect_outcome(matched, accepted, fallback_ok)
}
