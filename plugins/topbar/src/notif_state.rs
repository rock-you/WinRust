//! Pure notification deduplication, polling backoff, trailing-retry state, read diagnostics, and cache rules.

use super::notif::Note;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant, SystemTime};

pub(super) const EVENT_MIN_GAP: Duration = Duration::from_millis(200);
pub(super) const MAX_SEEN: usize = 1024;
pub(super) const RECONCILE_FLOOR: Duration = Duration::from_secs(600);

// GetNotificationsAsync can make WpnUserService rewrite hundreds of MiB even when no toast changed.
// Use file timestamps and sizes as hints only; never read wpndatabase.db contents.
pub(super) type Stamp = [Option<(SystemTime, u64)>; 2];

pub(super) fn stamp() -> Stamp {
    let Some(root) = std::env::var_os("LOCALAPPDATA") else { return [None; 2] };
    let dir = std::path::PathBuf::from(root).join(r"Microsoft\Windows\Notifications");
    ["wpndatabase.db", "wpndatabase.db-wal"].map(|name| {
        let file = dir.join(name).metadata().ok()?;
        Some((file.modified().ok()?, file.len()))
    })
}

pub(super) struct Snapshot {
    pub(super) files: Stamp,
    pub(super) at: Instant,
    pub(super) delay: Duration,
}

impl Snapshot {
    pub(super) fn due(&self, files: Stamp, age: Duration) -> bool {
        age >= RECONCILE_FLOOR || (files != self.files && age >= self.delay)
    }
    pub(super) fn due_for_event(&self, age: Duration) -> bool { age >= EVENT_MIN_GAP }
    pub(super) fn next_delay(last: Option<&Self>, unchanged: bool) -> Duration {
        match last { Some(s) if unchanged => (s.delay * 2).min(Duration::from_secs(30)), _ => Duration::from_secs(4) }
    }
}

/// Outcome of an event-driven watcher poll attempt so suppressed events schedule a single trailing retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PollOutcome { Started, Deferred { retry_in_ms: u32, first: Instant }, Disabled }

/// Metadata-only counters describing one `UserNotificationListener` read (zero private text/AUMID/IDs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReadStats {
    pub(crate) raw: usize,
    pub(crate) listed: usize,
    pub(crate) cached: usize,
    pub(crate) drop_visual: usize,
    pub(crate) drop_binding: usize,
    pub(crate) drop_empty: usize,
    pub(crate) drop_err: usize,
    pub(crate) read_err_hr: Option<u32>,
}

impl ReadStats {
    pub(crate) fn drop_total(&self) -> usize { self.drop_visual + self.drop_binding + self.drop_empty + self.drop_err }
}

/// Coalesces events arriving during `EVENT_MIN_GAP` or while `BUSY` is held into one trailing retry.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RetryState {
    pub(crate) dirty: bool,
    pub(crate) first_event: Option<Instant>,
    pub(crate) busy_skips: u32,
    pub(crate) gap_skips: u32,
}

impl RetryState {
    pub(crate) fn defer_busy(&mut self, first: Instant) -> Instant {
        let earliest = self.first_event.map_or(first, |prev| prev.min(first));
        self.first_event = Some(earliest); self.dirty = true; self.busy_skips = self.busy_skips.saturating_add(1); earliest
    }
    pub(crate) fn defer_gap(&mut self, first: Instant) -> Instant {
        let earliest = self.first_event.map_or(first, |prev| prev.min(first));
        self.first_event = Some(earliest); self.dirty = true; self.gap_skips = self.gap_skips.saturating_add(1); earliest
    }
    pub(crate) fn take_started(&mut self) -> (bool, u32, u32, Option<Instant>) {
        let out = (self.dirty, self.busy_skips, self.gap_skips, self.first_event);
        *self = Self::default();
        out
    }
}

/// Cached parsed toast entry keyed by WinRT notification `Id`, fingerprinted by `CreationTime` (100 ns UTC).
#[derive(Clone)]
pub(crate) struct CachedNote {
    pub(crate) creation_100ns: i64,
    pub(crate) note: Note,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) time: String,
}

pub(crate) fn cache_matches(entry: &CachedNote, creation_100ns: i64, force_full: bool) -> bool {
    !force_full && creation_100ns > 0 && entry.creation_100ns == creation_100ns
}

pub(crate) fn prune_note_cache(cache: &mut HashMap<u32, CachedNote>, live_ids: &HashSet<u32>) {
    cache.retain(|id, _| live_ids.contains(id));
}

/// Pure QUNS gate for WinRust toast banners: accepts `QUNS_ACCEPTS_NOTIFICATIONS` (5), `QUNS_APP` (7),
/// API error (`None`), and `QUNS_BUSY` (2) for compatibility with shells/apps reporting `QUNS_BUSY` on normal desktops.
pub(crate) fn quns_allows_toast(quns: Option<i32>) -> bool { !matches!(quns, Some(1 | 3 | 4 | 6)) }

/// Pure batch limiter matching `notify_ui`'s visible + queued capacity rather than Calendar's `ROWS`.
pub(crate) fn take_fresh_batch(new: Vec<Note>) -> Vec<Note> {
    new.into_iter().take(crate::notify_ui::model::MAX_VISIBLE + crate::notify_ui::model::MAX_PENDING).collect()
}

pub(super) fn one_line(parts: &[String]) -> String { parts.iter().flat_map(|p| p.split_whitespace()).collect::<Vec<_>>().join(" ") }
#[cfg(test)]
pub(super) fn same_app(source: &str, window: &str) -> bool { !source.is_empty() && source.eq_ignore_ascii_case(window) }

#[derive(Default)]
pub(super) struct Seen { pub(super) live: HashSet<u32>, pub(super) recent: VecDeque<u32>, pub(super) recent_set: HashSet<u32> }

impl Seen {
    pub(super) fn remember_recent(&mut self, id: u32) {
        if self.live.contains(&id) || !self.recent_set.insert(id) { return; }
        self.recent.push_back(id);
        while self.recent.len() > MAX_SEEN {
            if let Some(old) = self.recent.pop_front() { self.recent_set.remove(&old); }
        }
    }
    fn take_recent(&mut self, id: u32) { if self.recent_set.remove(&id) { self.recent.retain(|&x| x != id); } }
}

pub(super) fn record_seen(seen: &mut Option<Seen>, ids: &[u32]) {
    if let Some(s) = seen.as_mut() { for &id in ids { s.remember_recent(id); } }
}
pub(super) fn remember_listed(seen: &mut Option<Seen>, now: &[Note]) { let _ = fresh(seen, now); }
pub(super) fn mark_seen_in(seen: &mut Option<Seen>, listed: Option<&[Note]>, id: u32) {
    if seen.is_none() && let Some(now) = listed { remember_listed(seen, now); }
    seen.get_or_insert_with(Seen::default).remember_recent(id);
}

pub(super) fn fresh(seen: &mut Option<Seen>, now: &[Note]) -> Vec<Note> {
    let new_live: HashSet<u32> = now.iter().map(|n| n.id).collect();
    match seen.as_mut() {
        None => { *seen = Some(Seen { live: new_live, ..Seen::default() }); Vec::new() }
        Some(s) => {
            let new: Vec<Note> = now.iter().filter(|n| !s.live.contains(&n.id) && !s.recent_set.contains(&n.id)).cloned().collect();
            for n in now { s.take_recent(n.id); }
            let old_live = std::mem::replace(&mut s.live, new_live);
            for id in old_live { if !s.live.contains(&id) { s.remember_recent(id); } }
            new
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(id: u32) -> Note { Note { id, aumid: String::new(), app: String::new(), text: String::new() } }
    fn ids(v: Vec<Note>) -> Vec<u32> { v.into_iter().map(|n| n.id).collect() }

    #[test]
    fn only_an_exact_nonempty_app_id_can_route_a_toast() {
        assert!(same_app("Mail!App", "mail!app") && !same_app("", "") && !same_app("Mail", "Mail!App"));
    }

    #[test]
    fn fresh_dedup_transient_empty_and_dismiss_guards() {
        let mut seen = None;
        record_seen(&mut seen, &[10]);
        assert!(seen.is_none());
        assert!(fresh(&mut seen, &[note(1), note(2)]).is_empty());
        assert_eq!(ids(fresh(&mut seen, &[note(3), note(2)])), [3]);
        assert!(fresh(&mut seen, &[]).is_empty());
        assert!(fresh(&mut seen, &[note(2), note(3)]).is_empty());
        record_seen(&mut seen, &[10, 11]);
        assert!(fresh(&mut seen, &[note(2), note(10), note(11)]).is_empty());
        for id in 2..=MAX_SEEN as u32 + 50 { let _ = fresh(&mut seen, &[note(2), note(id)]); }
        let state = seen.as_ref().unwrap();
        assert!(state.recent.len() <= MAX_SEEN && state.recent.len() == state.recent_set.len());
    }

    #[test]
    fn idle_ticks_skip_enumeration_and_backoff_resets_on_change() {
        let files = [Some((SystemTime::UNIX_EPOCH, 1)), None];
        let mut s = Snapshot { files, at: Instant::now(), delay: Duration::from_secs(4) };
        assert!(!s.due(files, Duration::from_secs(300)) && !s.due([None; 2], Duration::from_secs(1)));
        assert!(s.due([None; 2], Duration::from_secs(4)) && s.due(files, Duration::from_secs(600)));
        let delays: Vec<_> = (0..5).map(|_| { s.delay = Snapshot::next_delay(Some(&s), true); s.delay }).collect();
        assert_eq!(delays, [8, 16, 30, 30, 30].map(Duration::from_secs));
        assert_eq!(Snapshot::next_delay(Some(&s), false), Duration::from_secs(4));
        assert!(!s.due_for_event(Duration::from_millis(50)) && s.due_for_event(Duration::from_millis(200)));
    }

    #[test]
    fn toast_lines_and_calendar_viewed_guards() {
        assert_eq!(one_line(&["Title".into(), "two\r\n lines".into(), String::new()]), "Title two lines");
        let mut seen = None;
        assert!(fresh(&mut seen, &[note(1)]).is_empty());
        remember_listed(&mut seen, &[note(2), note(1)]);
        assert!(fresh(&mut seen, &[note(2), note(1)]).is_empty());
        mark_seen_in(&mut seen, Some(&[note(5)]), 5);
        assert!(fresh(&mut seen, &[note(5)]).is_empty());
    }

    #[test]
    fn retry_state_preserves_earliest_event_and_clears_on_start() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_millis(60);
        let mut r = RetryState::default();
        assert_eq!(r.defer_busy(t1), t1);
        assert_eq!(r.defer_gap(t0), t0);
        assert!(r.dirty && r.busy_skips == 1 && r.gap_skips == 1);
        assert_eq!(r.take_started(), (true, 1, 1, Some(t0)));
        assert!(!r.dirty && r.take_started() == (false, 0, 0, None));
    }

    #[test]
    fn cache_matches_only_same_nonzero_creation_time_and_prunes_stale_ids() {
        let mut cache = HashMap::new();
        let entry = CachedNote { creation_100ns: 1234, note: note(7), title: "A".into(), body: "B".into(), time: "12:00".into() };
        assert!(cache_matches(&entry, 1234, false) && !cache_matches(&entry, 1235, false));
        assert!(!cache_matches(&entry, 1234, true) && !cache_matches(&entry, 0, false));
        cache.insert(7, entry.clone());
        cache.insert(8, CachedNote { note: note(8), ..entry });
        prune_note_cache(&mut cache, &HashSet::from([7]));
        assert!(cache.contains_key(&7) && !cache.contains_key(&8));
    }

    #[test]
    fn quns_gate_and_batch_size() {
        assert!(quns_allows_toast(None) && quns_allows_toast(Some(2)) && quns_allows_toast(Some(5)) && quns_allows_toast(Some(7)));
        for blocked in [1, 3, 4, 6] { assert!(!quns_allows_toast(Some(blocked))); }
        assert_eq!(take_fresh_batch((0..30).map(note).collect()).len(), crate::notify_ui::model::MAX_VISIBLE + crate::notify_ui::model::MAX_PENDING);
    }
}
