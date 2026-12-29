//! The physical disk behind a drive letter: its model and whether it is an SSD or an HDD. Read-only and without admin:
//! the volume is opened with no access rights (enough for IOCTL_STORAGE_QUERY_PROPERTY), nothing is written.
use std::sync::Mutex;
use windows_sys::Win32::Storage::FileSystem::BusTypeUsb;
use winrust_common::storage::{self, MediaKind};

const BUS_USB: i32 = BusTypeUsb;

/// The model and bus type from a STORAGE_DEVICE_DESCRIPTOR (the bytes DeviceIoControl returned). The vendor is put in
/// front of the product only when it says something: not empty, not a generic "ATA"/"NVMe", not already in the product.
#[cfg(test)]
pub fn parse_device(buf: &[u8]) -> Option<(String, i32)> {
    let (model, bus) = storage::parse_device_descriptor(buf)?;
    Some((model?, bus))
}

/// The flag of a DEVICE_SEEK_PENALTY_DESCRIPTOR / DEVICE_TRIM_DESCRIPTOR (Version, Size, then the BOOLEAN).
#[cfg(test)]
pub fn parse_flag(buf: &[u8]) -> Option<bool> {
    storage::parse_bool_descriptor(buf)
}

fn format_disk(model: Option<String>, bus: Option<i32>, media: MediaKind) -> Option<String> {
    let ssd = match media {
        MediaKind::Nvme | MediaKind::Ssd => Some(true),
        MediaKind::Hdd => Some(false),
        MediaKind::UnknownConservative => None,
    };
    let usb = bus == Some(BUS_USB);
    let kind = match (usb, ssd) {
        (u, Some(s)) => Some(format!("{}{}", if u { "USB " } else { "" }, if s { "SSD" } else { "HDD" })),
        (true, None) => Some("USB".to_string()),
        (false, None) => None,
    };
    match (model, kind) {
        (Some(m), Some(k)) => Some(format!("{m} · {k}")),
        (m, k) => m.or(k),
    }
}

/// What the row shows after the drive letter: "Samsung SSD 990 PRO 2TB · SSD" ("· USB SSD" for a disk on USB), the model
/// or the type alone when only one is known, None when nothing is. `seek`/`trim` are the seek-penalty and trim
/// descriptors, when they were read.
#[cfg(test)]
pub fn describe(device: Option<&[u8]>, seek: Option<&[u8]>, trim: Option<&[u8]>) -> Option<String> {
    let dev = device.and_then(parse_device);
    let bus = dev.as_ref().map(|d| d.1);
    let media = storage::classify_media(bus, seek.and_then(parse_flag), trim.and_then(parse_flag));
    format_disk(dev.map(|d| d.0), bus, media)
}

/// Reads the disk behind `letter` (None: the volume could not be opened or told nothing).
pub fn read(letter: char) -> Option<String> {
    let profile = storage::probe_volume(letter).ok()?;
    format_disk(profile.model, profile.bus_type, profile.media)
}

/// The disks already read, by letter and size (a different disk under the same letter has another size, so it is read
/// again): the page is rebuilt every few seconds on the window's thread.
static SEEN: Mutex<Vec<(char, u64, Option<String>)>> = Mutex::new(Vec::new());

/// `read`, once per drive letter and size for the life of the process.
pub fn text(letter: char, total: u64) -> Option<String> {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, s)) = seen.iter().find(|(l, t, _)| *l == letter && *t == total) {
        return s.clone();
    }
    let s = read(letter);
    seen.retain(|(l, _, _)| *l != letter);
    seen.push((letter, total, s.clone()));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Storage::FileSystem::{BusTypeFileBackedVirtual, BusTypeNvme};
    const BUS_NVME: i32 = BusTypeNvme;

    /// A STORAGE_DEVICE_DESCRIPTOR with the strings after the 40-byte header (offset 0 for a missing one).
    fn desc(vendor: Option<&[u8]>, product: Option<&[u8]>, bus: i32) -> Vec<u8> {
        let mut b = vec![0u8; 40];
        let put = |b: &mut Vec<u8>, at: usize, s: Option<&[u8]>| {
            if let Some(s) = s {
                let off = b.len() as u32;
                b.extend_from_slice(s);
                b.push(0);
                b[at..at + 4].copy_from_slice(&off.to_le_bytes());
            }
        };
        put(&mut b, 12, vendor);
        put(&mut b, 16, product);
        b[28..32].copy_from_slice(&bus.to_le_bytes());
        let n = b.len() as u32;
        b[4..8].copy_from_slice(&n.to_le_bytes());
        b
    }

    fn flag(v: bool) -> Vec<u8> {
        let mut b = vec![0u8; 12];
        b[0] = 12;
        b[4] = 12;
        b[8] = v as u8;
        b
    }

    #[test]
    fn product_alone_with_trailing_spaces() {
        let d = desc(None, Some(b"Samsung SSD 990 PRO 2TB   "), BUS_NVME);
        assert_eq!(parse_device(&d), Some(("Samsung SSD 990 PRO 2TB".into(), BUS_NVME)));
    }

    #[test]
    fn empty_and_generic_vendors_are_dropped() {
        let d = desc(Some(b"        "), Some(b"WDC WD40EFRX-68N32N0"), 11);
        assert_eq!(parse_device(&d).unwrap().0, "WDC WD40EFRX-68N32N0");
        let d = desc(Some(b"ATA     "), Some(b"ST4000DM004-2CV104"), 11);
        assert_eq!(parse_device(&d).unwrap().0, "ST4000DM004-2CV104");
        let d = desc(Some(b"NVMe    "), Some(b"KINGSTON SNV2S1000G"), BUS_NVME);
        assert_eq!(parse_device(&d).unwrap().0, "KINGSTON SNV2S1000G");
    }

    #[test]
    fn vendor_joins_the_product_unless_already_in_it() {
        let d = desc(Some(b"Samsung "), Some(b"SSD 870 EVO 1TB "), 11);
        assert_eq!(parse_device(&d).unwrap().0, "Samsung SSD 870 EVO 1TB");
        let d = desc(Some(b"Samsung"), Some(b"Samsung SSD 870 EVO 1TB"), 11);
        assert_eq!(parse_device(&d).unwrap().0, "Samsung SSD 870 EVO 1TB");
        let d = desc(Some(b"WD      "), Some(b"Elements 25A3   "), BUS_USB);
        assert_eq!(parse_device(&d).unwrap().0, "WD Elements 25A3");
    }

    #[test]
    fn zero_or_bad_offsets_and_short_buffers() {
        assert_eq!(parse_device(&desc(None, None, 11)), None);
        let mut d = desc(None, Some(b"Disk"), 11);
        d[16..20].copy_from_slice(&5000u32.to_le_bytes()); // past the end
        assert_eq!(parse_device(&d), None);
        assert_eq!(parse_device(&[0u8; 20]), None);
        assert_eq!(parse_flag(&[1, 0, 0]), None);
    }

    #[test]
    fn type_from_seek_penalty_then_trim_then_bus() {
        let sata = desc(None, Some(b"Samsung SSD 870 EVO 1TB"), 11);
        let hdd = desc(None, Some(b"ST4000DM004-2CV104"), 11);
        assert_eq!(describe(Some(&sata), Some(&flag(false)), None).as_deref(), Some("Samsung SSD 870 EVO 1TB · SSD"));
        assert_eq!(describe(Some(&hdd), Some(&flag(true)), None).as_deref(), Some("ST4000DM004-2CV104 · HDD"));
        assert_eq!(describe(Some(&sata), None, Some(&flag(true))).as_deref(), Some("Samsung SSD 870 EVO 1TB · SSD"));
        // no TRIM does not prove a hard disk
        assert_eq!(describe(Some(&hdd), None, Some(&flag(false))).as_deref(), Some("ST4000DM004-2CV104"));
        let nvme = desc(None, Some(b"Samsung SSD 990 PRO 2TB"), BUS_NVME);
        assert_eq!(describe(Some(&nvme), None, None).as_deref(), Some("Samsung SSD 990 PRO 2TB · SSD"));
    }

    #[test]
    fn usb_disks_say_so() {
        let stick = desc(Some(b"Acme"), Some(b"Flash Drive 64"), BUS_USB);
        assert_eq!(describe(Some(&stick), None, Some(&flag(true))).as_deref(), Some("Acme Flash Drive 64 · USB SSD"));
        let hdd = desc(Some(b"WD      "), Some(b"Elements 25A3   "), BUS_USB);
        assert_eq!(describe(Some(&hdd), Some(&flag(true)), None).as_deref(), Some("WD Elements 25A3 · USB HDD"));
        assert_eq!(describe(Some(&hdd), None, None).as_deref(), Some("WD Elements 25A3 · USB"));
    }

    #[test]
    fn whatever_is_known_or_nothing() {
        assert_eq!(describe(None, Some(&flag(false)), None).as_deref(), Some("SSD"));
        assert_eq!(describe(None, None, None), None);
        let vhd = desc(Some(b"Msft    "), Some(b"Virtual Disk    "), BusTypeFileBackedVirtual);
        assert_eq!(describe(Some(&vhd), None, None).as_deref(), Some("Msft Virtual Disk"));
    }

    /// Prints what this PC's fixed drives report (read-only): cargo test -p rust-settings -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_fixed_drives() {
        for (l, free, total) in crate::power::drives() {
            println!("{l}: {} free of {}", crate::power::size(free), crate::power::size(total));
            match storage::probe_volume(l) {
                Err(code) => println!("   volume not opened: {code}"),
                Ok(p) => println!("   profile: {p:?}"),
            }
            println!("   row text: {:?}", text(l, total));
        }
    }
}
