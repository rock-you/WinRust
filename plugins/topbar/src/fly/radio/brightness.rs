use super::*;

/// The screen's brightness as the panel's driver gives it, None when there is no such panel (a desktop monitor).
/// Never WMI: the island asks twice a second.
pub(crate) fn brightness_fast() -> Option<i32> {
    winrust_common::brightness::panel().map(i32::from)
}

/// The internal panel's brightness (driver first, WMI fallback).
pub(in crate::fly) fn read_internal() -> Option<i32> {
    brightness_fast().or_else(|| {
        // no answer from the driver: WMI (some panels only show up there)
        crate::wmi::int(r"root\WMI", "SELECT CurrentBrightness FROM WmiMonitorBrightness", "CurrentBrightness")
    })
}

/// Writes the internal panel (driver first, WMI fallback).
pub(in crate::fly) fn set_internal(v: i32) {
    let b = v.clamp(0, 100) as u8;
    if !winrust_common::brightness::set_panel(b) {
        crate::wmi::set_brightness(b);
    }
}
