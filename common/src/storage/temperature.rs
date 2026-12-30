//! What a disk says about its own temperature: the sensor Windows asks for, else the NVMe health log (some drives answer
//! only one of them: a Kingston Fury Renegade the log, a SATA disk the sensor). Neither needs administrator rights.
use super::{open_device, parse::u32_at, query_property};
use std::{mem::{offset_of, size_of}, ptr};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{IO::DeviceIoControl, Ioctl::*, Power::GetDevicePowerState},
};

const LOG_PAGE_HEALTH: u32 = 2; // NVME_LOG_PAGE_HEALTH_INFO
const LOG_LEN: usize = 512;
/// Where the question for a protocol begins in `STORAGE_PROPERTY_QUERY`, and its answer in `STORAGE_PROTOCOL_DATA_DESCRIPTOR`.
const PROTOCOL_OFF: usize = offset_of!(STORAGE_PROPERTY_QUERY, AdditionalParameters);
const PROTOCOL_LEN: usize = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();

/// °C of `\\.\PhysicalDrive{disk_number}`. `None`: the disk has no sensor (USB sticks, virtual disks), or it is spun
/// down, and then it is not asked, as that could wake it.
pub fn disk_temperature(disk_number: u32) -> Option<f32> {
    let h = open_device(&format!(r"\\.\PhysicalDrive{disk_number}")).ok()?;
    let mut on = 1;
    if unsafe { GetDevicePowerState(h.0, &mut on) } != 0 && on == 0 {
        return None;
    }
    let sensor = query_property(h.0, StorageDeviceTemperatureProperty, 512).ok().and_then(|b| parse_temperature_descriptor(&b));
    sensor.or_else(|| nvme_health_log(h.0).and_then(|b| parse_health_log(&b)))
}

fn nvme_health_log(h: HANDLE) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; PROTOCOL_OFF + PROTOCOL_LEN + LOG_LEN];
    let ask = STORAGE_PROTOCOL_SPECIFIC_DATA {
        ProtocolType: ProtocolTypeNvme,
        DataType: NVMeDataTypeLogPage as u32,
        ProtocolDataRequestValue: LOG_PAGE_HEALTH,
        ProtocolDataOffset: PROTOCOL_LEN as u32,
        ProtocolDataLength: LOG_LEN as u32,
        ..Default::default()
    };
    buf[..4].copy_from_slice(&StorageDeviceProtocolSpecificProperty.to_le_bytes()); // the query type stays 0: standard
    unsafe { ptr::write_unaligned(buf.as_mut_ptr().add(PROTOCOL_OFF) as *mut STORAGE_PROTOCOL_SPECIFIC_DATA, ask) };
    let (len, mut n) = (buf.len() as u32, 0u32);
    let ok = unsafe { DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, buf.as_ptr() as _, len, buf.as_mut_ptr() as _, len, &mut n, ptr::null_mut()) };
    buf.truncate(n as usize);
    (ok != 0).then_some(buf)
}

fn i16_at(buf: &[u8], off: usize) -> Option<i16> {
    buf.get(off..off + 2).map(|b| i16::from_le_bytes([b[0], b[1]]))
}

/// Drives without a sensor answer with a zero or the lowest or highest number there is.
fn plausible(celsius: i32) -> Option<f32> {
    (1..=125).contains(&celsius).then_some(celsius as f32)
}

/// The first sensor of a `STORAGE_TEMPERATURE_DATA_DESCRIPTOR` that says something. The first one is the drive as a whole.
fn parse_temperature_descriptor(buf: &[u8]) -> Option<f32> {
    let count = i16_at(buf, offset_of!(STORAGE_TEMPERATURE_DATA_DESCRIPTOR, InfoCount))? as u16 as usize;
    let first = offset_of!(STORAGE_TEMPERATURE_DATA_DESCRIPTOR, TemperatureInfo) + offset_of!(STORAGE_TEMPERATURE_INFO, Temperature);
    (0..count).map_while(|i| i16_at(buf, first + i * size_of::<STORAGE_TEMPERATURE_INFO>())).find_map(|t| plausible(t as i32))
}

/// The composite temperature of an NVMe health log inside its `STORAGE_PROTOCOL_DATA_DESCRIPTOR`: kelvins, from byte 1.
fn parse_health_log(buf: &[u8]) -> Option<f32> {
    let base = offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, ProtocolSpecificData);
    let log = base + u32_at(buf, base + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataOffset))? as usize;
    plausible(i16_at(buf, log.checked_add(1)?)? as u16 as i32 - 273)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor(temps: &[i16]) -> Vec<u8> {
        let mut b = vec![0u8; 24 + 16 * temps.len()];
        b[12..14].copy_from_slice(&(temps.len() as u16).to_le_bytes());
        for (i, t) in temps.iter().enumerate() {
            b[26 + 16 * i..28 + 16 * i].copy_from_slice(&t.to_le_bytes());
        }
        b
    }

    fn health_log(kelvin: u16) -> Vec<u8> {
        let mut b = vec![0u8; 560];
        b[24..28].copy_from_slice(&40u32.to_le_bytes());
        b[49..51].copy_from_slice(&kelvin.to_le_bytes());
        b
    }

    #[test]
    fn the_first_sensor_that_answers_is_the_temperature() {
        assert_eq!(parse_temperature_descriptor(&descriptor(&[51, 51, 57])), Some(51.0));
        assert_eq!(parse_temperature_descriptor(&descriptor(&[i16::MIN, 0, 44])), Some(44.0));
        assert_eq!(parse_temperature_descriptor(&descriptor(&[i16::MIN, 0, i16::MAX])), None);
        assert_eq!(parse_temperature_descriptor(&descriptor(&[])), None);
    }

    #[test]
    fn a_health_log_is_in_kelvins() {
        assert_eq!(parse_health_log(&health_log(307)), Some(34.0));
        assert_eq!(parse_health_log(&health_log(0)), None);
        assert_eq!(parse_health_log(&health_log(u16::MAX)), None);
    }

    #[test]
    fn short_or_lying_answers_are_no_temperature() {
        let mut more_than_there_is = descriptor(&[i16::MIN]);
        more_than_there_is[12..14].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(parse_temperature_descriptor(&more_than_there_is), None);
        let mut far_away = health_log(307);
        far_away[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(parse_health_log(&far_away), None);
        for n in 0..27 {
            assert_eq!(parse_temperature_descriptor(&descriptor(&[51])[..n]), None);
            assert_eq!(parse_health_log(&health_log(307)[..n]), None);
        }
    }

    /// Prints what the disks of this PC say: `cargo test -p winrust-common disks_of_this_pc -- --nocapture`.
    #[test]
    fn disks_of_this_pc_answer_plausibly_or_not_at_all() {
        for n in 0..16 {
            if let Ok(d) = super::super::probe_physical_disk(n) {
                eprintln!("disk {n} {}: {:?}", d.model.unwrap_or_default(), disk_temperature(n));
            }
        }
        assert_eq!(disk_temperature(9999), None);
    }
}
