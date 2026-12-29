//! rust-explorer: "Availability status" of cloud files — files on demand.
//!
//! In a cloud sync root (iCloud Photos, iCloud Drive, OneDrive, Yandex Disk and any other Cloud Files API
//! provider) Windows Explorer shows a column with the state of placeholder files. The state comes from the
//! FILE_ATTRIBUTE_* bits the Cloud Files filter driver (cldflt.sys) sets on the file; reading attributes
//! never opens the file, so a cloud-only item is not downloaded.
//!
//! States, as the Cloud Files API defines them (CfGetPlaceholderStateFromAttributeTag):
//!   * cloud-only ("Available when online"): Offline | Unpinned | Recall on data access — only metadata is local;
//!   * local ("Available on this device"): Archive | Reparse point — data is here, may return to the cloud;
//!   * pinned ("Always available on this device"): Archive | Reparse point | Pinned — stays on the device.
//!
//! Everything else (ordinary files and folders) has no availability and shows an empty cell.

use std::{fs, os::windows::{fs::OpenOptionsExt, io::AsRawHandle}, path::Path};
use winrust_common::t;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT};

/// `FSCTL_GET_REPARSE_POINT`: read the reparse tag of a link without following it or hydrating a cloud file.
const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00A8;
const IO_REPARSE_TAG_CLOUD: u32 = 0x9000_001A;
const CLOUD_TAG_MASK: u32 = 0xFFFF_00FF;

pub(crate) const ATTR_REPARSE_POINT: u32 = 0x0000_0400;
pub(crate) const ATTR_OFFLINE: u32 = 0x0000_1000;
pub(crate) const ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
pub(crate) const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
pub(crate) const ATTR_PINNED: u32 = 0x0008_0000;
pub(crate) const ATTR_UNPINNED: u32 = 0x0010_0000;

pub(crate) const NONE: u8 = 0; // ordinary file or folder: the cell is empty
pub(crate) const ONLINE: u8 = 1; // cloud-only: "Available when online"
pub(crate) const LOCAL: u8 = 2; // "Available on this device"
pub(crate) const ALWAYS: u8 = 3; // "Always available on this device"

/// A cloud placeholder with only the reparse bit is indistinguishable from a symlink, junction or mount point
/// by its attributes alone; those must confirm a cloud reparse tag first. `state_at` does that for a real path.
fn classified(attrs: u32, cloud_reparse: bool) -> u8 {
    let placeholder = attrs & (ATTR_REPARSE_POINT | ATTR_OFFLINE | ATTR_RECALL_ON_DATA_ACCESS | ATTR_RECALL_ON_OPEN) != 0;
    if !placeholder { return NONE; }
    if attrs & ATTR_PINNED != 0 { return ALWAYS; }
    if attrs & (ATTR_OFFLINE | ATTR_RECALL_ON_DATA_ACCESS | ATTR_RECALL_ON_OPEN | ATTR_UNPINNED) != 0 { return ONLINE; }
    if attrs & ATTR_REPARSE_POINT != 0 && !cloud_reparse { return NONE; }
    LOCAL
}

/// The availability state from attributes alone (`std::os::windows::fs::MetadataExt::file_attributes`). A reparse
/// point carrying no cloud-only or pinned bits is reported as none here: it may be an ordinary link or junction.
#[cfg(test)]
pub(crate) fn state(attrs: u32) -> u8 { classified(attrs, false) }

/// Whether `tag` is a Cloud Files placeholder tag (`IO_REPARSE_TAG_CLOUD`, `_CLOUD_1..`, `_CLOUD_ROOT`/`_ON_DEMAND`).
fn is_cloud_tag(tag: u32) -> bool { tag & CLOUD_TAG_MASK == IO_REPARSE_TAG_CLOUD }

/// Reads the reparse tag of `path` without following links or recalling cloud content.
fn cloud_reparse(path: &Path) -> bool {
    let Ok(file) = fs::OpenOptions::new().read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
        .open(path) else { return false };
    let mut buf = [0u8; 16 * 1024];
    let mut got = 0u32;
    let ok = unsafe {
        windows_sys::Win32::System::IO::DeviceIoControl(
            file.as_raw_handle(), FSCTL_GET_REPARSE_POINT, std::ptr::null(), 0,
            buf.as_mut_ptr().cast(), buf.len() as u32, &mut got, std::ptr::null_mut(),
        )
    };
    if ok == 0 || got < 4 { return false; }
    is_cloud_tag(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]))
}

/// The availability state for `path`: confirms a cloud reparse tag only for reparse-only placeholder candidates.
/// If the handle or ioctl fails (e.g. access denied), an ordinary local placeholder shows no cell.
pub(crate) fn state_at(path: &Path, attrs: u32) -> u8 {
    let reparse_only = attrs & ATTR_REPARSE_POINT != 0
        && attrs & (ATTR_OFFLINE | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS | ATTR_PINNED | ATTR_UNPINNED) == 0;
    classified(attrs, reparse_only && cloud_reparse(path))
}

/// The column heading, worded as Windows Explorer words it (propsys.dll.mui, "Availability status").
pub(crate) fn label() -> &'static str {
    t!("Состояние доступности", "Availability status",
        ar: "حالة التوفر", ja: "可用性の状態", pt: "Status de disponibilidade", zh: "可用性状态",
        cs: "Stav dostupnosti", es: "Estado de disponibilidad", de: "Verfügbarkeitsstatus",
        fr: "État de disponibilité", tr: "Kullanılabilirlik durumu", tw: "可用性狀態",
        ko: "가용성 상태", uk: "Стан доступності", pl: "Stan dostępności")
}

/// The heading of the availability column: empty on This PC, whose rows are drives.
pub(crate) fn header(drives: bool) -> &'static str {
    if drives { "" } else { label() }
}

/// The cell text, worded as Windows Explorer words it (propsys.dll.mui, "Availability status").
pub(crate) fn text(st: u8) -> &'static str {
    match st {
        ONLINE => t!("Доступно: когда подключен к сети", "Available when online",
            ar: "متاح عند الاتصال بالإنترنت", ja: "オンライン時に使用可能", pt: "Disponível quando online",
            zh: "联机时可用", cs: "Dostupné po připojení k síti", es: "Disponible cuando esté en línea",
            de: "Verfügbar, wenn online", fr: "Disponible en ligne", tr: "Çevrimiçi olduğunda kullanılabilir",
            tw: "線上時可用", ko: "온라인일 때 사용 가능", uk: "Доступно, коли підключено до мережі",
            pl: "Dostępne po połączeniu z Internetem"),
        LOCAL => t!("Доступно на этом устройстве", "Available on this device",
            ar: "متاح على هذا الجهاز", ja: "このデバイスで使用可能", pt: "Disponível neste dispositivo",
            zh: "在此设备上可用", cs: "Dostupné na tomto zařízení", es: "Disponible en este dispositivo",
            de: "Auf diesem Gerät verfügbar", fr: "Disponible sur cet appareil", tr: "Bu cihazda kullanılabilir",
            tw: "在此裝置上可用", ko: "이 장치에서 사용 가능", uk: "Доступно на цьому пристрої",
            pl: "Dostępne na tym urządzeniu"),
        ALWAYS => t!("Всегда доступно на этом устройстве", "Always available on this device",
            ar: "متاح دائمًا على هذا الجهاز", ja: "このデバイスで常に使用可能", pt: "Sempre disponível neste dispositivo",
            zh: "始终在此设备上可用", cs: "Vždy dostupné na tomto zařízení", es: "Siempre disponible en este dispositivo",
            de: "Immer auf diesem Gerät verfügbar", fr: "Toujours disponible sur cet appareil",
            tr: "Bu cihazda her zaman kullanılabilir", tw: "一律在此裝置上可用", ko: "이 장치에서 항상 사용 가능",
            uk: "Завжди доступно на цьому пристрої", pl: "Zawsze dostępne na tym urządzeniu"),
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::{lang, Lang};

    #[test]
    fn states_follow_the_cloud_files_attribute_flags() {
        // iCloud Photos placeholder: Archive | Sparse | Reparse point | Offline | Unpinned | Recall on data access
        assert_eq!(state(0x0050_1620), ONLINE);
        // always available: Archive | Reparse point | Pinned
        assert_eq!(state(0x0008_0420), ALWAYS);
        // available on this device: Archive | Reparse point; only a confirmed cloud reparse tag makes it local
        assert_eq!(state(0x0000_0420), NONE);
        assert_eq!(classified(0x0000_0420, true), LOCAL);
        // a symlink, junction or mount point: Archive | Reparse point with another tag
        assert_eq!(classified(ATTR_REPARSE_POINT, false), NONE);
        // an ordinary file and an ordinary folder have no availability
        assert_eq!(state(0x20), NONE);
        assert_eq!(state(0x20 | 0x10), NONE);
        // recall on open alone is a cloud-only placeholder too
        assert_eq!(state(ATTR_RECALL_ON_OPEN), ONLINE);
    }

    #[test]
    fn cloud_tags_exclude_other_reparse_points() {
        assert!(is_cloud_tag(IO_REPARSE_TAG_CLOUD));
        assert!(is_cloud_tag(0x9000_101A)); // IO_REPARSE_TAG_CLOUD_1 / _CLOUD_ROOT
        assert!(is_cloud_tag(0x9000_A01A)); // IO_REPARSE_TAG_CLOUD_A
        assert!(is_cloud_tag(0x9000_301A)); // IO_REPARSE_TAG_CLOUD_ROOT_ON_DEMAND
        assert!(!is_cloud_tag(0xA000_000C)); // IO_REPARSE_TAG_SYMLINK
        assert!(!is_cloud_tag(0xA000_0003)); // IO_REPARSE_TAG_MOUNT_POINT
        assert!(!is_cloud_tag(0x9000_001C)); // IO_REPARSE_TAG_PROJFS
        assert!(!is_cloud_tag(0x9000_001B));
    }

    #[test]
    fn texts_follow_the_state_and_match_the_language() {
        assert_eq!(text(NONE), "");
        assert!(!label().is_empty());
        assert!(header(true).is_empty() && !header(false).is_empty(), "no availability heading on This PC");
        for st in [ONLINE, LOCAL, ALWAYS] {
            assert!(!text(st).is_empty());
        }
        if matches!(lang!(), Lang::Ru) {
            assert_eq!(text(ONLINE), "Доступно: когда подключен к сети");
            assert_eq!(text(LOCAL), "Доступно на этом устройстве");
            assert_eq!(text(ALWAYS), "Всегда доступно на этом устройстве");
        }
    }
}
