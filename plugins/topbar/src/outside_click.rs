//! topbar: a click outside the open Alt+Tab grid closes it.

use super::*;

/// Grace window for a swallowed button-down waiting for its matching button-up after the grid closes.
/// If the release is lost (UAC desktop switch, RDP transition, hook interruption), the hook expires
/// instead of staying installed permanently on the bar UI thread.
const EATEN_TTL_MS: u64 = 2_000;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct State {
    eaten: u8,     // buttons whose press it took: their release must not get through alone
    eaten_at: u64, // GetTickCount64() of the latest swallowed press
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HookAction {
    Pass,
    Swallow,
    CloseAndSwallow,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct HookStep {
    action: HookAction,
    unhook: bool,
}

impl State {
    fn expired(self, now: u64) -> bool {
        self.eaten != 0 && now.saturating_sub(self.eaten_at) >= EATEN_TTL_MS
    }

    fn clear(&mut self) {
        self.eaten = 0;
        self.eaten_at = 0;
    }

    fn clear_bit(&mut self, bit: u8) {
        self.eaten &= !bit;
        if self.eaten == 0 {
            self.eaten_at = 0;
        }
    }

    fn expire(&mut self, now: u64) {
        if self.expired(now) {
            self.clear();
        }
    }

    /// Starts a new Alt+Tab session: clears stale state and reports whether the hook must be installed.
    fn watch(&mut self, hooked: bool, now: u64) -> bool {
        if !hooked || self.expired(now) {
            self.clear();
        }
        !hooked
    }

    /// Called when the grid closes: reports whether the hook may be removed now.
    fn unwatch(&mut self, now: u64) -> bool {
        self.expire(now);
        self.eaten == 0
    }

    /// Periodic sweep: clears expired swallowed presses and reports whether a hidden grid's hook can go.
    fn sweep(&mut self, sw_visible: bool, now: u64) -> bool {
        self.expire(now);
        !sw_visible && self.eaten == 0
    }

    fn on_mouse(&mut self, bit: u8, down: bool, sw_visible: bool, outside_ok: bool, now: u64) -> HookStep {
        self.expire(now);
        if down && bit != 0 && sw_visible {
            if outside_ok {
                self.eaten |= bit;
                self.eaten_at = now;
                return HookStep { action: HookAction::CloseAndSwallow, unhook: false };
            }
            self.clear_bit(bit);
            return HookStep { action: HookAction::Pass, unhook: false };
        }
        if down && bit != 0 && !sw_visible && (self.eaten & bit) != 0 {
            // A fresh press of the same button while hidden proves its earlier release was lost.
            self.clear_bit(bit);
            return HookStep { action: HookAction::Pass, unhook: self.eaten == 0 };
        }
        if !down && bit != 0 && (self.eaten & bit) != 0 {
            self.clear_bit(bit);
            return HookStep { action: HookAction::Swallow, unhook: !sw_visible && self.eaten == 0 };
        }
        HookStep { action: HookAction::Pass, unhook: !sw_visible && self.eaten == 0 }
    }
}

thread_local! {
    static SW_MOUSE: Cell<HHOOK> = const { Cell::new(null_mut()) }; // the mouse hook, only while the grid is open
    static SW_STATE: Cell<State> = const { Cell::new(State { eaten: 0, eaten_at: 0 }) };
}

unsafe fn unhook() {
    let h = SW_MOUSE.replace(null_mut());
    if !h.is_null() {
        UnhookWindowsHookEx(h);
    }
}

/// Only while the grid is open: a click outside it closes it exactly as Esc does. The click is taken away, so it neither
/// presses anything nor moves the focus.
unsafe extern "system" fn outside_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let (bit, down) = match w as u32 {
            WM_LBUTTONDOWN => (1, true),
            WM_LBUTTONUP => (1, false),
            WM_RBUTTONDOWN => (2, true),
            WM_RBUTTONUP => (2, false),
            WM_MBUTTONDOWN => (4, true),
            WM_MBUTTONUP => (4, false),
            _ => (0, false),
        };
        let sw = SWWND.get();
        let sw_visible = IsWindowVisible(sw) != 0;
        let outside_ok = if down && bit != 0 && sw_visible {
            let (p, mut r) = ((*(l as *const MSLLHOOKSTRUCT)).pt, zeroed::<RECT>());
            GetWindowRect(sw, &mut r);
            let outside = p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom;
            // the Task View button closes it itself: closing here too would let its release open the grid again
            outside && HOT.get() != TASKVIEW
        } else {
            false
        };
        let mut st = SW_STATE.get();
        let step = st.on_mouse(bit, down, sw_visible, outside_ok, GetTickCount64());
        SW_STATE.set(st);
        if step.unhook {
            unhook();
        }
        match step.action {
            HookAction::CloseAndSwallow => {
                SWITCHING.store(false, Relaxed);
                PostMessageW(BAR.load(Relaxed) as HWND, ALT_UP, 1, 0);
                return 1;
            }
            HookAction::Swallow => return 1,
            HookAction::Pass => {}
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

/// Removes the hook, unless a recent swallowed press is still waiting for its release (the hook or sweep removes it).
pub(super) unsafe fn unwatch() {
    let mut st = SW_STATE.get();
    let drop_hook = st.unwatch(GetTickCount64());
    SW_STATE.set(st);
    if drop_hook {
        unhook();
    }
}

/// Clears expired swallowed-press state on the bar timer and removes any lingering hook once the grid is hidden.
pub(super) unsafe fn sweep() {
    if SW_MOUSE.get().is_null() {
        return;
    }
    let sw_visible = IsWindowVisible(SWWND.get()) != 0;
    let mut st = SW_STATE.get();
    let drop_hook = st.sweep(sw_visible, GetTickCount64());
    SW_STATE.set(st);
    if drop_hook {
        unhook();
    }
}

pub(super) unsafe fn watch() {
    let mut st = SW_STATE.get();
    let need_hook = st.watch(!SW_MOUSE.get().is_null(), GetTickCount64());
    SW_STATE.set(st);
    if need_hook {
        SW_MOUSE.set(SetWindowsHookExW(WH_MOUSE_LL, Some(outside_hook), GetModuleHandleW(null()), 0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_outside_click_defers_unwatch_until_button_up() {
        let mut st = State::default();
        assert!(st.watch(false, 1_000));
        // Click outside while switcher is visible: swallow down and request close, keep hook installed.
        let step = st.on_mouse(1, true, true, true, 1_050);
        assert_eq!(step, HookStep { action: HookAction::CloseAndSwallow, unhook: false });
        assert_eq!(st.eaten, 1);
        // alt_done calls unwatch() while button is still held within the grace window: defer unhook.
        assert!(!st.unwatch(1_060));
        // Intermediate mouse moves while hidden keep waiting for the release within TTL.
        assert_eq!(st.on_mouse(0, false, false, false, 1_100), HookStep { action: HookAction::Pass, unhook: false });
        assert!(!st.sweep(false, 1_500));
        // Matching button-up arrives while hidden: swallow it and unhook.
        assert_eq!(st.on_mouse(1, false, false, false, 1_550), HookStep { action: HookAction::Swallow, unhook: true });
        assert_eq!(st.eaten, 0);
    }

    #[test]
    fn lost_button_up_expires_on_sweep_and_subsequent_mouse_event() {
        // Case 1: no further mouse events arrive -> periodic sweep clears eaten state and unhooks after TTL.
        let mut st = State::default();
        assert!(st.watch(false, 100));
        assert_eq!(st.on_mouse(1, true, true, true, 1_000).action, HookAction::CloseAndSwallow);
        assert!(!st.unwatch(1_010));
        assert!(!st.sweep(false, 1_000 + EATEN_TTL_MS - 1));
        assert!(st.sweep(false, 1_000 + EATEN_TTL_MS));
        assert_eq!(st.eaten, 0);

        // Case 2: a subsequent mouse event (e.g. move) after TTL expires clears eaten state and unhooks.
        let mut st = State::default();
        assert!(st.watch(false, 100));
        assert_eq!(st.on_mouse(2, true, true, true, 2_000).action, HookAction::CloseAndSwallow);
        assert!(!st.unwatch(2_010));
        let step = st.on_mouse(0, false, false, false, 2_000 + EATEN_TTL_MS);
        assert_eq!(step, HookStep { action: HookAction::Pass, unhook: true });
        assert_eq!(st.eaten, 0);
    }

    #[test]
    fn lost_button_up_clears_immediately_on_same_button_press_while_hidden() {
        let mut st = State::default();
        assert!(st.watch(false, 100));
        assert_eq!(st.on_mouse(1, true, true, true, 1_000).action, HookAction::CloseAndSwallow);
        assert!(!st.unwatch(1_010));
        // Button-up was lost (e.g. UAC closed quickly); user presses the same button again while hidden.
        let step = st.on_mouse(1, true, false, false, 1_400);
        assert_eq!(step, HookStep { action: HookAction::Pass, unhook: true });
        assert_eq!(st.eaten, 0);
    }

    #[test]
    fn unwatch_and_watch_clear_expired_eaten_state() {
        // Unwatch called after TTL expires does not defer.
        let mut st = State::default();
        assert!(st.watch(false, 100));
        st.on_mouse(4, true, true, true, 500);
        assert!(st.unwatch(500 + EATEN_TTL_MS));
        assert_eq!(st.eaten, 0);

        // Watch starting a new Alt+Tab session clears stale eaten state both when hooked and when unhooked.
        let mut st = State { eaten: 1, eaten_at: 500 };
        assert!(!st.watch(true, 500 + EATEN_TTL_MS));
        assert_eq!(st.eaten, 0);
        let mut st = State { eaten: 2, eaten_at: 900 };
        assert!(st.watch(false, 950));
        assert_eq!(st.eaten, 0);
    }

    #[test]
    fn sweep_never_unhooks_while_switcher_is_visible() {
        let mut st = State { eaten: 1, eaten_at: 100 };
        // Even after TTL expires, keep the hook installed while the switcher is still visible.
        assert!(!st.sweep(true, 100 + EATEN_TTL_MS));
        assert_eq!(st.eaten, 0);
        // Once hidden, sweep removes the hook.
        assert!(st.sweep(false, 100 + EATEN_TTL_MS + 10));
    }
}
