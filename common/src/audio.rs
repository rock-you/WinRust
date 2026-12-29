//! Core Audio endpoint selection shared by Settings and the bar. The caller initializes COM.
#![allow(non_snake_case)] // the method names of the COM interface below
pub mod app_out;
pub mod name;
use std::ffi::c_void;
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE_ACTIVE, EDataFlow, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
            IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eAll, eCapture, eCommunications, eConsole, eMultimedia, eRender,
        },
        System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ},
    },
    core::{GUID, HRESULT, Interface, PCWSTR},
};

fn enumerator() -> Option<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() }
}

pub fn default_device(mic: bool) -> Option<IMMDevice> {
    unsafe { enumerator()?.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole).ok() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointState { Active, Disabled, Unplugged, Missing }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub state: EndpointState,
}

fn endpoint_state(state: windows::Win32::Media::Audio::DEVICE_STATE) -> EndpointState {
    use windows::Win32::Media::Audio::{DEVICE_STATE_DISABLED, DEVICE_STATE_UNPLUGGED};
    if state == DEVICE_STATE_ACTIVE { EndpointState::Active }
    else if state == DEVICE_STATE_DISABLED { EndpointState::Disabled }
    else if state == DEVICE_STATE_UNPLUGGED { EndpointState::Unplugged }
    else { EndpointState::Missing }
}

/// All endpoints for the mixer, including those hidden from the active-device picker.
pub fn endpoints(mic: bool) -> Option<Vec<Endpoint>> {
    use windows::Win32::Media::Audio::{DEVICE_STATE, DEVICE_STATEMASK_ALL};
    let e = enumerator()?;
    let flow = if mic { eCapture } else { eRender };
    let cur = unsafe { e.GetDefaultAudioEndpoint(flow, eConsole).ok() }.and_then(|d| dev_id(&d));
    let col = unsafe { e.EnumAudioEndpoints(flow, DEVICE_STATE(DEVICE_STATEMASK_ALL)).ok()? };
    let mut list = Vec::new();
    for i in 0..unsafe { col.GetCount().ok()? } {
        let Ok(d) = (unsafe { col.Item(i) }) else { continue };
        let Some(id) = dev_id(&d) else { continue };
        let Ok(state) = (unsafe { d.GetState() }) else { continue };
        list.push(Endpoint { default: Some(&id) == cur.as_ref(), name: dev_name(&d), id, state: endpoint_state(state) });
    }
    Some(list)
}

/// Change only the Windows Sound control panel's endpoint visibility. Never disable the hardware.
pub fn set_enabled(id: &str, enabled: bool) -> bool {
    let Ok(pc) = (unsafe { CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }) else { return false };
    let w: Vec<u16> = id.encode_utf16().chain([0]).collect();
    unsafe { pc.SetEndpointVisibility(PCWSTR(w.as_ptr()), i32::from(enabled)).is_ok() }
}

pub struct Dev {
    pub id: String,
    pub name: String,
    pub default: bool,
}

pub fn dev_id(d: &IMMDevice) -> Option<String> {
    unsafe {
        let p = d.GetId().ok()?;
        let id = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        id
    }
}

pub fn dev_name(d: &IMMDevice) -> String {
    unsafe {
        let name = d.OpenPropertyStore(STGM_READ).ok().and_then(|s| s.GetValue(&PKEY_Device_FriendlyName).ok()).map(|v| v.to_string()).filter(|s| !s.is_empty());
        name.unwrap_or_else(|| dev_id(d).unwrap_or_default())
    }
}

/// The active playback (or recording) devices; the one Windows uses by default is flagged.
pub fn devices(mic: bool) -> Vec<Dev> {
    let Some(e) = enumerator() else { return vec![] };
    let flow: EDataFlow = if mic { eCapture } else { eRender };
    let cur = unsafe { e.GetDefaultAudioEndpoint(flow, eConsole).ok() }.and_then(|d| dev_id(&d));
    let Ok(col) = (unsafe { e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }) else { return vec![] };
    (0..unsafe { col.GetCount() }.unwrap_or(0)).filter_map(|i| unsafe { col.Item(i).ok() }).filter_map(|d| dev_id(&d).map(|id| Dev { default: Some(&id) == cur.as_ref(), name: dev_name(&d), id })).collect()
}

/// The default device's name ("—" without one).
pub fn default_name(mic: bool) -> String {
    default_device(mic).map_or("—".into(), |d| dev_name(&d))
}

/// Audio sessions on a single endpoint (caller initializes COM).
pub fn sessions_of(dev: Option<IMMDevice>) -> Vec<IAudioSessionControl2> {
    unsafe {
        let Some(mgr) = dev.and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()) else { return vec![] };
        let Ok(list) = mgr.GetSessionEnumerator() else { return vec![] };
        (0..list.GetCount().unwrap_or(0))
            .filter_map(|i| list.GetSession(i).ok())
            .filter_map(|s| s.cast::<IAudioSessionControl2>().ok())
            .collect()
    }
}

/// Active render endpoints' sessions, default playback device first, tagged with whether each belongs to `default`.
pub fn render_sessions(default: Option<IMMDevice>) -> Vec<(bool, IAudioSessionControl2)> {
    let used = default.as_ref().and_then(dev_id);
    let mut out: Vec<(bool, IAudioSessionControl2)> = sessions_of(default).into_iter().map(|s| (true, s)).collect();
    let Some(en) = enumerator() else { return out };
    let Ok(all) = (unsafe { en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }) else { return out };
    for i in 0..unsafe { all.GetCount() }.unwrap_or(0) {
        let Ok(dev) = (unsafe { all.Item(i) }) else { continue };
        if dev_id(&dev) != used {
            out.extend(sessions_of(Some(dev)).into_iter().map(|s| (false, s)));
        }
    }
    out
}

/// Live (non-expired) `ISimpleAudioVolume` handles in `sessions` matching `pids` (`0` = System sounds on the default device).
pub fn filter_app_volumes(sessions: &[(bool, IAudioSessionControl2)], pids: &[u32]) -> Vec<ISimpleAudioVolume> {
    let wants_sys = pids.contains(&0);
    sessions
        .iter()
        .filter(|(on_default, s)| {
            if unsafe { s.GetState() }.ok() == Some(AudioSessionStateExpired) {
                return false;
            }
            let sys = unsafe { s.IsSystemSoundsSession() }.0 == 0;
            if sys { wants_sys && *on_default } else { unsafe { s.GetProcessId() }.ok().is_some_and(|p| pids.contains(&p)) }
        })
        .filter_map(|(_, s)| s.cast::<ISimpleAudioVolume>().ok())
        .collect()
}

/// Live (non-expired) `ISimpleAudioVolume` handles for `pids` (`0` = System sounds on the default playback device).
pub fn app_volumes(pids: &[u32]) -> Vec<ISimpleAudioVolume> {
    let list: Vec<(bool, IAudioSessionControl2)> = if pids == [0] {
        sessions_of(default_device(false)).into_iter().map(|s| (true, s)).collect()
    } else {
        render_sessions(default_device(false))
    };
    filter_app_volumes(&list, pids)
}

/// The processes that play or record sound now, on any device. None: Windows did not say. For a thread of its own: it initializes COM.
pub fn playing() -> Option<std::collections::HashSet<u32>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED); // again on every call: harmless
        let devices = enumerator()?.EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE).ok()?;
        let mut pids = std::collections::HashSet::new();
        for d in 0..devices.GetCount().ok()? {
            let sessions = devices.Item(d).ok()?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()?.GetSessionEnumerator().ok()?;
            for i in 0..sessions.GetCount().ok()? {
                let Ok(s) = sessions.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
                if s.GetState() == Ok(AudioSessionStateActive) {
                    pids.extend(s.GetProcessId().ok());
                }
            }
        }
        Some(pids)
    }
}

// The system's own switch of the default device. It has no documented API: this is the COM class Windows' sound panel and every
// third-party switcher use (PolicyConfigClient); we use SetDefaultEndpoint, SetEndpointVisibility and SetPropertyValue. The other methods
// keep the vtable in place.
#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows::core::IUnknown {
    fn GetMixFormat(&self, dev: PCWSTR, fmt: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, dev: PCWSTR, default: i32, fmt: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, dev: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, dev: PCWSTR, a: *mut c_void, b: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, dev: PCWSTR, default: i32, a: *mut i64, b: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, dev: PCWSTR, a: *mut i64) -> HRESULT;
    fn GetShareMode(&self, dev: PCWSTR, m: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, dev: PCWSTR, m: *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, dev: PCWSTR, fx: i32, key: *const c_void, v: *mut c_void) -> HRESULT;
    fn SetPropertyValue(&self, dev: PCWSTR, fx: i32, key: *const c_void, v: *mut c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, dev: PCWSTR, role: i32) -> HRESULT;
    fn SetEndpointVisibility(&self, dev: PCWSTR, visible: i32) -> HRESULT;
}

const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// Makes `id` (from `devices`) the default for every role (apps, media, calls).
pub fn set_default(id: &str) -> bool {
    unsafe {
        let Ok(pc) = CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) else { return false };
        let w: Vec<u16> = id.encode_utf16().chain([0]).collect();
        [eConsole, eMultimedia, eCommunications].iter().all(|r| pc.SetDefaultEndpoint(PCWSTR(w.as_ptr()), r.0).is_ok())
    }
}
