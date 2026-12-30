//! topbar flyouts: built-in Volume Mixer window (master output + per-app sliders).

mod ahead;
mod audio;
pub(in crate::fly) mod context;
mod rename;
pub(in crate::fly) mod devices;
pub(in crate::fly) mod labels;
mod layout;
mod meta;
mod writer;

pub(in crate::fly) use audio::MixerApp;
pub(in crate::fly) use layout::{
    APPS_CARD_TOP, MASTER_CARD_H, MASTER_OUT_H, MASTER_TOP,
    app_row_y, app_slide_rect, clamp_scroll, current_metrics, mixer_rects, mixer_size,
    scrollbar_thumb,
};
pub(crate) use ahead::prefetch;
pub(in crate::fly) use meta::{sound_settings_label, title};

use super::*;

pub(in crate::fly) struct MixerSnapshot {
    devices: Option<devices::Snapshot>,
    pub apps: Vec<MixerApp>,
    pub new_icons: Vec<(String, isize)>,
}

impl Drop for MixerSnapshot {
    fn drop(&mut self) {
        for (_, ic) in self.new_icons.drain(..) {
            if ic != 0 {
                unsafe { DestroyIcon(ic as HICON); }
            }
        }
    }
}

thread_local! {
    pub(in crate::fly) static MIXER_APPS: RefCell<Vec<MixerApp>> = const { RefCell::new(Vec::new()) };
    pub(in crate::fly) static MIXER_READY: Cell<bool> = const { Cell::new(false) };
    pub(in crate::fly) static MIXER_BACK: Cell<bool> = const { Cell::new(false) };
    static MIXER_BACK_NEXT: Cell<bool> = const { Cell::new(false) };
    pub(in crate::fly) static MIXER_SCROLL: Cell<i32> = const { Cell::new(0) };
    static MIXER_WHEEL_REM: Cell<i32> = const { Cell::new(0) };
    pub(in crate::fly) static MIXER_DRAG_ID: Cell<Option<u64>> = const { Cell::new(None) };
    static MIXER_READ: RefCell<ReadSlot<MixerSnapshot>> = const { RefCell::new(ReadSlot::new()) };
    static MIXER_ICONS: RefCell<HashMap<String, HICON>> = RefCell::new(HashMap::new());
}

/// Opens the Volume Mixer flyout (`back`: show the back arrow returning to Quick Settings).
pub(in crate::fly) unsafe fn open(back: bool, bar: Option<HWND>) {
    MIXER_BACK_NEXT.set(back);
    toggle_on(Kind::Mixer, bar);
}

/// Initializes mixer state when `Kind::Mixer` opens.
pub(in crate::fly) unsafe fn on_open() {
    devices::reset();
    MIXER_BACK.set(MIXER_BACK_NEXT.replace(false));
    ahead::take(); // and the list of last time stays: made for an empty one, the panel would grow as it is looked at
    MIXER_READY.set(MIXER_APPS.with_borrow(|a| !a.is_empty()));
    MIXER_SCROLL.set(0);
    MIXER_WHEEL_REM.set(0);
    MIXER_DRAG_ID.set(None);
    read_volume();
}

/// Clears drag/navigation state when the flyout closes.
pub(in crate::fly) unsafe fn on_close() {
    MIXER_DRAG_ID.set(None);
    MIXER_BACK_NEXT.set(false);
    writer::release_cache();
}

/// The icons of apps that are gone go too.
fn drop_old_icons() {
    let used: HashSet<String> = MIXER_APPS.with_borrow(|apps| apps.iter().map(|a| a.exe.to_lowercase()).collect());
    MIXER_ICONS.with_borrow_mut(|m| m.retain(|exe, ic| {
        let keep = used.contains(exe);
        if !keep && !ic.is_null() { unsafe { DestroyIcon(*ic); } }
        keep
    }));
}

/// Cached icon loaded off-thread for an app's executable path (or null when unavailable).
pub(in crate::fly) fn icon_for(exe: &str) -> HICON {
    if exe.is_empty() {
        return null_mut();
    }
    let key = exe.to_lowercase();
    MIXER_ICONS.with_borrow(|m| m.get(&key).copied().unwrap_or(null_mut()))
}

pub(in crate::fly) fn set_requested(want: bool) {
    MIXER_READ.with_borrow_mut(|slot| slot.set_requested(want));
}

pub(in crate::fly) fn request_read() {
    MIXER_READ.with_borrow_mut(ReadSlot::request);
}

pub(in crate::fly) fn refresh_read() {
    MIXER_READ.with_borrow_mut(ReadSlot::refresh);
}

pub(in crate::fly) fn cancel_drag() {
    if MIXER_DRAG_ID.take().is_some() {
        MIXER_READ.with_borrow_mut(ReadSlot::invalidate);
        writer::release_cache();
    }
}

/// Delivers any completed background snapshot and absorbs newly loaded icons.
pub(in crate::fly) fn deliver(generation: u64) -> bool {
    let changed = devices::finish_write();
    let Some(snap) = MIXER_READ.with_borrow_mut(|slot| slot.take(generation)) else { return changed };
    absorb(snap);
    true
}

fn absorb(mut snap: MixerSnapshot) {
    if let Some(list) = snap.devices.take() {
        devices::install(list);
        MIXER_READY.set(true);
        MIXER_SCROLL.set(clamp_scroll(MIXER_SCROLL.get(), current_metrics().max_scroll));
        return;
    }
    MIXER_ICONS.with_borrow_mut(|m| {
        for (exe, raw) in snap.new_icons.drain(..) {
            let ic = raw as HICON;
            if let Some(old) = m.insert(exe, ic) {
                if !old.is_null() && old != ic {
                    unsafe { DestroyIcon(old); }
                }
            }
        }
    });
    let dragged = MIXER_DRAG_ID.get();
    MIXER_APPS.with_borrow_mut(|cur| {
        let mut next = std::mem::take(&mut snap.apps);
        if let Some(id) = dragged {
            if let Some(prev) = cur.iter().find(|a| a.id == id) {
                if let Some(dst) = next.iter_mut().find(|a| a.id == id) {
                    dst.vol = prev.vol;
                    dst.muted = prev.muted;
                }
            }
        }
        *cur = next;
    });
    drop_old_icons();
    MIXER_READY.set(true);
    let m = current_metrics();
    MIXER_SCROLL.set(clamp_scroll(MIXER_SCROLL.get(), m.max_scroll));
}

pub(in crate::fly) fn start_read(generation: u64, wake: impl FnOnce() + Send + 'static) {
    // Wait until queued volume/mute writes finish so a timer poll cannot snap the UI back.
    if writer::busy() || devices::busy() { return; }
    if devices::PAGE.get() != devices::Page::Apps {
        MIXER_READ.with_borrow_mut(|slot| slot.start(generation, devices::reader(), wake));
        return;
    }
    let known: HashSet<String> = MIXER_ICONS.with_borrow(|m| m.keys().cloned().collect());
    MIXER_READ.with_borrow_mut(|slot| {
        slot.start(
            generation,
            move || {
                let (apps, new_icons) = audio::read_snapshot(&known);
                MixerSnapshot { apps, new_icons, devices: None }
            },
            wake,
        );
    });
}

fn slide_app(id: u64, x: i32, rect: RECT) -> bool {
    let span = slider_span(Kind::Mixer, false, rect);
    let cur_vol = MIXER_APPS.with_borrow(|apps| {
        apps.iter().find(|a| a.id == id).map_or(-1, |a| crate::slider::shown_volume((a.vol, a.muted)))
    });
    let (_, write) = crate::slider::volume_at(cur_vol, x, span);
    let Some(v) = write else { return false };
    let pids = MIXER_APPS.with_borrow_mut(|apps| {
        let a = apps.iter_mut().find(|a| a.id == id)?;
        a.vol = v;
        a.muted = v <= 0;
        Some(a.pids.clone())
    });
    if let Some(pids) = pids {
        MIXER_READ.with_borrow_mut(ReadSlot::invalidate);
        writer::set_volume(id, pids, v, v <= 0, true);
    }
    true
}

/// Steps one app's volume by `delta` percentage points (keyboard Left/Right in `panel_keys`).
pub(in crate::fly) fn step_app(id: u64, delta: i32) -> bool {
    let next = MIXER_APPS.with_borrow_mut(|apps| {
        let a = apps.iter_mut().find(|a| a.id == id)?;
        let cur = crate::slider::shown_volume((a.vol, a.muted));
        let v = (cur + delta).clamp(0, 100);
        if v == cur && a.muted == (v <= 0) {
            return None;
        }
        a.vol = v;
        a.muted = v <= 0;
        Some((a.pids.clone(), v))
    });
    if let Some((pids, v)) = next {
        MIXER_READ.with_borrow_mut(ReadSlot::invalidate);
        writer::set_volume(id, pids, v, v <= 0, false);
        return true;
    }
    false
}

/// Handles mixer-specific actions from `run_act`.
pub(in crate::fly) unsafe fn handle_act(a: Act, rect: RECT, x: i32) -> bool {
    match a {
        Act::MixerPage(page) => { devices::switch(page); true }
        Act::Endpoint(id, change) => { devices::change(id, change); true }
        Act::MixerBack => { on_escape(); true }
        Act::MixerOutputs => { devices::switch(devices::Page::Output); true }
        Act::AppMute(id) => {
            let next = MIXER_APPS.with_borrow_mut(|apps| {
                let a = apps.iter_mut().find(|a| a.id == id)?;
                a.muted = !a.muted;
                Some((a.pids.clone(), a.muted))
            });
            if let Some((pids, muted)) = next {
                MIXER_READ.with_borrow_mut(ReadSlot::invalidate);
                writer::set_mute(id, pids, muted);
            }
            true
        }
        Act::AppSlide(id) => {
            DRAG.set(3);
            MIXER_DRAG_ID.set(Some(id));
            SetCapture(FH.get());
            slide_app(id, x, rect);
            true
        }
        _ => false,
    }
}

/// Continues a per-app slider drag on `WM_MOUSEMOVE`, even if the row scrolls out of view.
pub(in crate::fly) fn drag_move(x: i32) -> bool {
    let Some(id) = MIXER_DRAG_ID.get() else { return false };
    let exists = MIXER_APPS.with_borrow(|apps| apps.iter().any(|a| a.id == id));
    exists && slide_app(id, x, app_slide_rect(current_metrics().max_scroll))
}

/// Finishes a per-app slider drag on `WM_LBUTTONUP`.
pub(in crate::fly) fn drag_end() {
    MIXER_DRAG_ID.set(None);
    MIXER_READ.with_borrow_mut(ReadSlot::invalidate);
    writer::release_cache();
}

pub(in crate::fly) unsafe fn wheel(hw: HWND, delta: i16) {
    let mut rem = MIXER_WHEEL_REM.get();
    let px = wheel_scroll_px(&mut rem, delta, 36);
    MIXER_WHEEL_REM.set(rem);
    if px == 0 {
        return;
    }
    let m = current_metrics();
    if m.max_scroll <= 0 {
        return;
    }
    let cur = MIXER_SCROLL.get();
    let next = clamp_scroll(cur.saturating_sub(px), m.max_scroll);
    if next != cur {
        MIXER_SCROLL.set(next);
        InvalidateRect(hw, null(), 0);
    }
}

pub(in crate::fly) unsafe fn touch_pan(hw: HWND, lp: LPARAM) -> bool {
    let Some(dy) = winrust_common::touch::vertical_pan_logical(hw, lp, crate::sc(96).max(96) as u32) else {
        return false;
    };
    let m = current_metrics();
    if dy != 0 && m.max_scroll > 0 {
        let next = clamp_scroll(MIXER_SCROLL.get().saturating_add(dy), m.max_scroll);
        MIXER_SCROLL.set(next);
        InvalidateRect(hw, null(), 0);
    }
    true
}

/// Escape cancels confirmation first, then backs out of a device page and finally the mixer.
pub(in crate::fly) unsafe fn on_escape() -> bool {
    if devices::CONFIRM.take().is_some() { InvalidateRect(FH.get(), null(), 0); }
    else if devices::PAGE.get() != devices::Page::Apps { devices::switch(devices::Page::Apps); }
    else if MIXER_BACK.get() { toggle_on(Kind::Quick, second_bar()); }
    else { return false; }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_mixer_invalidates_stale_snapshot_and_wakes_flyout_window() {
        unsafe {
            let hw = CreateWindowExW(
                WS_EX_NOACTIVATE,
                wide("STATIC").as_ptr(),
                null(),
                WS_POPUP,
                -32000, -32000, 10, 10,
                null_mut(), null_mut(), GetModuleHandleW(null()), null(),
            );
            assert!(!hw.is_null());
            let prev_fly = FLY.replace(Some(Kind::Mixer));
            let prev_target = READ_TARGET.swap(hw as isize, Relaxed);
            let prev_gen = READ_GENERATION.replace(42);
            MIXER_APPS.set(Vec::new());
            MIXER_READY.set(false);

            // Simulate a snapshot queued before the default audio device switched.
            MIXER_READ.with_borrow_mut(|slot| {
                slot.request();
                assert!(slot.start(
                    42,
                    || MixerSnapshot {
                        devices: None,
                        apps: vec![MixerApp { id: 9, pids: vec![9], name: "OldDeviceApp".into(), exe: String::new(), vol: 50, muted: false }],
                        new_icons: Vec::new(),
                    },
                    || {},
                ));
            });

            // Device switches while the read is in flight (or just finished): refresh_mixer must
            // invalidate the stale revision and post READS_READY to the flyout window rather than
            // delivering synchronously on the bar's thread/DPI.
            refresh_mixer();

            let mut msg: MSG = zeroed();
            let got_wake = PeekMessageW(&mut msg, hw, READS_READY, READS_READY, PM_REMOVE) != 0;
            assert!(got_wake, "refresh_mixer must post READS_READY to the flyout window");

            // Even after the pre-switch worker completes, deliver(42) must drop the stale snapshot.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while std::time::Instant::now() < deadline {
                assert!(!deliver(42), "stale pre-switch snapshot must never be delivered");
                if MIXER_READ.with_borrow_mut(|slot| slot.start(42, || MixerSnapshot { apps: Vec::new(), new_icons: Vec::new(), devices: None }, || {})) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(MIXER_APPS.with_borrow(Vec::is_empty));

            // Clean up thread-local and window state.
            MIXER_READ.with_borrow_mut(|slot| *slot = ReadSlot::new());
            FLY.set(prev_fly);
            READ_TARGET.store(prev_target, Relaxed);
            READ_GENERATION.set(prev_gen);
            DestroyWindow(hw);
        }
    }

    #[test]
    fn keyboard_navigation_and_step_app_adjust_volume_and_mute_cleanly() {
        assert!(panel_keys::has(Kind::Mixer));
        MIXER_APPS.set(vec![MixerApp {
            id: 77,
            pids: Vec::new(),
            name: "Player".into(),
            exe: String::new(),
            vol: 4,
            muted: false,
        }]);
        assert!(step_app(77, -5));
        assert_eq!(MIXER_APPS.with_borrow(|a| (a[0].vol, a[0].muted)), (0, true));
        assert!(!step_app(77, -5), "already at 0% muted");
        assert!(step_app(77, 5));
        assert_eq!(MIXER_APPS.with_borrow(|a| (a[0].vol, a[0].muted)), (5, false));
        assert!(step_app(77, 120));
        assert_eq!(MIXER_APPS.with_borrow(|a| (a[0].vol, a[0].muted)), (100, false));
        assert!(!step_app(77, 5), "already at 100%");
        MIXER_APPS.set(Vec::new());
    }
}
