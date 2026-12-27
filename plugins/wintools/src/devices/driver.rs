//! Whose driver a device has, its version and its date, from the driver's key in the registry.
use super::{SET, property};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{SP_DEVINFO_DATA, SPDRP_DRIVER};
use winrust_common::reg;

/// "Microsoft 10.0.26100.1 (2006-06-21)"; empty for a device without a driver.
pub(super) fn line(d: &SP_DEVINFO_DATA) -> String {
    let key = property(SET.get(), d, SPDRP_DRIVER); // {class}\0001
    if key.is_empty() {
        return String::new();
    }
    let key = format!(r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{key}");
    let get = |name: &str| reg::get_text(&key, name).unwrap_or_default();
    joined(&get("ProviderName"), &get("DriverVersion"), &get("DriverDate"))
}

fn joined(maker: &str, version: &str, date: &str) -> String {
    let date = if date.is_empty() { String::new() } else { format!("({})", iso(date)) };
    [maker, version, &date].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

/// Windows keeps it as month-day-year: "6-21-2006".
fn iso(date: &str) -> String {
    let n: Vec<u32> = date.split('-').filter_map(|p| p.parse().ok()).collect();
    if let [month, day, year] = n[..] { format!("{year}-{month:02}-{day:02}") } else { date.into() }
}

#[test]
fn a_driver_is_told_with_what_is_known() {
    assert_eq!(joined("Microsoft", "10.0.26100.1", "6-21-2006"), "Microsoft 10.0.26100.1 (2006-06-21)");
    assert_eq!(joined("", "1.2", ""), "1.2");
    assert_eq!(joined("Acme", "", "soon"), "Acme (soon)");
    assert_eq!(joined("", "", ""), "");
}
