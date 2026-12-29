//! Pure storage media classification and Win32 descriptor/extent parsers.
use std::mem::size_of;
use windows_sys::Win32::{
    Storage::FileSystem::{
        BusTypeAta, BusTypeFileBackedVirtual, BusTypeNvme, BusTypeRAID, BusTypeSCM, BusTypeSata, BusTypeScsi,
        BusTypeUsb, BusTypeVirtual,
    },
    System::Ioctl::{DISK_EXTENT, VOLUME_DISK_EXTENTS},
};

pub(super) const MAX_EXTENTS: usize = 256;
pub(super) const BUS_SCSI: i32 = BusTypeScsi;
pub(super) const BUS_ATA: i32 = BusTypeAta;
pub(super) const BUS_USB: i32 = BusTypeUsb;
pub(super) const BUS_RAID: i32 = BusTypeRAID;
pub(super) const BUS_SATA: i32 = BusTypeSata;
pub(super) const BUS_VIRTUAL: i32 = BusTypeVirtual;
pub(super) const BUS_FILE_BACKED_VIRTUAL: i32 = BusTypeFileBackedVirtual;
pub(super) const BUS_NVME: i32 = BusTypeNvme;
pub(super) const BUS_SCM: i32 = BusTypeSCM;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Nvme,
    Ssd,
    Hdd,
    UnknownConservative,
}

impl MediaKind {
    /// Recommended I/O worker count for this media kind given `cpus` logical processors.
    pub fn recommended_workers(self, cpus: usize) -> usize {
        match self {
            Self::Hdd => 1,
            Self::UnknownConservative => cpus.clamp(1, 2),
            Self::Ssd | Self::Nvme => cpus.clamp(1, 8),
        }
    }

    /// Returns the more conservative of two media kinds (HDD > Unknown > SSD > NVMe).
    pub fn conservative(self, other: Self) -> Self {
        let rank = |k| match k { Self::Nvme => 0, Self::Ssd => 1, Self::UnknownConservative => 2, Self::Hdd => 3 };
        if rank(self) >= rank(other) { self } else { other }
    }

    pub fn is_hdd(self) -> bool { self == Self::Hdd }
    pub fn is_ssd(self) -> bool { matches!(self, Self::Ssd | Self::Nvme) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicalDiskProfile {
    pub disk_number: Option<u32>,
    pub media: MediaKind,
    pub bus_type: Option<i32>,
    pub model: Option<String>,
    pub bytes_per_physical_sector: Option<u32>,
    pub max_transfer_length: Option<u32>,
}

impl PhysicalDiskProfile {
    pub fn unknown(disk_number: Option<u32>) -> Self {
        Self { disk_number, media: MediaKind::UnknownConservative, bus_type: None, model: None, bytes_per_physical_sector: None, max_transfer_length: None }
    }

    pub fn recommended_workers(&self, cpus: usize) -> usize {
        self.media.recommended_workers(cpus)
    }
}

pub(super) fn u32_at(buf: &[u8], off: usize) -> Option<u32> {
    buf.get(off..off + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn ascii_field(buf: &[u8], off: u32) -> Option<String> {
    let off = off as usize;
    if off == 0 || off >= buf.len() { return None; }
    let raw = &buf[off..];
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let s: String = raw[..end].iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { ' ' }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

/// Parses `(model, bus_type)` from a `STORAGE_DEVICE_DESCRIPTOR` truncated to `bytes_returned`.
pub fn parse_device_descriptor(buf: &[u8]) -> Option<(Option<String>, i32)> {
    let bus = u32_at(buf, 28)? as i32;
    let product = ascii_field(buf, u32_at(buf, 16)?);
    let vendor = ascii_field(buf, u32_at(buf, 12)?).filter(|v| {
        let lv = v.to_ascii_lowercase();
        !matches!(lv.as_str(), "ata" | "nvme" | "scsi") && !product.as_ref().is_some_and(|p| p.to_ascii_lowercase().contains(&lv))
    });
    let model = match (vendor, product) {
        (Some(v), Some(p)) => Some(format!("{v} {p}")),
        (v, p) => v.or(p),
    };
    Some((model, bus))
}

/// Parses the boolean flag at byte 8 of `DEVICE_SEEK_PENALTY_DESCRIPTOR` or `DEVICE_TRIM_DESCRIPTOR`.
pub fn parse_bool_descriptor(buf: &[u8]) -> Option<bool> {
    buf.get(8).map(|&b| b != 0)
}

/// Parses `BytesPerPhysicalSector` (offset 20) from `STORAGE_ACCESS_ALIGNMENT_DESCRIPTOR`.
pub fn parse_alignment_descriptor(buf: &[u8]) -> Option<u32> {
    u32_at(buf, 20).filter(|&v| v > 0)
}

/// Parses `MaximumTransferLength` (offset 8) from `STORAGE_ADAPTER_DESCRIPTOR`.
pub fn parse_adapter_descriptor(buf: &[u8]) -> Option<u32> {
    u32_at(buf, 8).filter(|&v| v > 0)
}

/// Parses `DiskNumber` entries from a `VOLUME_DISK_EXTENTS` buffer truncated to `bytes_returned`.
pub fn parse_disk_extents(buf: &[u8]) -> Option<Vec<u32>> {
    const EXTENTS_OFF: usize = std::mem::offset_of!(VOLUME_DISK_EXTENTS, Extents);
    const EXTENT_SIZE: usize = size_of::<DISK_EXTENT>();
    let count = u32_at(buf, 0)? as usize;
    let capped = count.min(MAX_EXTENTS);
    let mut out = Vec::with_capacity(capped);
    for i in 0..capped {
        let off = EXTENTS_OFF.checked_add(i.checked_mul(EXTENT_SIZE)?)?;
        if off + EXTENT_SIZE > buf.len() { break; }
        let disk = u32_at(buf, off)?;
        if !out.contains(&disk) { out.push(disk); }
    }
    (!out.is_empty()).then_some(out)
}

/// Pure media classification cascade:
/// 1. `BusTypeNvme` / `BusTypeSCM` -> `Nvme`
/// 2. `SeekPenalty(true)` -> `Hdd`
/// 3. Virtual buses (`BusTypeVirtual` / `BusTypeFileBackedVirtual`) -> `UnknownConservative` (even if Windows reports non-rotational or TRIM, since a VHDX may sit on an HDD)
/// 4. `SeekPenalty(false)` or `Trim(true)` -> `Ssd`
/// 5. Fallback (USB/RAID/unknown without seek penalty) -> `UnknownConservative`
pub fn classify_media(bus_type: Option<i32>, seek_penalty: Option<bool>, trim: Option<bool>) -> MediaKind {
    if matches!(bus_type, Some(BUS_NVME | BUS_SCM)) { return MediaKind::Nvme; }
    if seek_penalty == Some(true) { return MediaKind::Hdd; }
    if matches!(bus_type, Some(BUS_VIRTUAL | BUS_FILE_BACKED_VIRTUAL)) {
        return MediaKind::UnknownConservative;
    }
    if seek_penalty == Some(false) || trim == Some(true) { return MediaKind::Ssd; }
    MediaKind::UnknownConservative
}

/// Human-readable bus name matching Windows storage bus types.
pub fn bus_name(bus_type: i32) -> &'static str {
    match bus_type {
        BUS_NVME => "NVMe",
        BUS_SATA => "SATA",
        BUS_USB => "USB",
        BUS_RAID => "RAID",
        BUS_ATA => "ATA",
        BUS_SCSI => "SCSI",
        BUS_SCM => "SCM",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device_desc(vendor: Option<&[u8]>, product: Option<&[u8]>, bus: i32) -> Vec<u8> {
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

    fn extents_buf(disks: &[u32]) -> Vec<u8> {
        const OFF: usize = std::mem::offset_of!(VOLUME_DISK_EXTENTS, Extents);
        const SZ: usize = size_of::<DISK_EXTENT>();
        let mut b = vec![0u8; OFF + disks.len() * SZ];
        b[0..4].copy_from_slice(&(disks.len() as u32).to_le_bytes());
        for (i, &d) in disks.iter().enumerate() {
            let at = OFF + i * SZ;
            b[at..at + 4].copy_from_slice(&d.to_le_bytes());
        }
        b
    }

    #[test]
    fn classify_media_cascade_and_virtual_guardrails() {
        assert_eq!(classify_media(Some(BUS_NVME), None, None), MediaKind::Nvme);
        assert_eq!(classify_media(Some(BUS_SCM), None, None), MediaKind::Nvme);
        assert_eq!(classify_media(Some(BUS_SATA), Some(true), Some(true)), MediaKind::Hdd);
        assert_eq!(classify_media(Some(BUS_SATA), Some(false), None), MediaKind::Ssd);
        assert_eq!(classify_media(Some(BUS_SATA), None, Some(true)), MediaKind::Ssd);
        assert_eq!(classify_media(Some(BUS_SATA), None, Some(false)), MediaKind::UnknownConservative);
        // Virtual disks (VHDX on HDD) stay conservative unless confirmed HDD, even if Windows reports seek_penalty=false or TRIM
        assert_eq!(classify_media(Some(BUS_FILE_BACKED_VIRTUAL), Some(true), None), MediaKind::Hdd);
        assert_eq!(classify_media(Some(BUS_FILE_BACKED_VIRTUAL), Some(false), Some(true)), MediaKind::UnknownConservative);
        assert_eq!(classify_media(Some(BUS_FILE_BACKED_VIRTUAL), None, Some(true)), MediaKind::UnknownConservative);
        assert_eq!(classify_media(Some(BUS_VIRTUAL), Some(false), None), MediaKind::UnknownConservative);
        assert_eq!(classify_media(Some(BUS_VIRTUAL), None, Some(true)), MediaKind::UnknownConservative);
        // USB/RAID without seek penalty or TRIM stay conservative; USB HDD with seek penalty is HDD
        assert_eq!(classify_media(Some(BUS_USB), None, None), MediaKind::UnknownConservative);
        assert_eq!(classify_media(Some(BUS_RAID), None, None), MediaKind::UnknownConservative);
        assert_eq!(classify_media(Some(BUS_USB), Some(true), None), MediaKind::Hdd);
        assert_eq!(classify_media(Some(BUS_USB), Some(false), None), MediaKind::Ssd);
        assert_eq!(classify_media(None, None, None), MediaKind::UnknownConservative);
        assert_eq!(bus_name(BUS_NVME), "NVMe");
        assert_eq!(bus_name(BUS_SATA), "SATA");
        assert_eq!(bus_name(BUS_USB), "USB");
        assert_eq!(bus_name(BUS_RAID), "RAID");
        assert_eq!(bus_name(BUS_ATA), "ATA");
        assert_eq!(bus_name(BUS_SCSI), "SCSI");
        assert_eq!(bus_name(BUS_SCM), "SCM");
        assert_eq!(bus_name(999), "");
    }

    #[test]
    fn recommended_workers_respects_media_and_cpu_bounds() {
        for cpus in [0, 1, 2, 4, 8, 32] {
            assert_eq!(MediaKind::Hdd.recommended_workers(cpus), 1);
            assert_eq!(MediaKind::UnknownConservative.recommended_workers(cpus), cpus.clamp(1, 2));
            assert_eq!(MediaKind::Ssd.recommended_workers(cpus), cpus.clamp(1, 8));
            assert_eq!(MediaKind::Nvme.recommended_workers(cpus), cpus.clamp(1, 8));
        }
        assert_eq!(PhysicalDiskProfile::unknown(Some(0)).recommended_workers(16), 2);
    }

    #[test]
    fn parse_descriptors_bounds_and_non_utf8_safety() {
        let mut d = device_desc(Some(b"WD\xff\xfe  "), Some(b"Elements\x80 25A3 "), BUS_USB);
        assert_eq!(parse_device_descriptor(&d), Some((Some("WD Elements 25A3".into()), BUS_USB)));
        d[16..20].copy_from_slice(&9999u32.to_le_bytes());
        assert_eq!(parse_device_descriptor(&d), Some((Some("WD".into()), BUS_USB)));
        assert_eq!(parse_device_descriptor(&[0u8; 20]), None);

        assert_eq!(parse_bool_descriptor(&[0; 8]), None);
        assert_eq!(parse_bool_descriptor(&[0, 0, 0, 0, 0, 0, 0, 0, 1]), Some(true));
        assert_eq!(parse_bool_descriptor(&[0, 0, 0, 0, 0, 0, 0, 0, 0]), Some(false));

        let mut align = vec![0u8; 28];
        align[20..24].copy_from_slice(&4096u32.to_le_bytes());
        assert_eq!(parse_alignment_descriptor(&align), Some(4096));
        assert_eq!(parse_alignment_descriptor(&align[..20]), None);

        let mut adapter = vec![0u8; 16];
        adapter[8..12].copy_from_slice(&(131_072u32).to_le_bytes());
        assert_eq!(parse_adapter_descriptor(&adapter), Some(131_072));
        assert_eq!(parse_adapter_descriptor(&adapter[..8]), None);
    }

    #[test]
    fn parse_disk_extents_dedups_and_handles_truncation() {
        assert_eq!(parse_disk_extents(&extents_buf(&[2])), Some(vec![2]));
        assert_eq!(parse_disk_extents(&extents_buf(&[1, 3, 1])), Some(vec![1, 3]));
        assert_eq!(parse_disk_extents(&extents_buf(&[])), None);
        let full = extents_buf(&[4, 5]);
        assert_eq!(parse_disk_extents(&full[..full.len() - 4]), Some(vec![4]));
        assert_eq!(parse_disk_extents(&[0u8; 3]), None);
    }
}
