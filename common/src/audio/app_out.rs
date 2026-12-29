//! The playback device of one app, as in Windows' own "Volume mixer". Windows keeps the choice for the program, also after a
//! restart. There is no documented API: this is the class behind that page, which other mixers (EarTrumpet) use as well. Only
//! its two methods for a program's device are called, by their place in the vtable.
use std::{ffi::c_void, mem::{transmute, transmute_copy}};
use windows::{
    Win32::{Media::Audio::{eConsole, eMultimedia, eRender}, System::WinRT::RoGetActivationFactory},
    core::{GUID, HRESULT, HSTRING, IUnknown, Interface},
};

/// Set/GetPersistedDefaultAudioEndpoint(this, process, data flow, role, device as an HSTRING)
type Set = unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT;
type Get = unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT;
/// Their places, the same behind both ids below: 3 methods of IUnknown, 3 of IInspectable and 19 others come first. EarTrumpet
/// declares both interfaces that way and SoundSwitch calls 25 and 26 behind either id. Not tried on Windows 10.
const SET: usize = 25;
const GET: usize = 26;

/// The factory with these two methods: the interface has another id on Windows 11 than on Windows 10.
fn policy() -> Option<IUnknown> {
    unsafe {
        let f: IUnknown = RoGetActivationFactory(&HSTRING::from("Windows.Media.Internal.AudioPolicyConfig")).ok()?;
        [0xab3d4648_e242_459f_b02f_541c70306324, 0x2a59116d_6c4f_45e0_a74f_707e3fef9258].into_iter().find_map(|id| {
            let mut p = std::ptr::null_mut();
            f.query(&GUID::from_u128(id), &mut p).is_ok().then(|| IUnknown::from_raw(p))
        })
    }
}

/// `F` must be the type of method `n`.
unsafe fn method<F>(p: &IUnknown, n: usize) -> F {
    unsafe { transmute_copy(&*(*p.as_raw().cast::<*const *const c_void>()).add(n)) }
}

/// The name Windows knows a playback device by here, and back.
fn long_id(id: &str) -> String {
    format!(r"\\?\SWD#MMDEVAPI#{id}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}")
}

fn short_id(long: &str) -> Option<&str> {
    long.strip_prefix(r"\\?\SWD#MMDEVAPI#")?.split('#').next()
}

/// The device chosen for this process's program; None: it follows the default one.
pub fn chosen(pid: u32) -> Option<String> {
    let p = policy()?;
    let mut raw = std::ptr::null_mut();
    let got = unsafe { method::<Get>(&p, GET)(p.as_raw(), pid, eRender.0, eMultimedia.0, &mut raw) };
    got.ok().ok()?;
    let id: HSTRING = unsafe { transmute(raw) }; // ours to free once the call worked; null is the empty string
    short_id(&id.to_string()).map(str::to_string)
}

/// Persist a playback override for this program, or follow the system default with None.
pub fn set(pid: u32, id: Option<&str>) -> bool {
    if pid == 0 { return false; }
    let Some(p) = policy() else { return false };
    let dev = id.map(|id| HSTRING::from(long_id(id))).unwrap_or_default();
    // the string is only lent for the calls
    [eConsole, eMultimedia].iter().all(|role| unsafe { method::<Set>(&p, SET)(p.as_raw(), pid, eRender.0, role.0, transmute_copy(&dev)).is_ok() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_keeps_its_id_through_the_long_name() {
        let id = "{0.0.0.00000000}.{6a4bd4a1-0e2f-4a3c-9a55-2f1d1c6a7b10}";
        assert_eq!(short_id(&long_id(id)), Some(id));
        assert_eq!(short_id(""), None);
    }
}
