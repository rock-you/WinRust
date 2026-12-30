//! Native Windows Explorer ShellBags reader: inherits per-folder view mode, icon size,
//! sort column/direction, and grouping from `HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\BagMRU`
//! and `Bags\{slot}\Shell` for any folder without an explicit WinRust override.

use std::{collections::HashMap, path::Path, sync::OnceLock};
use windows::Win32::System::{
    Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
    Registry::HKEY,
};

use crate::{THUMB_SIZES, listing::Group, viewmode};

mod reg;
use reg::{
    enum_numeric_pidls, enum_subkeys, key_mtime, open_hkcu, open_subkey, pidl_to_path,
    query_binary, query_dword, query_string,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BagView {
    /// `(col, ascending)` where `col` matches `sort_rows` (`0..=3`).
    pub(crate) sort: Option<(usize, bool)>,
    /// `(thumbs, logical_size)` in `folders.txt` convention (`(false, 0)` = Details, `(true, LIST_SIZE)` = List).
    pub(crate) view: Option<(bool, i32)>,
    /// `Some(Some(g))` = explicitly grouped by `g`, `Some(None)` = explicitly ungrouped, `None` = unspecified.
    pub(crate) group: Option<Option<Group>>,
}

const BAG_MRU_ROOT: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\BagMRU";

/// Exact Windows FolderType name -> GUID mapping (mirrors Explorer shell resolution).
fn foldertype_guid(val: &str) -> Option<String> {
    let trimmed = val.trim();
    if trimmed.is_empty() { return None; }
    if trimmed.starts_with('{') { return Some(trimmed.to_ascii_uppercase()); }
    let guid = match trimmed.to_ascii_lowercase().as_str() {
        "generic" => "{5C4F28B5-F869-4E84-8E60-F11DB97C5CC7}",
        "documents" => "{7D49D726-3C21-4F05-99AA-FDC2C9474656}",
        "pictures" => "{B3690E58-E961-423B-B687-386EBFD83239}",
        "music" => "{94D6DDCC-4A68-4175-A374-BD584A510B78}",
        "videos" => "{5FA96407-7E77-483C-AC93-691D05850DE8}",
        "downloads" => "{885A186E-A440-4ADA-812B-DB871B942259}",
        "contacts" => "{DE2B70EC-9BF7-4A93-BD3D-243F7881D492}",
        "storageprovidergeneric" => "{4F01EBC5-2385-41F2-A28E-2C5C91FB56E0}",
        "storageproviderdocuments" => "{DD61BD66-70E8-48DD-9655-65C5E1AAC2D1}",
        "storageproviderpictures" => "{71D642A9-F2B1-42CD-AD92-EB9300C7CC0A}",
        "storageprovidermusic" => "{672ECD7E-AF04-4399-875C-0290845B6247}",
        "storageprovidervideos" => "{51294DA1-D7B1-485B-9E9A-17CFFE33E187}",
        _ => return None,
    };
    Some(guid.to_string())
}

// Little-endian GUID bytes of standard Windows Shell PROPERTYKEY FMTIDs.
const FMTID_STORAGE: [u8; 16] = [0x30, 0xF1, 0x25, 0xB7, 0xEF, 0x47, 0x1A, 0x10, 0xA5, 0xF1, 0x02, 0x60, 0x8C, 0x9E, 0xEB, 0xAC];
const FMTID_SHELLDETAILS: [u8; 16] = [0xA6, 0x6A, 0x63, 0x28, 0x3D, 0x95, 0xD2, 0x11, 0xB5, 0xD6, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0];
const FMTID_ITEMDATE: [u8; 16] = [0xB4, 0x74, 0xDB, 0xF7, 0x87, 0x42, 0x03, 0x41, 0xAF, 0xBA, 0xF1, 0xB1, 0x3D, 0xCD, 0x75, 0xCF];
const FMTID_IMAGEPROPS: [u8; 16] = [0x8F, 0x04, 0x44, 0x64, 0x8B, 0x4C, 0xD1, 0x11, 0x8B, 0x70, 0x08, 0x00, 0x36, 0xB1, 0x1A, 0x03];

/// Maps a Windows Explorer `Sort` binary property blob to `(column_id, ascending)`.
pub(crate) fn parse_sort_blob(blob: &[u8]) -> Option<(usize, bool)> {
    if blob.len() < 44 || !(blob.len() - 20).is_multiple_of(24) { return None; }
    let fmtid: [u8; 16] = blob[20..36].try_into().ok()?;
    let pid = u32::from_le_bytes(blob[36..40].try_into().ok()?);
    let direction = i32::from_le_bytes(blob[40..44].try_into().ok()?);
    let col = match (fmtid, pid) {
        (FMTID_STORAGE, 10) => 0,             // System.ItemNameDisplay
        (FMTID_STORAGE, 14..=16) => 1,        // System.DateModified / DateCreated / DateAccessed
        (FMTID_ITEMDATE, 100) => 1,           // System.ItemDate
        (FMTID_IMAGEPROPS, 13) => 1,          // System.Photo.DateTaken
        (FMTID_STORAGE, 4) => 2,              // System.ItemTypeText
        (FMTID_SHELLDETAILS, 11) => 2,        // System.ItemType
        (FMTID_STORAGE, 12) => 3,             // System.Size
        _ => return None,
    };
    Some((col, direction >= 0))
}

/// Snaps a Windows Explorer `IconSize` (logical pixels) to the nearest `THUMB_SIZES` step.
pub(crate) fn nearest_thumb_size(icon_sz: u32) -> i32 {
    if icon_sz == 0 { return 96; }
    let target = icon_sz.min(256) as i32;
    THUMB_SIZES
        .into_iter()
        .min_by_key(|&s| (s - target).abs())
        .unwrap_or(96)
}

/// Maps Windows ShellBag `LogicalViewMode`, `Mode`, and `IconSize` to `folders.txt` `(thumbs, logical_size)`.
pub(crate) fn map_view(lvm: Option<u32>, mode: Option<u32>, icon_sz: Option<u32>) -> Option<(bool, i32)> {
    let icon_size = || nearest_thumb_size(icon_sz.unwrap_or(96));
    match lvm {
        Some(1) => return Some((false, 0)),                     // Details
        Some(4) => return Some((true, viewmode::LIST_SIZE)),    // List
        Some(3) => return Some((true, icon_size())),            // Icons / Thumbnails
        Some(2) => return Some((true, 48)),                     // Tiles -> Medium icons
        Some(5) => return Some((false, 0)),                     // Content -> Details
        _ => {}
    }
    match mode {
        Some(4) => Some((false, 0)),                            // FVM_DETAILS
        Some(3) => Some((true, viewmode::LIST_SIZE)),           // FVM_LIST
        Some(1 | 5) => Some((true, icon_size())),               // FVM_ICON / FVM_THUMBNAIL
        Some(6) => Some((true, 48)),                            // FVM_TILE
        _ => None,
    }
}

/// Maps Windows ShellBag `GroupView` + `GroupBy` to `Option<Option<Group>>`.
pub(crate) fn map_group(group_view: Option<u32>, group_by: Option<&str>) -> Option<Option<Group>> {
    if group_view == Some(0) {
        return Some(None);
    }
    let raw = group_by.map(str::trim).filter(|s| !s.is_empty());
    match (group_view, raw) {
        (_, Some(s)) if s.eq_ignore_ascii_case("System.Null") => Some(None),
        (Some(1) | None, Some(s)) => {
            let lower = s.to_ascii_lowercase();
            if lower.contains("date") || lower == "system.itemdate" {
                Some(Some(Group::Date))
            } else if lower.contains("itemtype") || lower.contains("fileextension") || lower.contains("kind") {
                Some(Some(Group::Type))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn norm(path: &str) -> String {
    path.trim_end_matches(['\\', '/']).to_lowercase()
}

fn read_active_bag(slot: u32) -> Option<(u64, BagView)> {
    let base = format!(r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\Bags\{slot}\Shell");
    let sh = open_hkcu(&base)?;
    let pref_guid = ["FolderType", "KnownFolderDerivedFolderType", "SniffedFolderType"]
        .into_iter()
        .find_map(|k| query_string(sh.0, k).and_then(|v| foldertype_guid(&v)));

    let mut candidates: Vec<(String, u64, BagView)> = Vec::new();
    for sub in enum_subkeys(sh.0) {
        if !sub.starts_with('{') { continue; }
        let Some(sk) = open_subkey(sh.0, &sub) else { continue };
        let view = map_view(query_dword(sk.0, "LogicalViewMode"), query_dword(sk.0, "Mode"), query_dword(sk.0, "IconSize"));
        let sort = query_binary(sk.0, "Sort").as_deref().and_then(parse_sort_blob);
        let group = map_group(query_dword(sk.0, "GroupView"), query_string(sk.0, "GroupBy").as_deref());
        if view.is_none() && sort.is_none() && group.is_none() { continue; }
        candidates.push((sub.to_ascii_uppercase(), key_mtime(sk.0), BagView { sort, view, group }));
    }

    if candidates.is_empty() { return None; }
    if let Some(ref pref) = pref_guid {
        if let Some((_, mt, bag)) = candidates.iter().find(|(g, _, _)| g == pref) {
            return Some((*mt, *bag));
        }
    }
    candidates.into_iter().max_by_key(|(_, mt, _)| *mt).map(|(_, mt, bag)| (mt, bag))
}

fn walk_bagmru(key: HKEY, prefix_pidl: &[u8], out: &mut Vec<(String, u32, u64)>, depth: usize) {
    if depth > 24 { return; }
    let mru_mt = key_mtime(key);
    if !prefix_pidl.is_empty() {
        if let Some(slot) = query_dword(key, "NodeSlot") {
            if let Some(path) = pidl_to_path(prefix_pidl) {
                out.push((path, slot, mru_mt));
            }
        }
    }
    let children = enum_numeric_pidls(key);
    if children.is_empty() { return; }
    for sub in enum_subkeys(key) {
        let Some(item_pidl) = children.get(&sub) else { continue };
        let Some(child_key) = open_subkey(key, &sub) else { continue };
        let mut next_pidl = Vec::with_capacity(prefix_pidl.len() + item_pidl.len());
        next_pidl.extend_from_slice(prefix_pidl);
        next_pidl.extend_from_slice(item_pidl);
        walk_bagmru(child_key.0, &next_pidl, out, depth + 1);
    }
}

fn load_all() -> HashMap<String, BagView> {
    let mut best: HashMap<String, (u64, u64, BagView)> = HashMap::new();
    unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
    let Some(root) = open_hkcu(BAG_MRU_ROOT) else { return HashMap::new() };
    let mut entries = Vec::new();
    walk_bagmru(root.0, &[], &mut entries, 0);
    let mut slot_cache: HashMap<u32, Option<(u64, BagView)>> = HashMap::new();
    for (path, slot, mru_mt) in entries {
        let Some((bag_mt, bag)) = *slot_cache.entry(slot).or_insert_with(|| read_active_bag(slot)) else { continue };
        let key = norm(&path);
        let replace = best.get(&key).is_none_or(|&(old_bag, old_mru, _)| (bag_mt, mru_mt) > (old_bag, old_mru));
        if replace { best.insert(key, (bag_mt, mru_mt, bag)); }
    }
    best.into_iter().map(|(k, (_, _, b))| (k, b)).collect()
}

static BAGS: OnceLock<HashMap<String, BagView>> = OnceLock::new();

/// Starts loading HKCU ShellBags asynchronously on a background thread at startup so registry + PIDL
/// parsing overlaps with window creation and drive enumeration instead of stalling the UI thread.
pub(crate) fn warmup() {
    if cfg!(test) { return; }
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("shellbags-warmup".into())
            .spawn(load_on_worker);
    });
}

/// Waits for the inherited folder settings before reading rows on a worker.
pub(crate) fn load_on_worker() {
    if !cfg!(test) { let _ = BAGS.get_or_init(load_all); }
}

/// Returns cached settings without waiting for the registry walk on the UI thread.
pub(crate) fn for_dir(dir: &Path) -> Option<BagView> {
    cached_view(&BAGS, dir)
}

fn cached_view(cache: &OnceLock<HashMap<String, BagView>>, dir: &Path) -> Option<BagView> {
    cache.get()?.get(&norm(&dir.to_string_lossy())).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_lookup_does_not_wait_for_shellbags_warmup() {
        use std::{sync::mpsc::channel, time::Duration};

        let dir = Path::new(r"C:\Example");
        let view = BagView { sort: Some((1, false)), view: Some((true, 96)), group: Some(Some(Group::Date)) };
        let cache = OnceLock::new();
        let (started, loading) = channel();
        let (resume, paused) = channel();
        std::thread::scope(|scope| {
            let cache = &cache;
            scope.spawn(move || {
                cache.get_or_init(|| {
                    started.send(()).unwrap();
                    let _ = paused.recv_timeout(Duration::from_secs(5));
                    HashMap::from([(norm(&dir.to_string_lossy()), view)])
                });
            });
            loading.recv().unwrap();
            let during_warmup = cached_view(cache, dir);
            let _ = resume.send(());
            assert_eq!(during_warmup, None);
        });
        assert_eq!(cached_view(&cache, dir), Some(view));
    }

    fn make_sort_blob(fmtid: [u8; 16], pid: u32, dir: i32) -> Vec<u8> {
        let mut b = vec![0u8; 44];
        b[20..36].copy_from_slice(&fmtid);
        b[36..40].copy_from_slice(&pid.to_le_bytes());
        b[40..44].copy_from_slice(&dir.to_le_bytes());
        b
    }

    #[test]
    fn parses_windows_sort_blobs_for_standard_columns() {
        assert_eq!(parse_sort_blob(&make_sort_blob(FMTID_STORAGE, 10, 1)), Some((0, true)));
        assert_eq!(parse_sort_blob(&make_sort_blob(FMTID_STORAGE, 14, -1)), Some((1, false)));
        assert_eq!(parse_sort_blob(&make_sort_blob(FMTID_STORAGE, 15, -1)), Some((1, false)));
        assert_eq!(parse_sort_blob(&make_sort_blob(FMTID_IMAGEPROPS, 13, -1)), Some((1, false)));
        assert_eq!(parse_sort_blob(&make_sort_blob(FMTID_STORAGE, 4, 1)), Some((2, true)));
        assert_eq!(parse_sort_blob(&make_sort_blob(FMTID_STORAGE, 12, -1)), Some((3, false)));
        assert_eq!(parse_sort_blob(&[0u8; 12]), None);
    }

    #[test]
    fn maps_shellbag_views_and_icon_sizes_accurately() {
        assert_eq!(map_view(Some(1), None, None), Some((false, 0)));
        assert_eq!(map_view(Some(4), None, None), Some((true, viewmode::LIST_SIZE)));
        assert_eq!(map_view(Some(3), None, Some(256)), Some((true, 256)));
        assert_eq!(map_view(Some(3), None, Some(96)), Some((true, 96)));
        assert_eq!(map_view(Some(3), None, Some(48)), Some((true, 48)));
        assert_eq!(map_view(Some(3), None, Some(16)), Some((true, 16)));
        assert_eq!(map_view(None, Some(4), None), Some((false, 0)));
        assert_eq!(map_view(None, None, None), None);
    }

    #[test]
    fn maps_shellbag_grouping_modes() {
        assert_eq!(map_group(Some(0), Some("System.DateModified")), Some(None));
        assert_eq!(map_group(Some(1), Some("System.DateModified")), Some(Some(Group::Date)));
        assert_eq!(map_group(Some(1), Some("System.ItemDate")), Some(Some(Group::Date)));
        assert_eq!(map_group(Some(1), Some("System.ItemTypeText")), Some(Some(Group::Type)));
        assert_eq!(map_group(Some(1), Some("System.Null")), Some(None));
        assert_eq!(map_group(None, None), None);
    }
}
