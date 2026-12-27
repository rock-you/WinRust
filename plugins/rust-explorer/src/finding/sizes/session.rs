//! Directory timestamp cache for the classic counter.
use super::*;

/// Folder sizes found this session, by folder path: (the folder's write time ticks when it was walked, its bytes).
/// A tab or folder opened again shows the size at once; a folder whose write time moved is walked again.
static SIZES: OnceLock<Mutex<HashMap<PathBuf, (u64, u64)>>> = OnceLock::new();

pub(super) fn sizes() -> &'static Mutex<HashMap<PathBuf, (u64, u64)>> {
    SIZES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Fills in the folder sizes found earlier this session for the folder rows of `dir` (before they are sorted).
pub(crate) fn fill_known_sizes(dir: &Path, rows: &mut [Row]) {
    let Ok(sizes) = sizes().lock() else { return };
    if sizes.is_empty() { return; }
    for r in rows.iter_mut().filter(|r| r.dir && !r.hdr && r.size == SIZE_UNKNOWN) {
        if let Some(&(then, bytes)) = sizes.get(&crate::exact::row_path(dir, &r.name)) {
            if then == r.time { r.size = bytes; }
        }
    }
}

/// Refresh counts the folders again: a folder's time says nothing about what changed deeper in it. Without automatic
/// sizes the ones asked for by hand stay.
pub(crate) fn forget_sizes() {
    if !auto_sizes_marker().exists() { return; }
    if let Ok(mut sizes) = sizes().lock() { sizes.clear(); }
    cancel_dir_sizes(); // a walk that gave up at its limit counts as under way until then
}

const MAX_KNOWN_SIZES: usize = 10_000;

/// Remembers a folder size that arrived from a walker, with the write time ticks the row was read with.
pub(crate) fn remember_size(path: &Path, time: u64, bytes: u64) {
    // Renames also call this on the UI thread. A directory timestamp alone must never
    // let the next listing skip journal validation, even if the name just changed.
    if time == 0 || smart::enabled() { return; }
    if let Ok(mut sizes) = sizes().lock() {
        if sizes.len() >= MAX_KNOWN_SIZES && !sizes.contains_key(path) { sizes.clear(); }
        sizes.insert(path.to_path_buf(), (time, bytes));
    }
}
