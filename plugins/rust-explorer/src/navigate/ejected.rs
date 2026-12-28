//! A drive that was ejected takes its tabs with it, and the window when all of them were there, as in Windows' Explorer (#3649).
use super::*;
use std::cell::Cell;

pub(crate) const EJECT_TIMER: usize = 22;

/// Drives by letter, bit 0 = A. `media`: only the disc or the card went, the letter stays.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Away { drives: u32, media: u32 }

impl Away {
    fn event(&mut self, removed: bool, mask: u32, media: bool) {
        self.drives &= !mask;
        self.media &= !mask;
        if removed { *(if media { &mut self.media } else { &mut self.drives }) |= mask; }
    }
    /// A letter that is back, or never went (a volume being formatted), does not count.
    fn gone(self, letters: u32) -> u32 { self.media | self.drives & !letters }
}

thread_local! { static AWAY: Cell<Away> = const { Cell::new(Away { drives: 0, media: 0 }) }; }

/// WM_DEVICECHANGE: notes which drives went. A bus reset takes a drive away for a moment, so the tabs wait for the timer.
pub(crate) unsafe fn device_event(h: HWND, wp: WPARAM, lp: LPARAM) { unsafe {
    if !matches!(wp as u32, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE) || lp == 0 { return; }
    if (*(lp as *const DEV_BROADCAST_HDR)).dbch_devicetype != DBT_DEVTYP_VOLUME { return; }
    let v = &*(lp as *const DEV_BROADCAST_VOLUME);
    if v.dbcv_flags & DBTF_NET != 0 { return; } // a share can come back: see `refresh::gone`
    let removed = wp as u32 == DBT_DEVICEREMOVECOMPLETE;
    let mut away = AWAY.get();
    away.event(removed, v.dbcv_unitmask, v.dbcv_flags & DBTF_MEDIA != 0);
    AWAY.set(away);
    if removed { SetTimer(h, EJECT_TIMER, 400, None); }
}}

/// The tabs on the drives of `gone`, last first and the one in front at the very end: no other dead tab is shown meanwhile.
fn dead_tabs(tabs: &[Tab], active: usize, gone: u32) -> Vec<usize> {
    let mut dead: Vec<usize> = (0..tabs.len()).rev().filter(|&i| jobs::drive_slot(&tabs[i].dir).is_some_and(|d| gone >> d & 1 != 0)).collect();
    dead.sort_by_key(|&i| i == active);
    dead
}

/// EJECT_TIMER: closes what showed the drives that are gone. Not under a dialog, a menu, a drag or a name box: then later.
pub(crate) unsafe fn close(h: HWND) { unsafe {
    if IsWindowEnabled(h) == 0 || listing::in_use(ST.with_borrow(|st| st.list)) { return; }
    KillTimer(h, EJECT_TIMER);
    let gone = AWAY.take().gone(windows_sys::Win32::Storage::FileSystem::GetLogicalDrives());
    let (dead, all, active) = ST.with_borrow(|st| (dead_tabs(&st.tabs, st.active, gone), st.tabs.len(), st.active));
    if dead.len() == all { PostMessageW(h, WM_CLOSE, 0, 0); return; }
    let mut front = active;
    for i in dead {
        // the tabs closed before stood behind the ones still to close, except for the one in front
        let at = if i == active { front } else { i };
        if at < front { front -= 1; }
        tab_close_at(h, at);
    }
}}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_counts_once_its_letter_is_gone_and_a_disc_at_once() {
        let (d, e, f) = (1 << 3, 1 << 4, 1 << 5);
        let mut away = Away::default();
        away.event(true, e, false);
        assert_eq!((away.gone(d), away.gone(d | e)), (e, 0)); // still there: a format, a bus reset
        away.event(true, d, true);
        assert_eq!(away.gone(d | e), d);
        away.event(false, d, true); // another disc
        assert_eq!(away.gone(d | e), 0);
        away.event(true, e | f, false);
        assert_eq!(away.gone(d), e | f);
    }

    #[test]
    fn only_tabs_of_the_drive_close_and_the_front_one_last() {
        let tabs = [r"E:\", r"C:\a", r"e:\b", "", r"\\pc\E", r"E:\c.zip\d"].map(|p| Tab::new(p.into()));
        assert_eq!(dead_tabs(&tabs, 2, 1 << 4), [5, 0, 2]);
        assert_eq!(dead_tabs(&tabs, 1, 1 << 4), [5, 2, 0]);
        assert!(dead_tabs(&tabs, 2, 1 << 5).is_empty());
        assert_eq!(dead_tabs(&tabs[..1], 0, 1 << 4).len(), 1); // the only tab: the window closes
    }
}
