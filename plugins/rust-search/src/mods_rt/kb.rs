//! Pure keyboard-expansion state machine and bounded non-blocking queue helpers for `mods_rt`.
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{SyncSender, TrySendError},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT,
    VK_SHIFT,
};

pub(super) const KB_QUEUE_CAP: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct KbSnap {
    pub(super) vk: u16,
    pub(super) scan: u32,
    pub(super) shift: bool,
    pub(super) ctrl: bool,
    pub(super) alt: bool,
    pub(super) win: bool,
    pub(super) caps: bool,
    pub(super) clicked: bool,
    pub(super) front: isize,
    pub(super) hkl: isize,
    pub(super) epoch: u64,
    pub(super) reload_gen: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KbMsg {
    Key(KbSnap),
    Clear,
}

pub(super) fn enqueue_kb(tx: &SyncSender<KbMsg>, epoch: &AtomicU64, msg: KbMsg) -> bool {
    match tx.try_send(msg) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            epoch.fetch_add(1, Ordering::AcqRel);
            false
        }
        Err(TrySendError::Disconnected(_)) => false,
    }
}

#[derive(Default)]
pub(super) struct KbState {
    pub(super) typed: String,
    last_front: isize,
    last_epoch: u64,
    last_gen: usize,
}

impl KbState {
    /// Processes one queued message against `current_gen`.
    /// Snapshots captured under an older reload generation are dropped and clear the typed buffer so
    /// keys typed before a mod reload can never match against a newly loaded trigger list.
    pub(super) fn step(
        &mut self,
        msg: KbMsg,
        current_gen: usize,
        mut to_text: impl FnMut(&KbSnap) -> Option<String>,
        mut match_trigger: impl FnMut(&str) -> Option<usize>,
    ) -> Option<(usize, usize)> {
        let KbMsg::Key(ev) = msg else {
            self.typed.clear();
            return None;
        };
        if ev.reload_gen != current_gen {
            self.typed.clear();
            self.last_gen = current_gen;
            return None;
        }
        if ev.reload_gen != self.last_gen || ev.epoch != self.last_epoch {
            self.last_gen = ev.reload_gen;
            self.last_epoch = ev.epoch;
            self.typed.clear();
        }
        if self.last_front != ev.front || ev.clicked {
            self.last_front = ev.front;
            self.typed.clear();
        }
        match ev.vk {
            VK_BACK => {
                self.typed.pop();
                None
            }
            VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CAPITAL | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU
            | VK_LMENU | VK_RMENU => None,
            _ if (ev.ctrl && !ev.alt) || (ev.alt && !ev.ctrl) || ev.win => {
                self.typed.clear();
                None
            }
            _ => match to_text(&ev) {
                Some(s) if !s.is_empty() && !s.chars().any(char::is_control) => {
                    self.typed.push_str(&s);
                    let cut = self.typed.char_indices().rev().nth(63).map_or(0, |(i, _)| i);
                    self.typed.drain(..cut);
                    let hit = match_trigger(&self.typed);
                    if let Some(i) = hit {
                        self.typed.clear();
                        return Some((i, ev.reload_gen));
                    }
                    None
                }
                _ => {
                    self.typed.clear();
                    None
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn snap(vk: u16, epoch: u64, reload_gen: usize) -> KbSnap {
        KbSnap {
            vk,
            scan: 0,
            shift: false,
            ctrl: false,
            alt: false,
            win: false,
            caps: false,
            clicked: false,
            front: 100,
            hkl: 0,
            epoch,
            reload_gen,
        }
    }

    fn ascii_text(ev: &KbSnap) -> Option<String> {
        (ev.vk as u8).is_ascii_graphic().then(|| (ev.vk as u8 as char).to_string())
    }

    #[test]
    fn full_queue_never_blocks_and_dropped_middle_key_prevents_false_trigger() {
        let (tx, rx) = mpsc::sync_channel::<KbMsg>(1);
        let epoch = AtomicU64::new(0);
        let mut state = KbState::default();
        let triggers = ["ab"];
        let find = |s: &str| triggers.iter().position(|t| s.ends_with(t));

        let a = snap(b'a' as u16, epoch.load(Ordering::Acquire), 1);
        assert!(enqueue_kb(&tx, &epoch, KbMsg::Key(a)));

        let c = snap(b'c' as u16, epoch.load(Ordering::Acquire), 1);
        assert!(!enqueue_kb(&tx, &epoch, KbMsg::Key(c)));
        assert_eq!(epoch.load(Ordering::Acquire), 1);

        assert_eq!(state.step(rx.recv().unwrap(), 1, ascii_text, find), None);
        let b = snap(b'b' as u16, epoch.load(Ordering::Acquire), 1);
        assert!(enqueue_kb(&tx, &epoch, KbMsg::Key(b)));
        assert_eq!(state.step(rx.recv().unwrap(), 1, ascii_text, find), None);
        assert_eq!(state.typed, "b");

        assert_eq!(state.step(KbMsg::Key(snap(b'a' as u16, 1, 1)), 1, ascii_text, find), None);
        assert_eq!(state.step(KbMsg::Key(snap(b'b' as u16, 1, 1)), 1, ascii_text, find), Some((0, 1)));
        assert!(state.typed.is_empty());
    }

    #[test]
    fn reload_generation_drops_stale_queued_keys_before_matching() {
        let mut state = KbState::default();
        let find = |s: &str| ["ab"].iter().position(|t| s.ends_with(t));

        // Keys typed under generation 1 while generation has already advanced to 2 must be dropped.
        assert_eq!(state.step(KbMsg::Key(snap(b'a' as u16, 0, 1)), 1, ascii_text, find), None);
        assert_eq!(state.step(KbMsg::Key(snap(b'b' as u16, 0, 1)), 2, ascii_text, find), None);
        assert!(state.typed.is_empty());

        // Matching under generation 2 returns the current generation tag.
        assert_eq!(state.step(KbMsg::Key(snap(b'a' as u16, 0, 2)), 2, ascii_text, find), None);
        assert_eq!(state.step(KbMsg::Key(snap(b'b' as u16, 0, 2)), 2, ascii_text, find), Some((0, 2)));
    }

    #[test]
    fn clear_and_full_queue_reset_discard_pending_buffer() {
        let (tx, rx) = mpsc::sync_channel::<KbMsg>(1);
        let epoch = AtomicU64::new(0);
        let mut state = KbState::default();
        let find = |s: &str| ["ab"].iter().position(|t| s.ends_with(t));

        assert_eq!(state.step(KbMsg::Key(snap(b'a' as u16, 0, 1)), 1, ascii_text, find), None);
        assert_eq!(state.step(KbMsg::Clear, 1, ascii_text, find), None);
        assert_eq!(state.step(KbMsg::Key(snap(b'b' as u16, 0, 1)), 1, ascii_text, find), None);

        assert!(enqueue_kb(&tx, &epoch, KbMsg::Key(snap(b'a' as u16, epoch.load(Ordering::Acquire), 1))));
        assert!(!enqueue_kb(&tx, &epoch, KbMsg::Clear));
        assert_eq!(state.step(rx.recv().unwrap(), 1, ascii_text, find), None);
        let b = snap(b'b' as u16, epoch.load(Ordering::Acquire), 1);
        assert_eq!(state.step(KbMsg::Key(b), 1, ascii_text, find), None);
        assert_eq!(state.typed, "b");
    }

    #[test]
    fn window_switch_click_shortcuts_backspace_altgr_and_window_cap() {
        let mut state = KbState::default();
        let find = |s: &str| ["a@b", "xy"].iter().position(|t| s.ends_with(t));

        state.step(KbMsg::Key(snap(b'a' as u16, 0, 1)), 1, ascii_text, find);
        state.step(KbMsg::Key(snap(b'z' as u16, 0, 1)), 1, ascii_text, find);
        state.step(KbMsg::Key(snap(VK_BACK, 0, 1)), 1, ascii_text, find);
        state.step(KbMsg::Key(snap(VK_SHIFT, 0, 1)), 1, ascii_text, find);
        let mut altgr = snap(b'@' as u16, 0, 1);
        altgr.ctrl = true;
        altgr.alt = true;
        state.step(KbMsg::Key(altgr), 1, ascii_text, find);
        assert_eq!(state.step(KbMsg::Key(snap(b'b' as u16, 0, 1)), 1, ascii_text, find), Some((0, 1)));

        state.step(KbMsg::Key(snap(b'x' as u16, 0, 1)), 1, ascii_text, find);
        let mut ctrl_c = snap(b'c' as u16, 0, 1);
        ctrl_c.ctrl = true;
        state.step(KbMsg::Key(ctrl_c), 1, ascii_text, find);
        assert_eq!(state.step(KbMsg::Key(snap(b'y' as u16, 0, 1)), 1, ascii_text, find), None);

        // Foreground window change clears buffer.
        state.step(KbMsg::Key(snap(b'x' as u16, 0, 1)), 1, ascii_text, find);
        let mut other = snap(b'y' as u16, 0, 1);
        other.front = 200;
        assert_eq!(state.step(KbMsg::Key(other), 1, ascii_text, find), None);

        // Click within the SAME foreground window (front == 200) also clears buffer.
        let mut x2 = snap(b'x' as u16, 0, 1);
        x2.front = 200;
        state.step(KbMsg::Key(x2), 1, ascii_text, find);
        let mut clicked = snap(b'y' as u16, 0, 1);
        clicked.front = 200;
        clicked.clicked = true;
        assert_eq!(state.step(KbMsg::Key(clicked), 1, ascii_text, find), None);

        for _ in 0..80 {
            state.step(KbMsg::Key(snap(b'q' as u16, 0, 1)), 1, ascii_text, find);
        }
        assert_eq!(state.typed.chars().count(), 64);
    }
}
