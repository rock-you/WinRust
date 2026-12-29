//! topbar: re-scan of the TaskBar pin folder while the bar runs. A change made outside the bar (Explorer
//! pinning, a script, an installer) reaches the buttons without a restart of the bar; the startup load alone
//! left them stale for as long as the bar ran.
//!
//! The bar's own pin edits (menu pin/unpin, drag) also change the folder and therefore trigger one redundant
//! full reload within the next 5 s; accepted as once-per-user-action rather than threading the signature
//! through every edit path.

use super::*;

/// One entry of the folder as (name, size, modified nanos since the epoch): the signature a change is judged by.
type Sig = Vec<(String, u64, u64)>;

/// The folder contents, or `None` when the folder cannot be read at all (missing, locked, renamed): a change
/// must not be judged against an empty signature, or a transient failure would wipe every pin button.
fn signature(dir: &std::path::Path) -> Option<Sig> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut out: Sig = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((
                e.file_name().to_string_lossy().to_lowercase(),
                m.len(),
                m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64,
            ))
        })
        .collect();
    out.sort();
    Some(out)
}

/// Whether the folder contents differ: an entry added, removed or rewritten.
pub(crate) fn changed(old: &Sig, new: &Sig) -> bool {
    old != new
}

thread_local! {
    static LAST: std::cell::RefCell<Option<Sig>> = const { std::cell::RefCell::new(None) };
}

/// Start the watcher from the pins just loaded, so a change in the first seconds after startup is judged
/// against the folder as it was then, not absorbed as the baseline.
pub(crate) fn seed() {
    LAST.with(|last| *last.borrow_mut() = signature(&pin_dir()));
}

/// Called from the bar's 1 s tick: reloads the pins when the TaskBar folder changed since the last look.
pub(crate) fn rescan_if_changed() {
    let Some(new) = signature(&pin_dir()) else { return };
    let old = LAST.with(|last| last.borrow_mut().replace(new.clone()));
    if let Some(old) = old {
        if changed(&old, &new) {
            unsafe { load_pins(); }
            crate::buttons::refresh_buttons();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_removed_or_rewritten_entry_counts_as_changed() {
        let a = vec![("x.lnk".to_string(), 1u64, 2u64)];
        assert!(changed(&a, &vec![("x.lnk".to_string(), 1u64, 3u64)]), "rewritten");
        assert!(changed(&a, &Vec::new()), "removed");
        assert!(changed(&a, &vec![("y.lnk".to_string(), 1u64, 2u64)]), "added");
        assert!(!changed(&a, &vec![("x.lnk".to_string(), 1u64, 2u64)]));
    }

    #[test]
    fn an_unreadable_folder_is_no_change() {
        assert!(signature(std::path::Path::new(r"Z:\no\such\folder")).is_none());
    }
}
