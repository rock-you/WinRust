//! Pure state machine and scheduling rules for hiding re-shown stock Explorer taskbars.

use std::collections::HashMap;

pub(crate) const REHIDE_WINDOW_MS: u64 = 1_000;
pub(crate) const REHIDE_MAX_PER_WINDOW: u32 = 16;
pub(crate) const REHIDE_DEDUPE_MS: u64 = 8;
pub(crate) const REHIDE_RECHECK_MS: u64 = 50;
const REHIDE_BACKOFF_MS: [u64; 4] = [REHIDE_RECHECK_MS, 200, 500, 1_000];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RehideSlot {
    pub(crate) window_start: u64,
    pub(crate) count: u32,
    pub(crate) in_flight_until: u64,
    pub(crate) retry_after: u64,
    pub(crate) recheck_due: Option<u64>,
    pub(crate) fail_count: u32,
    pub(crate) mode_recheck: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RehideDecision { Skip, AlreadyHidden, BackedOff, Deduped, RateLimited, SubmitAsync }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimerAction { CancelAndSkip, IgnoreStale, RunAndClear }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HideIfShownMode { Skip, DeferAsync, SyncHide, Noop }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaceMode { Skip, Immediate, Defer }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeferredPlaceAction { Skip, DeferAgain, Run }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimerSync { Keep, Cancel, Arm { due: u64, delay_ms: u64 } }

pub(crate) fn is_replaced_taskbar_class(cls: &str) -> bool { matches!(cls, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") }
pub(crate) fn is_taskbar_show_event(ev: u32) -> bool { matches!(ev, 0x8002 | 0x8018) }
pub(crate) fn rehide_backoff_delay(fail_count: u32) -> Option<u64> { REHIDE_BACKOFF_MS.get(fail_count as usize).copied() }
pub(crate) fn explorer_identity_changed(prev: (isize, u32), cur: (isize, u32)) -> bool { cur.0 != 0 && cur.1 != 0 && prev != cur }

pub(crate) fn place_mode(closing_or_restoring: bool, in_win_event: bool) -> PlaceMode {
    if closing_or_restoring { PlaceMode::Skip } else if in_win_event { PlaceMode::Defer } else { PlaceMode::Immediate }
}

pub(crate) fn deferred_place_action(pending: bool, closing_or_restoring: bool, fullscreen: bool, in_win_event: bool) -> DeferredPlaceAction {
    if !pending || closing_or_restoring || fullscreen { DeferredPlaceAction::Skip } else if in_win_event { DeferredPlaceAction::DeferAgain } else { DeferredPlaceAction::Run }
}

pub(crate) fn decide_rehide(slot: Option<RehideSlot>, now: u64, visible: bool, closing_or_restoring: bool) -> (Option<RehideSlot>, RehideDecision) {
    if closing_or_restoring { return (slot, RehideDecision::Skip); }
    if !visible { return (slot, RehideDecision::AlreadyHidden); }
    let mut cur = match slot {
        Some(s) if now.saturating_sub(s.window_start) < REHIDE_WINDOW_MS => s,
        Some(s) => RehideSlot { window_start: now, count: 0, ..s },
        None => RehideSlot { window_start: now, count: 0, in_flight_until: 0, retry_after: 0, recheck_due: None, fail_count: 0, mode_recheck: false },
    };
    if now < cur.retry_after { return (Some(cur), RehideDecision::BackedOff); }
    if now < cur.in_flight_until { return (Some(cur), RehideDecision::Deduped); }
    if cur.count >= REHIDE_MAX_PER_WINDOW { return (Some(cur), RehideDecision::RateLimited); }
    cur.count += 1;
    cur.in_flight_until = now.saturating_add(REHIDE_DEDUPE_MS);
    (Some(cur), RehideDecision::SubmitAsync)
}

pub(crate) fn take_rehide_decision(slots: &mut HashMap<isize, RehideSlot>, hwnd: isize, now: u64, visible: bool, closing_or_restoring: bool) -> RehideDecision {
    let (next, decision) = decide_rehide(slots.get(&hwnd).copied(), now, visible, closing_or_restoring);
    if let Some(s) = next { slots.insert(hwnd, s); } else { slots.remove(&hwnd); }
    decision
}

pub(crate) fn record_rehide_result(slots: &mut HashMap<isize, RehideSlot>, hwnd: isize, now: u64, ok: bool) -> Option<u64> {
    let s = slots.get_mut(&hwnd)?;
    s.mode_recheck = true;
    if ok {
        let was_failed = s.fail_count > 0;
        s.fail_count = 0;
        s.retry_after = 0;
        if was_failed || s.recheck_due.is_none() { s.recheck_due = Some(now.saturating_add(REHIDE_RECHECK_MS)); }
        s.recheck_due
    } else {
        s.fail_count = s.fail_count.saturating_add(1);
        match rehide_backoff_delay(s.fail_count) {
            Some(delay) => { let due = now.saturating_add(delay); s.retry_after = due; s.recheck_due = Some(due); Some(due) }
            None => { s.retry_after = u64::MAX; s.recheck_due = None; None }
        }
    }
}

pub(crate) fn note_non_submit_recheck(slots: &mut HashMap<isize, RehideSlot>, hwnd: isize, now: u64, decision: RehideDecision) {
    let Some(s) = slots.get_mut(&hwnd) else { return; };
    match decision {
        RehideDecision::Deduped | RehideDecision::RateLimited => {
            s.mode_recheck = true;
            if s.fail_count == 0 && s.recheck_due.is_none() { s.recheck_due = Some(now.saturating_add(REHIDE_RECHECK_MS)); }
        }
        RehideDecision::BackedOff => s.mode_recheck = true,
        RehideDecision::Skip | RehideDecision::AlreadyHidden | RehideDecision::SubmitAsync => {}
    }
}

pub(crate) fn rehide_timer_action(due: Option<u64>, now: u64, closing_or_restoring: bool) -> TimerAction {
    if closing_or_restoring { TimerAction::CancelAndSkip } else if due.is_some_and(|d| now >= d) { TimerAction::RunAndClear } else { TimerAction::IgnoreStale }
}

pub(crate) fn hide_if_shown_mode(closing_or_restoring: bool, in_win_event: bool, has_mode_recheck: bool, any_visible: bool) -> HideIfShownMode {
    if closing_or_restoring { HideIfShownMode::Skip } else if in_win_event { HideIfShownMode::DeferAsync } else if has_mode_recheck || any_visible { HideIfShownMode::SyncHide } else { HideIfShownMode::Noop }
}

pub(crate) fn earliest_recheck_due(slots: &HashMap<isize, RehideSlot>) -> Option<u64> {
    slots.values().filter_map(|s| s.recheck_due).min()
}

pub(crate) fn plan_timer_sync(current_due: Option<u64>, next_due: Option<u64>, now: u64, closing_or_restoring: bool) -> TimerSync {
    if closing_or_restoring { return if current_due.is_some() { TimerSync::Cancel } else { TimerSync::Keep }; }
    match (current_due, next_due) {
        (None, None) => TimerSync::Keep,
        (Some(_), None) => TimerSync::Cancel,
        (Some(c), Some(n)) if c == n => TimerSync::Keep,
        (_, Some(n)) => TimerSync::Arm { due: n, delay_ms: n.saturating_sub(now).max(1) },
    }
}

pub(crate) fn should_reconcile_on_timer(slot: Option<RehideSlot>, now: u64, visible: bool) -> bool {
    match slot {
        Some(s) if now < s.retry_after => false,
        Some(s) => match s.recheck_due {
            Some(due) => now >= due,
            None => s.mode_recheck || visible,
        },
        None => visible,
    }
}

pub(crate) fn should_reconcile_on_sweep(slot: Option<RehideSlot>, now: u64, visible: bool) -> bool {
    match slot {
        Some(s) if s.retry_after == u64::MAX => s.mode_recheck || visible,
        Some(s) if now < s.retry_after => false,
        Some(s) => match s.recheck_due {
            Some(due) => now >= due,
            None => s.mode_recheck || visible,
        },
        None => visible,
    }
}

pub(crate) fn finish_reconcile_slot(slots: &mut HashMap<isize, RehideSlot>, hwnd: isize, hidden: bool) {
    if let Some(s) = slots.get_mut(&hwnd) {
        s.recheck_due = None;
        if hidden {
            s.mode_recheck = false;
            s.fail_count = 0;
            s.retry_after = 0;
        } else if s.retry_after != u64::MAX {
            s.mode_recheck = false;
        }
    }
}

pub(crate) fn defer_due_rechecks(slots: &mut HashMap<isize, RehideSlot>, now: u64) {
    let next = now.saturating_add(REHIDE_RECHECK_MS);
    for s in slots.values_mut() {
        if s.recheck_due.is_some_and(|d| d <= now) { s.recheck_due = Some(next); }
    }
}

pub(crate) fn ensure_mode_recheck_due(slots: &mut HashMap<isize, RehideSlot>, now: u64) {
    let next = now.saturating_add(REHIDE_RECHECK_MS);
    for s in slots.values_mut() {
        if s.mode_recheck && now >= s.retry_after && s.recheck_due.is_none() { s.recheck_due = Some(next); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taskbar_class_event_and_identity_matching_are_exact() {
        assert!(is_replaced_taskbar_class("Shell_TrayWnd"));
        assert!(is_replaced_taskbar_class("Shell_SecondaryTrayWnd"));
        assert!(!is_replaced_taskbar_class("Shell_TrayWndExtra"));
        assert!(!is_replaced_taskbar_class("CabinetWClass"));
        assert!(is_taskbar_show_event(0x8002));
        assert!(is_taskbar_show_event(0x8018));
        assert!(!is_taskbar_show_event(0x8003));
        assert!(!is_taskbar_show_event(0x8001));
        assert!(explorer_identity_changed((11, 100), (11, 200)));
        assert!(explorer_identity_changed((11, 100), (22, 100)));
        assert!(!explorer_identity_changed((11, 100), (11, 100)));
        assert!(!explorer_identity_changed((11, 100), (0, 200)));
        assert!(!explorer_identity_changed((11, 100), (11, 0)));
    }

    #[test]
    fn place_mode_and_deferred_place_action_matrices() {
        assert_eq!(place_mode(true, false), PlaceMode::Skip);
        assert_eq!(place_mode(true, true), PlaceMode::Skip);
        assert_eq!(place_mode(false, false), PlaceMode::Immediate);
        assert_eq!(place_mode(false, true), PlaceMode::Defer);
        assert_eq!(deferred_place_action(false, false, false, false), DeferredPlaceAction::Skip);
        assert_eq!(deferred_place_action(true, true, false, false), DeferredPlaceAction::Skip);
        assert_eq!(deferred_place_action(true, false, true, false), DeferredPlaceAction::Skip);
        assert_eq!(deferred_place_action(true, false, false, true), DeferredPlaceAction::DeferAgain);
        assert_eq!(deferred_place_action(true, false, false, false), DeferredPlaceAction::Run);
    }

    #[test]
    fn rehide_skips_closing_restoring_and_hidden_without_spending_quota() {
        let slot = Some(RehideSlot { window_start: 1_000, count: 15, in_flight_until: 1_008, retry_after: 0, recheck_due: None, fail_count: 0, mode_recheck: false });
        let (next, decision) = decide_rehide(slot, 1_020, true, true);
        assert_eq!((decision, next), (RehideDecision::Skip, slot));
        let (next, decision) = decide_rehide(slot, 1_020, false, false);
        assert_eq!((decision, next), (RehideDecision::AlreadyHidden, slot));
        let (next, decision) = decide_rehide(slot, 1_020, true, false);
        assert_eq!((decision, next.unwrap().count), (RehideDecision::SubmitAsync, 16));
    }

    #[test]
    fn rehide_dedupes_rate_limits_and_preserves_state_across_window() {
        let mut slots = HashMap::new();
        let (primary, secondary) = (100isize, 200isize);
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_000, true, false), RehideDecision::SubmitAsync);
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_007, true, false), RehideDecision::Deduped);
        note_non_submit_recheck(&mut slots, primary, 1_007, RehideDecision::Deduped);
        assert_eq!(slots.get(&primary).unwrap().recheck_due, Some(1_057));
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_008, true, false), RehideDecision::SubmitAsync);
        for i in 2..REHIDE_MAX_PER_WINDOW {
            let now = 1_000 + u64::from(i) * REHIDE_DEDUPE_MS;
            assert_eq!(take_rehide_decision(&mut slots, primary, now, true, false), RehideDecision::SubmitAsync);
        }
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_500, true, false), RehideDecision::RateLimited);
        note_non_submit_recheck(&mut slots, primary, 1_500, RehideDecision::RateLimited);
        assert_eq!(slots.get(&primary).unwrap().recheck_due, Some(1_057));
        assert_eq!(take_rehide_decision(&mut slots, secondary, 1_500, true, false), RehideDecision::SubmitAsync);
        let boundary = RehideSlot { window_start: 1_000, count: 16, in_flight_until: 2_004, retry_after: 0, recheck_due: Some(2_050), fail_count: 2, mode_recheck: true };
        assert_eq!(decide_rehide(Some(boundary), 2_001, true, false).1, RehideDecision::Deduped);
        let (s2, d2) = decide_rehide(Some(boundary), 2_004, true, false);
        assert_eq!(d2, RehideDecision::SubmitAsync);
        let s2 = s2.unwrap();
        assert_eq!((s2.count, s2.fail_count, s2.mode_recheck, s2.recheck_due), (1, 2, true, Some(2_050)));
    }

    #[test]
    fn real_time_failures_back_off_exhaust_across_windows_and_cancel_timer() {
        let mut slots = HashMap::new();
        let primary = 100isize;
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_000, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_000, false), Some(1_200));
        for t in [1_008, 1_199] {
            assert_eq!(take_rehide_decision(&mut slots, primary, t, true, false), RehideDecision::BackedOff);
            note_non_submit_recheck(&mut slots, primary, t, RehideDecision::BackedOff);
            assert_eq!(slots.get(&primary).unwrap().recheck_due, Some(1_200));
        }
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_200, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_200, false), Some(1_700));
        for t in [1_208, 1_699] {
            assert_eq!(take_rehide_decision(&mut slots, primary, t, true, false), RehideDecision::BackedOff);
        }
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_700, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_700, false), Some(2_700));
        for t in [1_708, 2_699] {
            assert_eq!(take_rehide_decision(&mut slots, primary, t, true, false), RehideDecision::BackedOff);
        }
        assert_eq!(take_rehide_decision(&mut slots, primary, 2_700, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 2_700, false), None);
        for t in [2_708, 3_700, 5_000] {
            assert_eq!(take_rehide_decision(&mut slots, primary, t, true, false), RehideDecision::BackedOff);
            note_non_submit_recheck(&mut slots, primary, t, RehideDecision::BackedOff);
        }
        let s = slots.get(&primary).unwrap();
        assert!(s.mode_recheck && s.recheck_due.is_none() && s.retry_after == u64::MAX);
        assert_eq!(plan_timer_sync(Some(2_700), earliest_recheck_due(&slots), 2_700, false), TimerSync::Cancel);
        assert_eq!(rehide_backoff_delay(0), Some(50));
    }

    #[test]
    fn single_screen_failure_rearms_timer_while_repeated_success_keeps_it() {
        let mut slots = HashMap::new();
        let primary = 100isize;
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_000, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_000, true), Some(1_050));
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_008, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_008, true), Some(1_050));
        assert_eq!(plan_timer_sync(Some(1_050), earliest_recheck_due(&slots), 1_008, false), TimerSync::Keep);
        slots.get_mut(&primary).unwrap().in_flight_until = 0;
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_010, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_010, false), Some(1_210));
        assert_eq!(plan_timer_sync(Some(1_050), earliest_recheck_due(&slots), 1_010, false), TimerSync::Arm { due: 1_210, delay_ms: 200 });
    }

    #[test]
    fn success_and_low_freq_hidden_reconcile_recover_from_backoff() {
        let mut slots = HashMap::new();
        let primary = 100isize;
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_000, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_000, false), Some(1_200));
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_200, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_200, false), Some(1_700));
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_700, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_700, true), Some(1_750));
        let s = slots.get(&primary).unwrap();
        assert_eq!((s.fail_count, s.retry_after, s.recheck_due), (0, 0, Some(1_750)));
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_708, true, false), RehideDecision::SubmitAsync);

        for t in [1_800, 2_000, 2_500, 3_500] {
            assert_eq!(take_rehide_decision(&mut slots, primary, t, true, false), RehideDecision::SubmitAsync);
            record_rehide_result(&mut slots, primary, t, false);
        }
        assert_eq!(slots.get(&primary).unwrap().retry_after, u64::MAX);
        assert!(!should_reconcile_on_timer(slots.get(&primary).copied(), 4_000, true));
        assert!(should_reconcile_on_sweep(slots.get(&primary).copied(), 4_000, true));
        finish_reconcile_slot(&mut slots, primary, false);
        let s = slots.get(&primary).unwrap();
        assert!(s.mode_recheck && s.recheck_due.is_none() && s.retry_after == u64::MAX);
        ensure_mode_recheck_due(&mut slots, 4_000);
        assert_eq!(slots.get(&primary).unwrap().recheck_due, None);
        assert_eq!(plan_timer_sync(Some(3_500), earliest_recheck_due(&slots), 4_000, false), TimerSync::Cancel);
        assert_eq!(plan_timer_sync(None, earliest_recheck_due(&slots), 4_000, false), TimerSync::Keep);
        assert_eq!(take_rehide_decision(&mut slots, primary, 4_000, true, false), RehideDecision::BackedOff);
        // Window hides itself later: sweep still matches via preserved mode_recheck and restores fast path.
        assert!(!should_reconcile_on_timer(slots.get(&primary).copied(), 5_000, false));
        assert!(should_reconcile_on_sweep(slots.get(&primary).copied(), 5_000, false));
        finish_reconcile_slot(&mut slots, primary, true);
        let s = slots.get(&primary).unwrap();
        assert!(!s.mode_recheck && s.recheck_due.is_none() && s.fail_count == 0 && s.retry_after == 0);
        assert_eq!(take_rehide_decision(&mut slots, primary, 5_000, true, false), RehideDecision::SubmitAsync);
    }

    #[test]
    fn multi_monitor_backoff_and_reconcile_stay_independent() {
        let mut slots = HashMap::new();
        let (primary, secondary) = (100isize, 200isize);
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_000, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_000, true), Some(1_050));
        assert_eq!(take_rehide_decision(&mut slots, secondary, 1_010, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, secondary, 1_010, false), Some(1_210));
        assert_eq!(earliest_recheck_due(&slots), Some(1_050));
        assert!(!should_reconcile_on_timer(slots.get(&primary).copied(), 1_045, true));
        assert!(!should_reconcile_on_timer(slots.get(&secondary).copied(), 1_045, true));
        assert!(!should_reconcile_on_sweep(slots.get(&secondary).copied(), 1_045, true));
        assert!(should_reconcile_on_timer(slots.get(&primary).copied(), 1_050, true));
        assert!(!should_reconcile_on_timer(slots.get(&secondary).copied(), 1_050, true));
        finish_reconcile_slot(&mut slots, primary, true);
        assert_eq!(plan_timer_sync(None, earliest_recheck_due(&slots), 1_050, false), TimerSync::Arm { due: 1_210, delay_ms: 160 });
        assert!(should_reconcile_on_timer(slots.get(&secondary).copied(), 1_210, true));
        slots.get_mut(&secondary).unwrap().retry_after = u64::MAX;
        slots.get_mut(&secondary).unwrap().recheck_due = None;
        slots.get_mut(&secondary).unwrap().mode_recheck = true;
        assert!(!should_reconcile_on_timer(slots.get(&secondary).copied(), 2_000, true));
        assert!(should_reconcile_on_sweep(slots.get(&secondary).copied(), 2_000, true));
        assert_eq!(take_rehide_decision(&mut slots, primary, 2_000, true, false), RehideDecision::SubmitAsync);
        assert_eq!(rehide_timer_action(None, 100, false), TimerAction::IgnoreStale);
        assert_eq!(rehide_timer_action(Some(151), 102, false), TimerAction::IgnoreStale);
        assert_eq!(rehide_timer_action(Some(151), 150, false), TimerAction::IgnoreStale);
        assert_eq!(rehide_timer_action(Some(151), 151, false), TimerAction::RunAndClear);
        assert_eq!(rehide_timer_action(Some(151), 151, true), TimerAction::CancelAndSkip);
        assert_eq!(plan_timer_sync(Some(151), Some(200), 151, true), TimerSync::Cancel);
        assert_eq!(plan_timer_sync(None, Some(200), 151, true), TimerSync::Keep);
        assert_eq!(hide_if_shown_mode(true, true, true, true), HideIfShownMode::Skip);
        assert_eq!(hide_if_shown_mode(false, false, true, false), HideIfShownMode::SyncHide);
        assert_eq!(hide_if_shown_mode(false, false, false, true), HideIfShownMode::SyncHide);
        assert_eq!(hide_if_shown_mode(false, false, false, false), HideIfShownMode::Noop);
        defer_due_rechecks(&mut slots, 1_210);
        assert_eq!(slots.get(&secondary).unwrap().recheck_due, None);
        slots.get_mut(&secondary).unwrap().recheck_due = Some(1_200);
        defer_due_rechecks(&mut slots, 1_210);
        assert_eq!(slots.get(&secondary).unwrap().recheck_due, Some(1_260));
        slots.get_mut(&primary).unwrap().mode_recheck = true;
        slots.get_mut(&secondary).unwrap().mode_recheck = true;
        ensure_mode_recheck_due(&mut slots, 2_000);
        assert_eq!(slots.get(&primary).unwrap().recheck_due, Some(2_050));
        assert_eq!(slots.get(&secondary).unwrap().recheck_due, Some(1_260));
    }

    #[test]
    fn staggered_successes_preserve_later_recheck_deadline() {
        let mut slots = HashMap::new();
        let (primary, secondary) = (100isize, 200isize);
        assert_eq!(take_rehide_decision(&mut slots, primary, 1_000, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, primary, 1_000, true), Some(1_050));
        assert_eq!(take_rehide_decision(&mut slots, secondary, 1_040, true, false), RehideDecision::SubmitAsync);
        assert_eq!(record_rehide_result(&mut slots, secondary, 1_040, true), Some(1_090));
        assert!(slots.get(&secondary).unwrap().mode_recheck);
        assert!(should_reconcile_on_timer(slots.get(&primary).copied(), 1_050, true));
        assert!(!should_reconcile_on_timer(slots.get(&secondary).copied(), 1_050, true));
        assert!(!should_reconcile_on_sweep(slots.get(&secondary).copied(), 1_050, true));
        finish_reconcile_slot(&mut slots, primary, true);
        assert_eq!(earliest_recheck_due(&slots), Some(1_090));
        assert_eq!(plan_timer_sync(None, earliest_recheck_due(&slots), 1_050, false), TimerSync::Arm { due: 1_090, delay_ms: 40 });
        assert!(should_reconcile_on_timer(slots.get(&secondary).copied(), 1_090, true));
    }
}
