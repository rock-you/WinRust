//! Playback, recording and per-program output pages of the volume mixer.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use winrust_common::audio::{self as core_audio, Endpoint, EndpointState, app_out};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::fly) enum Page { #[default] Apps, Output, Input, Route(u64) }

impl Page {
    pub(in crate::fly) fn route(self) -> bool { matches!(self, Self::Route(_)) }
    fn app(self) -> Option<MixerApp> {
        let Self::Route(id) = self else { return None };
        MIXER_APPS.with_borrow(|apps| apps.iter().find(|a| a.id == id && routable(a)).cloned())
    }
}

pub(in crate::fly) fn routable(app: &MixerApp) -> bool { app.id != 0 && !app.exe.is_empty() }

#[derive(Default)]
pub(in crate::fly) struct Snapshot {
    pub rows: Vec<Endpoint>,
    pub failed: bool,
}

thread_local! {
    pub(in crate::fly) static PAGE: Cell<Page> = const { Cell::new(Page::Apps) };
    pub(in crate::fly) static LIST: RefCell<Snapshot> = RefCell::new(Snapshot::default());
    pub(in crate::fly) static CONFIRM: Cell<Option<u64>> = const { Cell::new(None) };
    static SAVED_SCROLL: Cell<i32> = const { Cell::new(0) };
    static WRITE: RefCell<Option<Receiver<bool>>> = const { RefCell::new(None) };
    static FAILED: Cell<bool> = const { Cell::new(false) };
    static LAST: RefCell<[Vec<Endpoint>; 2]> = const { RefCell::new([Vec::new(), Vec::new()]) }; // the outputs and inputs as read last
    static HOLD: Cell<usize> = const { Cell::new(0) }; // rows a page keeps room for until its own are there
}

fn slot(page: Page) -> Option<usize> {
    match page { Page::Output => Some(0), Page::Input => Some(1), _ => None }
}

/// The rows the panel has room for now: a page that is still being read keeps the size of the one before it.
pub(super) fn room() -> usize {
    let n = if PAGE.get() == Page::Apps { MIXER_APPS.with_borrow(Vec::len) } else { LIST.with_borrow(|s| s.rows.len()) };
    if MIXER_READY.get() || n > 0 { n } else { HOLD.get() }
}

pub(super) fn reset() {
    PAGE.set(Page::Apps);
    LIST.set(Snapshot::default());
    CONFIRM.set(None);
    FAILED.set(false);
    SAVED_SCROLL.set(0);
}

pub(super) fn fail() { FAILED.set(true); }
pub(in crate::fly) fn busy() -> bool { WRITE.with_borrow(Option::is_some) }
pub(in crate::fly) fn failed() -> bool { FAILED.get() || LIST.with_borrow(|s| s.failed) }

pub(in crate::fly) fn key(dev: &Endpoint) -> u64 {
    if dev.id.is_empty() { 0 } else { audio::fnv1a_64(&dev.id) }
}

fn live_pids(app: &MixerApp) -> Vec<u32> {
    app.pids.iter().copied().filter(|&pid| pid != 0 && winrust_common::proc::exe_path(pid)
        .is_some_and(|exe| exe.eq_ignore_ascii_case(&app.exe))).collect()
}

/// The empty ID is the explicit "follow system default" choice, only on the app page.
fn rows(mut list: Vec<Endpoint>, route: bool, selected: Option<&str>) -> Vec<Endpoint> {
    // what is not there now is not listed; a device that is switched off is, to be switched on again
    list.retain(|d| matches!(d.state, EndpointState::Active | EndpointState::Disabled));
    // Two identical friendly names must remain distinguishable even after a state change.
    list.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    for group in list.chunk_by_mut(|a, b| a.name == b.name) {
        if group.len() > 1 {
            for (i, d) in group.iter_mut().enumerate() { d.name = format!("{}. {}", i + 1, d.name); }
        }
    }
    if route { list.retain(|d| d.state == EndpointState::Active); }
    list.sort_by_cached_key(|d| (d.state != EndpointState::Active, d.name.to_lowercase(), d.id.clone()));
    if route {
        for d in &mut list { d.default = selected.is_some_and(|s| d.id.eq_ignore_ascii_case(s)); }
        list.insert(0, Endpoint { id: String::new(), name: labels::follow().into(), default: selected.is_none(), state: EndpointState::Active });
    }
    list
}

fn read(page: Page, app: Option<&MixerApp>) -> Option<Snapshot> {
    let _com = audio::ComGuard::enter();
    let devices = core_audio::endpoints(page == Page::Input)?;
    let selected = if page.route() { app_out::chosen(*live_pids(app?).first()?) } else { None };
    Some(Snapshot { rows: rows(devices, page.route(), selected.as_deref()), failed: false })
}

pub(super) fn reader() -> impl FnOnce() -> MixerSnapshot + Send + 'static {
    let page = PAGE.get();
    let app = page.app();
    move || {
        let snapshot = read(page, app.as_ref()).unwrap_or_else(|| Snapshot { failed: true, rows: vec![] });
        MixerSnapshot { apps: vec![], new_icons: vec![], devices: Some(snapshot) }
    }
}

pub(super) fn install(list: Snapshot) {
    if let Some(id) = CONFIRM.get() {
        if !list.rows.iter().any(|d| key(d) == id && d.default && d.state == EndpointState::Active) {
            CONFIRM.set(None);
        }
    }
    if let Some(i) = slot(PAGE.get()).filter(|_| !list.failed) { LAST.with_borrow_mut(|l| l[i].clone_from(&list.rows)); }
    LIST.set(list);
}

pub(super) unsafe fn switch(page: Page) {
    if page == PAGE.get() || (page.route() && page.app().is_none()) { return; }
    if PAGE.get() == Page::Apps { SAVED_SCROLL.set(MIXER_SCROLL.get()); }
    HOLD.set(room());
    PAGE.set(page);
    MIXER_SCROLL.set(if page == Page::Apps { SAVED_SCROLL.get() } else { 0 });
    MIXER_WHEEL_REM.set(0);
    // the devices as they were last: the new list takes their place, and the panel seldom changes its size
    let known = slot(page).map_or_else(Vec::new, |i| LAST.with_borrow(|l| l[i].clone()));
    MIXER_READY.set(!known.is_empty() || page == Page::Apps && MIXER_APPS.with_borrow(|a| !a.is_empty()));
    LIST.set(Snapshot { rows: known, failed: false });
    CONFIRM.set(None);
    FAILED.set(false);
    OVER.set(None);
    refresh_mixer();
    resize_state_panel(FH.get(), Kind::Mixer);
    InvalidateRect(FH.get(), null(), 0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::fly) enum Change { Choose, Enable, Disable }

pub(in crate::fly) fn toggle(d: &Endpoint) -> Option<Change> {
    match d.state {
        EndpointState::Active => Some(Change::Disable),
        EndpointState::Disabled => Some(Change::Enable),
        _ => None,
    }
}

fn allowed(page: Page, d: &Endpoint, action: Change) -> bool {
    match action {
        Change::Choose => d.state == EndpointState::Active && (page.route() || !d.id.is_empty()),
        _ => !page.route() && toggle(d) == Some(action),
    }
}

/// Recheck the endpoint ID, state and target process after a hot-plug or an app exit.
fn apply(page: Page, app: Option<MixerApp>, dev: Endpoint, action: Change) -> bool {
    let _com = audio::ComGuard::enter();
    if !dev.id.is_empty() {
        let Some(live) = core_audio::endpoints(page == Page::Input)
            .and_then(|list| list.into_iter().find(|d| d.id == dev.id)) else { return false };
        if !allowed(page, &live, action) || (action == Change::Disable && !dev.default && live.default) { return false; }
    }
    match action {
        Change::Choose if page.route() => {
            let Some(app) = app else { return false };
            let pids = live_pids(&app);
            let output = (!dev.id.is_empty()).then_some(dev.id.as_str());
            !pids.is_empty() && pids.into_iter().all(|pid| app_out::set(pid, output))
        }
        Change::Choose => core_audio::set_default(&dev.id),
        Change::Enable | Change::Disable => core_audio::set_enabled(&dev.id, action == Change::Enable),
    }
}

pub(super) fn change(id: u64, action: Change) {
    if busy() { return; }
    let page = PAGE.get();
    let Some(dev) = LIST.with_borrow(|s| s.rows.iter().find(|d| key(d) == id).cloned()) else { return };
    if page == Page::Apps || !allowed(page, &dev, action) { return; }
    if action == Change::Disable && dev.default && CONFIRM.take() != Some(id) {
        CONFIRM.set(Some(id));
        return;
    }
    CONFIRM.set(None);
    FAILED.set(false);
    let app = page.app();
    let (tx, rx) = mpsc::channel();
    WRITE.set(Some(rx));
    MIXER_READ.with_borrow_mut(ReadSlot::invalidate);
    if !crate::shared::spawn(move || {
        let _ = tx.send(apply(page, app, dev, action));
        wake_reads(READS_READY);
    }) {
        WRITE.set(None);
        FAILED.set(true);
    }
}

/// The write has its own channel so a device notification cannot discard its result.
pub(super) fn finish_write() -> bool {
    let Some(result) = WRITE.with_borrow(|slot| slot.as_ref().map(Receiver::try_recv)) else { return false };
    if matches!(result, Err(TryRecvError::Empty)) { return false; }
    WRITE.set(None);
    FAILED.set(!matches!(result, Ok(true)));
    refresh_read();
    unsafe { read_volume(); }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use EndpointState::*;

    fn dev(id: &str, state: EndpointState, default: bool) -> Endpoint {
        Endpoint { id: id.into(), name: id.into(), state, default }
    }

    #[test]
    fn device_controls_follow_state_and_never_toggle_in_app_picker() {
        let mut list = rows(vec![dev("c", Missing, false), dev("b", Disabled, false),
            dev("d", Unplugged, false), dev("a", Active, true)], false, None);
        assert_eq!(list.iter().map(|d| d.state).collect::<Vec<_>>(), [Active, Disabled]); // the others are not there
        list.push(dev("c", Missing, false)); // pulled out after it was listed
        for page in [Page::Output, Page::Input] {
            for (i, d) in list.iter().enumerate() {
                assert_eq!(allowed(page, d, Change::Choose), i == 0);
                assert_eq!(allowed(page, d, Change::Disable), i == 0);
                assert_eq!(allowed(page, d, Change::Enable), i == 1);
                assert!(!allowed(Page::Route(42), d, Change::Disable));
                assert!(!allowed(Page::Route(42), d, Change::Enable));
            }
        }
    }

    #[test]
    fn duplicates_keep_the_same_numbers_in_the_app_picker() {
        let mut a = dev("usb-1", Disabled, false);
        let mut b = dev("usb-2", Active, true);
        a.name = "USB".into();
        b.name = "USB".into();
        let list = rows(vec![a.clone(), b.clone()], false, None);
        assert_eq!(list[0].name, "2. USB");
        assert_eq!(list[1].name, "1. USB");
        assert_eq!(rows(vec![b.clone(), a], true, None)[1].name, "2. USB");
        let mut gone = dev("usb-0", Unplugged, false);
        gone.name = "USB".into();
        assert_eq!(rows(vec![gone, b], false, None)[0].name, "USB"); // no number for one that is alone
    }

    #[test]
    fn app_picker_uses_persisted_id_and_offers_reset_even_without_outputs() {
        let source = || vec![dev("speakers", Active, true), dev("headset", Active, false), dev("tv", Disabled, false)];
        let list = rows(source(), true, Some("HEADSET"));
        assert_eq!(list.len(), 3);
        assert_eq!(list.iter().filter(|d| d.default).map(|d| &*d.id).collect::<Vec<_>>(), ["headset"]);
        assert!(!rows(source(), true, Some("gone")).iter().any(|d| d.default));
        let reset = rows(vec![], true, None);
        assert!(reset[0].default && reset[0].id.is_empty());
        assert!(!allowed(Page::Output, &reset[0], Change::Choose));
        assert!(allowed(Page::Route(42), &reset[0], Change::Choose));
    }

    #[test]
    fn switching_pages_and_hotplug_do_not_retarget_a_device_action() {
        let d = dev("recording-1", Active, true);
        reset();
        PAGE.set(Page::Input);
        LIST.set(Snapshot { rows: vec![d.clone()], failed: false });
        change(key(&d), Change::Disable); // arms only
        assert_eq!(CONFIRM.get(), Some(key(&d)));
        assert!(!busy());
        let replacement = dev("recording-2", Active, true);
        install(Snapshot { rows: vec![replacement.clone()], failed: false });
        assert!(CONFIRM.get().is_none());
        change(key(&d), Change::Disable);
        assert!(!busy());
        assert_ne!(key(&replacement), key(&d));
        reset();
        assert_eq!(CONFIRM.get(), None);
    }

    #[test]
    fn device_hit_boxes_stay_separate_and_inside_the_scrolled_card() {
        reset();
        let mut endpoints = vec![dev("a", Active, true), dev("b", Disabled, false), dev("c", Missing, false)];
        for i in 0..8 { endpoints.push(dev(&i.to_string(), Active, false)); }
        LIST.set(Snapshot { rows: endpoints, failed: false });
        PAGE.set(Page::Output);
        for offset in [0, 43, current_metrics().max_scroll] {
            MIXER_SCROLL.set(offset);
            let rs = mixer_rects();
            for tab in [Page::Apps, Page::Input, Page::Output] {
                assert!(rs.iter().any(|(_, a)| *a == Act::MixerPage(tab)));
            }
            for (i, (a, action)) in rs.iter().enumerate() {
                if !matches!(action, Act::Endpoint(..)) { continue; }
                assert!(a.top >= sc(APPS_CARD_TOP) && a.bottom <= sc(APPS_CARD_TOP + current_metrics().apps_h));
                for (b, _) in &rs[i + 1..] {
                    assert!(a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top);
                }
            }
            if offset == 0 {
                assert!(rs.iter().any(|(_, a)| *a == Act::Endpoint(key(&dev("b", Disabled, false)), Change::Enable)));
                assert!(!rs.iter().any(|(_, a)| matches!(a, Act::Endpoint(id, _) if *id == key(&dev("c", Missing, false)))));
            }
        }
        reset();
        MIXER_SCROLL.set(0);
    }
}
