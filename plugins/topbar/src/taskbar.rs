//! topbar: hiding the stock Windows taskbar and bringing it back.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;
pub(crate) use crate::taskbar_rehide::is_taskbar_show_event;
use crate::taskbar_rehide::*;

pub(crate) const TASKBAR_REHIDE_TIMER: usize = 63;
pub(crate) const DEFER_PLACE: u32 = WM_APP + 94;

fn has_mode_recheck() -> bool { REHIDE_SLOTS.with_borrow(|m| m.values().any(|s| s.mode_recheck)) }
fn clear_mode_recheck() { REHIDE_SLOTS.with_borrow_mut(|m| m.values_mut().for_each(|s| s.mode_recheck = false)); }
fn clear_pending_state() { PLACE_PENDING.set(false); REHIDE_SLOTS.with_borrow_mut(|m| m.clear()); unsafe { cancel_recheck(); } }

struct RestoreGuard(bool);
impl RestoreGuard { fn enter() -> Self { Self(RESTORING.replace(true)) } }
impl Drop for RestoreGuard { fn drop(&mut self) { RESTORING.set(self.0); } }
pub(super) struct WinEventGuard(bool);
impl WinEventGuard { pub(super) fn enter() -> Self { Self(IN_WIN_EVENT.replace(true)) } }
impl Drop for WinEventGuard { fn drop(&mut self) { IN_WIN_EVENT.set(self.0); } }
pub(super) fn in_win_event() -> bool { IN_WIN_EVENT.get() }

thread_local! {
    // the state last asked of each Explorer taskbar window (ABM_SETSTATE): a taskbar that did not take it is not asked
    // again on every tick (#1778)
    static ASKED: RefCell<HashMap<isize, usize>> = RefCell::new(HashMap::new());
    static REHIDE_SLOTS: RefCell<HashMap<isize, RehideSlot>> = RefCell::new(HashMap::new());
    static RECHECK_DUE: Cell<Option<u64>> = const { Cell::new(None) };
    static PLACE_PENDING: Cell<bool> = const { Cell::new(false) };
    static RESTORING: Cell<bool> = const { Cell::new(false) };
    static IN_WIN_EVENT: Cell<bool> = const { Cell::new(false) };
    static REG_EXP: Cell<(isize, u32)> = const { Cell::new((0, 0)) };
    static CACHE_EXP: Cell<(isize, u32)> = const { Cell::new((0, 0)) };
}
fn note_explorer_id(tray: HWND, id: (isize, u32)) {
    EXP_TRAY.set(tray); REG_EXP.set(id); CACHE_EXP.set(id);
    ASKED.with_borrow_mut(|m| m.clear()); clear_pending_state();
}
/// TaskbarCreated also comes from our own host. Record registered Explorer identity separately from cache resets.
pub(super) unsafe fn note_explorer(tray: HWND) { note_explorer_id(tray, (tray as isize, if tray.is_null() { 0 } else { pid_of(tray) })); }
fn sync_cache_identity_with(cur: (isize, u32)) {
    if CACHE_EXP.replace(cur) != cur { REHIDE_SLOTS.with_borrow_mut(|m| m.clear()); ASKED.with_borrow_mut(|m| m.clear()); unsafe { cancel_recheck(); } }
}
unsafe fn sync_cache_identity() { let t = find_other("Shell_TrayWnd"); sync_cache_identity_with((t as isize, if t.is_null() { 0 } else { pid_of(t) })); }
pub(super) unsafe fn explorer_changed() -> bool {
    let t = find_other("Shell_TrayWnd");
    !t.is_null() && explorer_identity_changed(REG_EXP.get(), (t as isize, pid_of(t)))
}
/// Marks shutdown, stops pending re-hide checks, and clears queued taskbar state.
pub(super) unsafe fn begin_shutdown() { CLOSING.store(true, std::sync::atomic::Ordering::Release); clear_pending_state(); }

unsafe fn defer_place(hwnd: HWND) {
    if !hwnd.is_null() && !PLACE_PENDING.replace(true) && PostMessageW(hwnd, DEFER_PLACE, 0, 0) == 0 { PLACE_PENDING.set(false); }
}
pub(crate) unsafe fn place_or_defer(hwnd: HWND) {
    match place_mode(CLOSING.load(Relaxed) || RESTORING.get(), in_win_event()) {
        PlaceMode::Skip => {}
        PlaceMode::Immediate => { PLACE_PENDING.set(false); place(hwnd); }
        PlaceMode::Defer => defer_place(hwnd),
    }
}
pub(super) unsafe fn run_deferred_place(hwnd: HWND) {
    let pending = PLACE_PENDING.replace(false);
    match deferred_place_action(pending, CLOSING.load(Relaxed) || RESTORING.get(), FULLSCREEN.load(Relaxed), in_win_event()) {
        DeferredPlaceAction::Skip => {}
        DeferredPlaceAction::DeferAgain => defer_place(hwnd),
        DeferredPlaceAction::Run => place(hwnd),
    }
}

unsafe fn cancel_recheck() {
    RECHECK_DUE.set(None); clear_mode_recheck();
    let bar = BAR.load(Relaxed) as HWND;
    if !bar.is_null() { KillTimer(bar, TASKBAR_REHIDE_TIMER); }
}
unsafe fn sync_recheck_timer(bar: HWND, now: u64) {
    let next_due = REHIDE_SLOTS.with_borrow(earliest_recheck_due);
    match plan_timer_sync(RECHECK_DUE.get(), next_due, now, CLOSING.load(Relaxed) || RESTORING.get()) {
        TimerSync::Keep => {}
        TimerSync::Cancel => { RECHECK_DUE.set(None); if !bar.is_null() { KillTimer(bar, TASKBAR_REHIDE_TIMER); } }
        TimerSync::Arm { due, delay_ms } if !bar.is_null() => {
            let ok = SetTimer(bar, TASKBAR_REHIDE_TIMER, delay_ms.min(u32::MAX as u64) as u32, Some(on_rehide_timer)) != 0;
            RECHECK_DUE.set(ok.then_some(due));
        }
        TimerSync::Arm { .. } => {}
    }
}

unsafe fn reconcile_one_taskbar(t: HWND) {
    ask_state(t, replacement_mode(second::enabled(), OLD_STATE.get()));
    if IsWindowVisible(t) != 0 { ShowWindow(t, SW_HIDE); }
    let hidden = IsWindowVisible(t) == 0;
    REHIDE_SLOTS.with_borrow_mut(|slots| finish_reconcile_slot(slots, t as isize, hidden));
}

unsafe fn reconcile_eligible_taskbars(bar: HWND, now: u64, allow_exhausted: bool) {
    sync_cache_identity();
    let alive: Vec<HWND> = ours_to_hide().into_iter().filter(|&t| IsWindow(t) != 0).collect();
    REHIDE_SLOTS.with_borrow_mut(|slots| slots.retain(|k, _| alive.iter().any(|&t| t as isize == *k)));
    for t in alive {
        let vis = IsWindowVisible(t) != 0;
        let due = REHIDE_SLOTS.with_borrow(|slots| {
            let slot = slots.get(&(t as isize)).copied();
            if allow_exhausted { should_reconcile_on_sweep(slot, now, vis) } else { should_reconcile_on_timer(slot, now, vis) }
        });
        if due { reconcile_one_taskbar(t); }
    }
    sync_recheck_timer(bar, now_ms());
}

unsafe extern "system" fn on_rehide_timer(hwnd: HWND, _: u32, id: usize, _: u32) {
    let now = now_ms();
    match rehide_timer_action(RECHECK_DUE.get(), now, CLOSING.load(Relaxed) || RESTORING.get()) {
        TimerAction::CancelAndSkip => { KillTimer(hwnd, id); RECHECK_DUE.set(None); return; }
        TimerAction::IgnoreStale => return,
        TimerAction::RunAndClear => { KillTimer(hwnd, id); RECHECK_DUE.set(None); }
    }
    if in_win_event() {
        sync_cache_identity();
        let alive: Vec<HWND> = ours_to_hide().into_iter().filter(|&t| IsWindow(t) != 0).collect();
        REHIDE_SLOTS.with_borrow_mut(|slots| {
            slots.retain(|k, _| alive.iter().any(|&t| t as isize == *k));
            defer_due_rechecks(slots, now);
        });
        sync_recheck_timer(hwnd, now); return;
    }
    reconcile_eligible_taskbars(hwnd, now, false);
}

unsafe fn submit_async_rehide(w: HWND, bar: HWND, now: u64) -> Option<bool> {
    let (key, closing) = (w as isize, CLOSING.load(Relaxed) || RESTORING.get());
    match REHIDE_SLOTS.with_borrow_mut(|slots| take_rehide_decision(slots, key, now, true, closing)) {
        RehideDecision::Skip => return Some(false),
        RehideDecision::AlreadyHidden => return Some(true),
        RehideDecision::SubmitAsync => {
            let ok = ShowWindowAsync(w, SW_HIDE) != 0;
            REHIDE_SLOTS.with_borrow_mut(|slots| { record_rehide_result(slots, key, now, ok); });
        }
        other => REHIDE_SLOTS.with_borrow_mut(|slots| note_non_submit_recheck(slots, key, now, other)),
    }
    sync_recheck_timer(bar, now);
    None
}

/// Immediately hides a replaced Explorer taskbar on SHOW/UNCLOAKED without blocking on Explorer's thread.
/// Mode correction (`ABM_SETSTATE`) is deferred to a coalesced short timer so bursts never stall the bar.
pub(super) unsafe fn on_taskbar_shown(w: HWND, bar: HWND) -> bool {
    if w.is_null() || CLOSING.load(Relaxed) || RESTORING.get() || w as isize == HOST_HWND.load(Relaxed) || pid_of(w) == std::process::id() || IsWindow(w) == 0 { return false; }
    let mut cls = [0u16; 32];
    let n = GetClassNameW(w, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
    if !is_replaced_taskbar_class(&String::from_utf16_lossy(&cls[..n])) || !ours_to_hide().contains(&w) { return false; }
    sync_cache_identity();
    if IsWindowVisible(w) == 0 { true } else { submit_async_rehide(w, bar, now_ms()).unwrap_or(true) }
}

pub(super) unsafe fn set_state(hwnd: HWND, state: usize) {
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32; ab.hWnd = hwnd; ab.lParam = state as isize;
    SHAppBarMessage(ABM_SETSTATE, &mut ab);
}
/// The mode bits of a taskbar state: always on top and auto-hide. Explorer may answer with other bits set as well.
pub(crate) fn mode_bits(state: usize) -> usize { state & (ABS_ALWAYSONTOP as usize | ABS_AUTOHIDE as usize) }
/// The mode to ask a replaced Explorer taskbar for: auto-hide when we replace the taskbars on every monitor (#1778),
/// otherwise the user's saved mode, because Explorer shares auto-hide across displays (#4764).
pub(crate) fn replacement_mode(all_monitors: bool, saved: usize) -> usize {
    if all_monitors { ABS_AUTOHIDE as usize } else { mode_bits(saved) }
}
/// The state to send a taskbar to give it `want`: `None` when it reports that mode already, or when the very same state
/// was asked of it before and did not take (#1778).
pub(crate) fn state_to_set(current: usize, want: usize, asked: Option<usize>) -> Option<usize> {
    (mode_bits(current) != mode_bits(want) && asked != Some(want)).then_some(want)
}
/// The mode bits Explorer reports for a taskbar (`ABM_GETSTATE`), 0 when it does not answer.
unsafe fn taskbar_state(hwnd: HWND) -> usize {
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32; ab.hWnd = hwnd;
    SHAppBarMessage(ABM_GETSTATE, &mut ab) as usize
}
/// Puts taskbar `hwnd` into the mode `want`, asking Explorer once for a state it does not take.
unsafe fn ask_state(hwnd: HWND, want: usize) {
    let cur = taskbar_state(hwnd);
    let asked = ASKED.with_borrow(|m| m.get(&(hwnd as isize)).copied());
    if let Some(s) = state_to_set(cur, want, asked) {
        ASKED.with_borrow_mut(|m| { m.insert(hwnd as isize, s); }); set_state(hwnd, s);
    } else if mode_bits(cur) == mode_bits(want) {
        ASKED.with_borrow_mut(|m| { m.remove(&(hwnd as isize)); }); // it took it: a later change may be asked again
    }
}
/// Hides Explorer's taskbars the bar replaces. With a bar on every monitor it puts each of them in auto-hide first
/// (#1778); Explorer shares auto-hide across displays, so in primary-only mode it keeps the user's saved mode (#4764).
pub(super) unsafe fn hide_taskbar() {
    sync_cache_identity();
    let targets = ours_to_hide();
    REHIDE_SLOTS.with_borrow_mut(|slots| slots.retain(|k, _| targets.iter().any(|&t| t as isize == *k)));
    for t in targets { reconcile_one_taskbar(t); }
    sync_recheck_timer(BAR.load(Relaxed) as HWND, now_ms());
}
/// Gives one taskbar window the user's mode back and shows it: on the way out, and on a monitor that no longer gets our bar.
pub(super) unsafe fn give_back(hwnd: HWND, state: usize) {
    REHIDE_SLOTS.with_borrow_mut(|m| { m.remove(&(hwnd as isize)); });
    sync_recheck_timer(BAR.load(Relaxed) as HWND, now_ms());
    {
        let _guard = RestoreGuard::enter();
        ask_state(hwnd, state);
        ShowWindow(hwnd, SW_SHOWNA);
    }
    sync_recheck_timer(BAR.load(Relaxed) as HWND, now_ms());
}
/// Explorer's taskbars the bar replaces.
pub(super) unsafe fn ours_to_hide() -> Vec<HWND> {
    let all = second::enabled();
    tray().into_iter().enumerate().filter(|&(i, t)| !t.is_null() && (i == 0 || all || second::hidden_at(t) || second::on_bar_monitor(t))).map(|(_, t)| t).collect()
}
pub(super) fn taskbar_state_file() -> PathBuf { appdata_file("topbar-taskbar-state.txt") }
/// The taskbar mode the user had before the bar hid it, kept in a file so `--restore` restores the user's own mode.
pub(super) fn saved_taskbar_state() -> Option<usize> { std::fs::read_to_string(taskbar_state_file()).ok()?.trim().parse().ok() }
pub(super) fn forget_taskbar_state() { let _ = winrust_common::user_fs::remove_file(taskbar_state_file()); }
/// At start: the mode to give back later. A file left by a crashed run wins; otherwise the current mode is saved.
pub(super) unsafe fn remember_taskbar_state() -> usize {
    if let Some(s) = saved_taskbar_state() { return s; }
    let tb = tray()[0];
    if tb.is_null() { return ABS_ALWAYSONTOP as usize; }
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32; ab.hWnd = tb;
    let s = SHAppBarMessage(ABM_GETSTATE, &mut ab);
    let _ = winrust_common::user_fs::write(taskbar_state_file(), s.to_string()); s
}
pub(super) unsafe fn show_taskbar(state: usize) {
    let _guard = RestoreGuard::enter();
    clear_pending_state();
    match tray_state() {
        winrust_common::settings::ShellTray::NotFound => {
            // No explorer taskbar (rs-shell): start explorer to bring back the native taskbar (#302).
            let _ = winrust_common::proc::start_shell_explorer();
        }
        winrust_common::settings::ShellTray::Unverified => {
            // An unreadable Shell_TrayWnd exists (e.g. access denied): do not spawn a duplicate explorer.exe or touch it.
        }
        winrust_common::settings::ShellTray::Valid(_) => {
            for t in tray().into_iter().filter(|t| !t.is_null()) {
                give_back(t, state);
            }
        }
    }
}
/// `--restore`: what a killed bar left behind. Its strips go first, as when the bar closes (#2244).
pub(super) unsafe fn restore_taskbar() {
    let saved = saved_taskbar_state();
    if saved.is_some() || matches!(tray_state(), winrust_common::settings::ShellTray::NotFound) {
        let [l, t, r, b] = barmon::rect();
        set_work_area(RECT { left: l, top: t, right: r, bottom: b });
        second::restore_work_areas();
    }
    show_taskbar(saved.unwrap_or(ABS_ALWAYSONTOP as usize));
    forget_taskbar_state();
}
// explorer re-shows its taskbar on hover / restart; hide it again
unsafe fn run_hide_if_shown(allow_exhausted: bool) {
    let closing = CLOSING.load(Relaxed) || RESTORING.get();
    if closing { return; }
    let has_mode = has_mode_recheck();
    if hide_if_shown_mode(closing, in_win_event(), has_mode, false) == HideIfShownMode::DeferAsync {
        let (bar, now) = (BAR.load(Relaxed) as HWND, now_ms());
        let visible: Vec<HWND> = ours_to_hide().into_iter().filter(|&t| IsWindowVisible(t) != 0).collect();
        for &t in &visible { let _ = submit_async_rehide(t, bar, now); }
        if visible.is_empty() && has_mode {
            REHIDE_SLOTS.with_borrow_mut(|slots| ensure_mode_recheck_due(slots, now));
            sync_recheck_timer(bar, now);
        }
        return;
    }
    reconcile_eligible_taskbars(BAR.load(Relaxed) as HWND, now_ms(), allow_exhausted);
}
pub(super) unsafe fn hide_taskbar_if_shown() { run_hide_if_shown(false); }
pub(super) unsafe fn sweep_taskbar_if_shown() { run_hide_if_shown(true); }

#[cfg(test)]
mod tests {
    use super::*;

    const AUTOHIDE: usize = ABS_AUTOHIDE as usize;
    const ALWAYS: usize = ABS_ALWAYSONTOP as usize;

    fn sample_slot(due: Option<u64>) -> RehideSlot {
        RehideSlot { window_start: 1_000, count: 1, in_flight_until: 1_008, retry_after: 0, recheck_due: due, fail_count: 0, mode_recheck: true }
    }

    #[test]
    fn only_the_mode_bits_of_a_taskbar_state_count() {
        assert_eq!(mode_bits(0), 0);
        assert_eq!(mode_bits(AUTOHIDE), AUTOHIDE);
        assert_eq!(mode_bits(ALWAYS), ALWAYS);
        assert_eq!(mode_bits(ALWAYS | AUTOHIDE), ALWAYS | AUTOHIDE);
        assert_eq!(mode_bits(AUTOHIDE | 0x100), AUTOHIDE); // other bits Explorer may keep are not the mode
    }

    #[test]
    fn primary_only_preserves_explorer_mode() {
        for saved in [0, ALWAYS, AUTOHIDE, ALWAYS | AUTOHIDE] {
            assert_eq!(replacement_mode(false, saved), mode_bits(saved));
            assert_eq!(replacement_mode(true, saved), AUTOHIDE);
        }
    }

    #[test]
    fn a_taskbar_already_in_auto_hide_is_not_asked_again() {
        assert_eq!(state_to_set(AUTOHIDE, AUTOHIDE, None), None);
        assert_eq!(state_to_set(AUTOHIDE | 0x100, AUTOHIDE, None), None);
        assert_eq!(state_to_set(ALWAYS, AUTOHIDE, None), Some(AUTOHIDE));
        assert_eq!(state_to_set(ALWAYS | AUTOHIDE, AUTOHIDE, None), Some(AUTOHIDE));
        assert_eq!(state_to_set(0, AUTOHIDE, None), Some(AUTOHIDE));
    }

    #[test]
    fn a_taskbar_that_did_not_take_the_state_is_not_asked_every_tick() {
        assert_eq!(state_to_set(ALWAYS, AUTOHIDE, Some(AUTOHIDE)), None);
        assert_eq!(state_to_set(0, AUTOHIDE, Some(AUTOHIDE)), None);
        assert_eq!(state_to_set(AUTOHIDE, ALWAYS, Some(AUTOHIDE)), Some(ALWAYS));
        assert_eq!(state_to_set(ALWAYS, ALWAYS, Some(AUTOHIDE)), None);
    }

    #[test]
    fn show_before_taskbar_created_keeps_registered_identity_and_clears_cache_timer() {
        let h = 11isize;
        note_explorer_id(h as HWND, (h, 100));
        REHIDE_SLOTS.with_borrow_mut(|m| { m.insert(h, sample_slot(Some(1_050))); });
        ASKED.with_borrow_mut(|m| { m.insert(h, AUTOHIDE); });
        RECHECK_DUE.set(Some(1_050));
        PLACE_PENDING.set(true);
        sync_cache_identity_with((h, 200));
        assert!(REHIDE_SLOTS.with_borrow(|m| m.is_empty()));
        assert!(ASKED.with_borrow(|m| m.is_empty()));
        assert!(!has_mode_recheck());
        assert_eq!(RECHECK_DUE.get(), None);
        assert!(explorer_identity_changed(REG_EXP.get(), (h, 200)));
        assert_eq!(REG_EXP.get(), (h, 100));
        assert_eq!(EXP_TRAY.get(), h as HWND);
        note_explorer_id(h as HWND, (h, 200));
        assert!(!explorer_identity_changed(REG_EXP.get(), (h, 200)));
        assert!(!PLACE_PENDING.get());
        note_explorer_id(null_mut(), (0, 0));
    }

    #[test]
    fn stale_rehide_timer_does_not_cancel_rearmed_deadline() {
        let rearmed = Some(151);
        RECHECK_DUE.set(rearmed);
        assert_eq!(rehide_timer_action(RECHECK_DUE.get(), 102, false), TimerAction::IgnoreStale);
        assert_eq!(RECHECK_DUE.get(), rearmed);
        assert_eq!(rehide_timer_action(RECHECK_DUE.get(), 150, false), TimerAction::IgnoreStale);
        assert_eq!(rehide_timer_action(RECHECK_DUE.get(), 151, false), TimerAction::RunAndClear);
        assert_eq!(rehide_timer_action(rearmed, 151, true), TimerAction::CancelAndSkip);
        RECHECK_DUE.set(None);
    }

    #[test]
    fn give_back_secondary_preserves_primary_recheck_and_timer() {
        let (primary, secondary) = (100isize, 200isize);
        REHIDE_SLOTS.with_borrow_mut(|m| {
            m.insert(primary, sample_slot(Some(1_050)));
            m.insert(secondary, sample_slot(Some(1_210)));
        });
        RECHECK_DUE.set(Some(1_050));
        REHIDE_SLOTS.with_borrow_mut(|m| { m.remove(&secondary); });
        unsafe { sync_recheck_timer(null_mut(), 1_010); }
        assert!(REHIDE_SLOTS.with_borrow(|m| m.get(&primary).is_some_and(|s| s.mode_recheck) && !m.contains_key(&secondary)));
        assert_eq!(RECHECK_DUE.get(), Some(1_050));
        REHIDE_SLOTS.with_borrow_mut(|m| { m.remove(&primary); });
        unsafe { sync_recheck_timer(null_mut(), 1_010); }
        assert!(!has_mode_recheck());
        assert_eq!(RECHECK_DUE.get(), None);
    }

    #[test]
    fn win_event_guard_nests_and_pending_place_clears() {
        assert!(!in_win_event());
        REHIDE_SLOTS.with_borrow_mut(|m| { m.insert(100, sample_slot(Some(1_050))); });
        PLACE_PENDING.set(true);
        {
            let _outer = WinEventGuard::enter();
            assert_eq!(place_mode(false, in_win_event()), PlaceMode::Defer);
            assert_eq!(deferred_place_action(PLACE_PENDING.get(), false, false, in_win_event()), DeferredPlaceAction::DeferAgain);
            assert_eq!(hide_if_shown_mode(false, in_win_event(), true, true), HideIfShownMode::DeferAsync);
            {
                let _inner = WinEventGuard::enter();
                assert!(in_win_event());
            }
            assert!(in_win_event());
            assert!(has_mode_recheck());
        }
        assert!(!in_win_event());
        clear_pending_state();
        assert!(!PLACE_PENDING.get());
        assert!(REHIDE_SLOTS.with_borrow(|m| m.is_empty()));
    }

    #[test]
    fn note_explorer_clears_rehide_asked_and_place_pending() {
        REHIDE_SLOTS.with_borrow_mut(|m| { m.insert(11, sample_slot(Some(1_050))); });
        ASKED.with_borrow_mut(|m| { m.insert(11, AUTOHIDE); });
        PLACE_PENDING.set(true);
        RECHECK_DUE.set(Some(1_050));
        unsafe { note_explorer(null_mut()); }
        assert!(REHIDE_SLOTS.with_borrow(|m| m.is_empty()));
        assert!(ASKED.with_borrow(|m| m.is_empty()));
        assert!(!has_mode_recheck());
        assert!(!PLACE_PENDING.get());
        assert_eq!(RECHECK_DUE.get(), None);
    }

    #[test]
    fn give_back_rearms_remaining_monitor_after_reentrant_timer_cancel() {
        let primary = 100isize;
        REHIDE_SLOTS.with_borrow_mut(|m| { m.insert(primary, sample_slot(Some(1_050))); });
        RECHECK_DUE.set(Some(1_050));
        {
            let _outer = RestoreGuard::enter();
            {
                let _inner = RestoreGuard::enter();
                assert_eq!(rehide_timer_action(RECHECK_DUE.get(), 1_050, RESTORING.get()), TimerAction::CancelAndSkip);
                RECHECK_DUE.set(None);
            }
            assert!(RESTORING.get());
            assert_eq!(plan_timer_sync(RECHECK_DUE.get(), REHIDE_SLOTS.with_borrow(earliest_recheck_due), 1_051, RESTORING.get()), TimerSync::Keep);
        }
        assert!(!RESTORING.get());
        assert_eq!(
            plan_timer_sync(RECHECK_DUE.get(), REHIDE_SLOTS.with_borrow(earliest_recheck_due), 1_051, RESTORING.get()),
            TimerSync::Arm { due: 1_050, delay_ms: 1 }
        );
        REHIDE_SLOTS.with_borrow_mut(|m| m.clear());
        RECHECK_DUE.set(None);
    }
}
