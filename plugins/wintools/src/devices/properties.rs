//! Windows' own properties window of a device (driver files, resources, power, events).
use super::{SET, selected_dev};
use crate::gui::*;
use std::os::windows::process::CommandExt;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::SetupDiGetDeviceInstanceIdW;

/// The command line after `rundll32.exe`. The id is argv-quoted: it comes from a device descriptor,
/// and a `"` in it must not end the argument early.
fn arguments(id: &str) -> String {
    format!("devmgr.dll,DeviceProperties_RunDLL /DeviceID {}", winrust_common::launch::quoted_arg(id))
}

pub(super) fn open(h: HWND) {
    let Some(d) = selected_dev() else { return };
    let mut id = [0u16; 512]; // MAX_DEVICE_ID_LEN is 200
    let mut n = 0;
    let ok = unsafe { SetupDiGetDeviceInstanceIdW(SET.get(), &d.data, id.as_mut_ptr(), id.len() as u32, &mut n) } != 0;
    let started = if ok {
        let id = String::from_utf16_lossy(&id[..(n as usize).saturating_sub(1)]);
        // with this window's own rights: as administrator the driver can be changed there
        std::process::Command::new(winrust_common::launch::system_program("rundll32.exe")).raw_arg(arguments(&id)).spawn().map(drop)
    } else {
        Err(std::io::Error::last_os_error())
    };
    if let Err(e) = started {
        info(h, &e.to_string());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_id_is_passed_in_quotes() {
        assert_eq!(super::arguments(r"USB\VID_1&PID_2\A B"), r#"devmgr.dll,DeviceProperties_RunDLL /DeviceID "USB\VID_1&PID_2\A B""#);
    }

    #[test]
    fn a_quote_in_the_id_is_escaped_not_an_argument_break() {
        assert_eq!(super::arguments(r#"USB\A"B\C"#), r#"devmgr.dll,DeviceProperties_RunDLL /DeviceID "USB\A\"B\C""#);
    }
}
