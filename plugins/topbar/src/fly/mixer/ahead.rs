//! The apps that play sound, read before the panel is asked for: it opens at its size, with its list.

use super::*;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

thread_local! { static NEXT: RefCell<Option<Receiver<MixerSnapshot>>> = const { RefCell::new(None) }; }

/// The bar has started, or the pointer came to the volume: the panel may be next. One read at a time.
pub(crate) fn prefetch() {
    if FLY.get() == Some(Kind::Mixer) { return; }
    take();
    NEXT.with_borrow_mut(|next| {
        if next.is_some() { return; }
        let known: HashSet<String> = MIXER_ICONS.with_borrow(|m| m.keys().cloned().collect());
        let (tx, rx) = channel();
        let read = move || {
            let (apps, new_icons) = audio::read_snapshot(&known);
            let _ = tx.send(MixerSnapshot { apps, new_icons, devices: None });
        };
        if crate::shared::spawn(read) { *next = Some(rx); }
    });
}

/// Takes what has been read by now. Nothing to take: the list stays as it was.
pub(super) fn take() {
    let got = NEXT.with_borrow_mut(|next| {
        let got = next.as_ref()?.try_recv();
        if !matches!(got, Err(TryRecvError::Empty)) { *next = None; }
        got.ok()
    });
    if let Some(snap) = got { absorb(snap); }
}

#[test]
fn the_panel_opens_with_the_list_that_was_read_ahead() {
    let app = |id| MixerApp { id, pids: vec![], name: format!("app {id}"), exe: String::new(), vol: 50, muted: false };
    let read = |ids: &[u64]| {
        let (tx, rx) = channel();
        let _ = tx.send(MixerSnapshot { apps: ids.iter().map(|&i| app(i)).collect(), new_icons: vec![], devices: None });
        NEXT.set(Some(rx));
    };
    read(&[1, 2, 3]);
    unsafe { on_open() };
    let h = mixer_size().1;
    assert!(MIXER_READY.get() && MIXER_APPS.with_borrow(Vec::len) == 3);
    unsafe { on_close(); on_open() }; // nothing new: as it was
    assert_eq!(mixer_size().1, h);
    read(&[1]);
    unsafe { on_close(); on_open() };
    assert!(mixer_size().1 < h);
    MIXER_APPS.set(Vec::new());
    MIXER_READY.set(false);
}
