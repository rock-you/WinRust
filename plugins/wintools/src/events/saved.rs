//! A log saved as .evtx, opened next to the channels.
use super::{ctl_h, load};
use crate::gui::*;

/// A saved log stands in the box with its path. The names of channels have no backslash.
pub(super) fn is_file(log: &str) -> bool {
    log.contains('\\')
}

/// Puts a saved log in the box, once, and shows it.
pub(super) fn open_saved(h: HWND, file: &std::path::Path) {
    let Ok(file) = std::path::absolute(file) else { return };
    let (boxed, name) = (ctl_h(0), w(&file.to_string_lossy()));
    let had = send(boxed, CB_FINDSTRINGEXACT, usize::MAX, name.as_ptr() as isize);
    let at = if had >= 0 { had } else { send(boxed, CB_ADDSTRING, 0, name.as_ptr() as isize) };
    send(boxed, CB_SETCURSEL, at as usize, 0);
    load(h);
}

pub(super) fn ask(h: HWND) {
    if let Some(file) = open_file(h, "*.evtx|*.evtx|") {
        open_saved(h, &file);
    }
}

#[test]
fn a_path_is_not_a_channel() {
    assert!(is_file(r"C:\logs\old.evtx") && is_file(r"\\srv\logs\old.evtx"));
    assert!(!is_file("System") && !is_file("Microsoft-Windows-Kernel-Power/Thermal-Operational"));
}
