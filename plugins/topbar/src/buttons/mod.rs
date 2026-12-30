//! topbar: the window list, the buttons, their order, layout and hit testing.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(super) static SHELL_EXPLORER: AtomicBool = AtomicBool::new(true); // Explorer is the shell, even without a taskbar of its own
pub(super) static NATIVE_TOAST_HOST: std::sync::atomic::AtomicI8 = std::sync::atomic::AtomicI8::new(-1); // 1/0: there or not, -1: not looked for; Windows 11 ShellExperienceHost/ShellAppRuntime/ShellHost active with ToastEnabled
thread_local! {
    pub(super) static TICK: Cell<u32> = const { Cell::new(0) };
    // hwnd -> (pid, when read, AppUserModelID, icon): the AUMID is a COM call and a host app's icon up to two 40 ms
    // WM_GETICON round trips, too much for every refresh; re-read after META_TTL (apps set both shortly after start)
    pub(super) static META: RefCell<HashMap<usize, (u32, u64, String, HICON)>> = RefCell::new(HashMap::new());
}


mod build;
mod order;
mod status;
mod toast_gate;
mod drag;
mod layout;

pub(crate) use build::{refresh_buttons, in_seen_order, in_seen_order_pairs, mon_id, primary_n};
#[cfg(test)]
pub(crate) use build::by_monitor;
pub(crate) use status::{on_power_broadcast, refresh, refresh_windows, refresh_status, prune_eject_icons};
pub(crate) use status::win_meta;
pub(crate) use toast_gate::{ToastMode, detect_native_toast_host, should_poll_native_toast_host, should_poll_notifs, should_pop_toasts, toast_enabled, toast_mode_from_opt};

/// Reads an already-cached window icon by lower-case AUMID without querying COM or window messages.
pub(crate) fn cached_meta_icon(aumid_lower: &str) -> Option<HICON> {
    META.with_borrow(|m| {
        crate::notify_ui::app_icon::pick_unique(
            m.values()
                .filter(|e| !e.3.is_null() && !e.2.is_empty() && e.2.eq_ignore_ascii_case(aumid_lower))
                .map(|e| e.3),
        )
    })
}
#[cfg(test)]
pub(crate) use status::announce_due;
pub(crate) use drag::{slot_key, compute_widths, glide_frame, slide_x, button_key, key_for_button, save_button_order, reorder_buttons, drag_target};
#[cfg(test)]
pub(crate) use drag::{move_item, drag_slot};
pub(crate) use layout::{layout, layout_with_inset, client_layout, system_center, system_hit, hit};
#[cfg(test)]
use build::note_seen;

/// The window that cycling through a button's windows shows next: the first one while none of them is in front. A pinned
/// app's `wins` are in z-order, which every switch changes: walked like that, only the top two would take turns.
pub(crate) fn next_in_group(wins: &[HWND], fg: HWND) -> Option<HWND> {
    let mut stable = wins.to_vec();
    in_seen_order(&mut stable);
    match stable.iter().position(|&w| w == fg) {
        Some(i) => Some(stable[(i + 1) % stable.len()]),
        None => wins.first().copied(),
    }
}

#[cfg(test)]
mod seen_tests {
    #[test]
    fn cycling_a_button_reaches_every_window_whatever_the_z_order() {
        use super::{HWND, next_in_group};
        let mut z: Vec<HWND> = [1usize, 2, 3].map(|w| w as HWND).to_vec();
        super::build::SEEN.with_borrow_mut(|s| super::note_seen(s, &[1, 2, 3]));
        let mut visited = Vec::new();
        for _ in 0..3 {
            let next = next_in_group(&z, z[0]).unwrap();
            visited.push(next as usize);
            z.retain(|&w| w != next); // a pin lists its windows in z-order: the one just shown comes first
            z.insert(0, next);
        }
        visited.sort();
        assert_eq!(visited, [1, 2, 3]);
        assert_eq!(next_in_group(&z, 9usize as HWND), Some(z[0])); // none of them in front: the most recent one
        assert_eq!(next_in_group(&[], z[0]), None);
    }

    #[test]
    fn a_press_only_becomes_a_drag_after_leaving_its_button() {
        use super::{ButtonDrag, DragButton::Window, sc};
        let mut d = ButtonDrag { button: Window(1), new_instance: false, start_x: 0, start_y: 0, moved: false, grab: 0, cur_x: 0 };
        assert!(d.track(sc(6), 0, || Some(Window(1))).is_none()); // click with horizontal jitter (#1423)
        assert!(d.track(0, sc(6), || Some(Window(1))).is_none());
        assert!(d.track(sc(8), 0, || Some(Window(2))).is_some());
        assert!(d.track(0, 0, || Some(Window(1))).is_some()); // reordering can bring the pressed button back under the pointer
    }

    #[test]
    fn focusing_a_window_does_not_reorder_previews() {
        let mut seen = Vec::new();
        super::note_seen(&mut seen, &[3, 2, 1]);
        super::note_seen(&mut seen, &[1, 4, 3]); // 1 came to the front, 2 closed, 4 is new
        assert_eq!(seen, [1, 3, 4]);
    }
}

// Only permute this app's slots, leaving other programs alone.
pub(crate) fn order_previews(wins: &[HWND]) {
    build::SEEN.with_borrow_mut(|seen| {
        let ids: Vec<_> = wins.iter().map(|w| *w as isize).collect();
        let ordered: Vec<_> = ids.iter().filter(|w| seen.contains(w)).copied().collect();
        for (slot, id) in seen.iter_mut().filter(|w| ids.contains(w)).zip(ordered) { *slot = id; }
    });
}

#[test]
fn port_preview_order_survives_refresh() {
    build::SEEN.set(vec![1, 4, 2, 3]);
    order_previews(&[3 as HWND, 1 as HWND, 2 as HWND]);
    build::SEEN.with_borrow_mut(|s| build::note_seen(s, &[4, 1, 2, 3]));
    assert_eq!(build::SEEN.take(), [3, 4, 1, 2]);
}
