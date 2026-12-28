//! The 30-second retry's choices, over plain facts: which players go (for sync to make again) and which play on a
//! device of their own because the shared one refused them or would not decode their video.

/// Retries a fallback lasts before the shared device is tried again: 10 = 5 minutes, doubling each time it fails again.
const FIRST: u32 = 10;
const MOST: u32 = 960; // 8 hours

/// A player as the retry sees it.
pub(super) struct Seen<K> {
    pub key: K,
    pub failed: bool,
    pub shared: bool, // made on the shared device
    pub decode: bool, // failed for a reason other than its file
}

/// A player that would not play on the shared device.
struct Own<K> {
    key: K,
    wait: u32,
    left: u32, // retries until the shared device is tried again; 0 = it is
}

pub(crate) struct Fallback<K>(Vec<Own<K>>);

impl<K: PartialEq + Clone> Fallback<K> {
    pub(crate) fn new() -> Self {
        Fallback(vec![])
    }

    /// The player for `key` is to be made with a device of its own.
    pub(crate) fn own(&self, key: &K) -> bool {
        self.0.iter().any(|o| o.key == *key && o.left > 0)
    }

    /// The player for `key` would not play on the shared device: a device of its own for a while, twice as long as last time.
    pub(crate) fn fell_back(&mut self, key: &K) {
        match self.0.iter_mut().find(|o| o.key == *key) {
            Some(o) => {
                o.wait = (o.wait * 2).min(MOST);
                o.left = o.wait;
            }
            None => self.0.push(Own { key: key.clone(), wait: FIRST, left: FIRST }),
        }
    }

    /// One retry; true per player = keep it. `lost`: the shared device is gone, and every player on it.
    pub(super) fn retry(&mut self, players: &[Seen<K>], lost: bool) -> Vec<bool> {
        if lost {
            self.0.clear(); // a new device may well take them
        }
        let mut back = vec![]; // fallbacks that ran out: their player is made again on the shared device
        for o in self.0.iter_mut().filter(|o| o.left > 0) {
            o.left -= 1;
            if o.left == 0 {
                back.push(o.key.clone());
            }
        }
        for p in players.iter().filter(|p| p.failed) {
            if p.shared && p.decode && !lost {
                self.fell_back(&p.key);
            } else if let Some(o) = self.0.iter_mut().find(|o| o.key == p.key) {
                o.left = 0; // its file, or its own device failed too: the shared one again
            }
        }
        players.iter().map(|p| !(p.failed || lost && p.shared || !p.shared && back.contains(&p.key))).collect()
    }

    /// A new shared device: players made without one go, to be made again on it; those on a fallback stay.
    pub(super) fn new_device(&self, players: &[Seen<K>]) -> Vec<bool> {
        players.iter().map(|p| p.shared || self.own(&p.key)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(key: &'static str, failed: bool, shared: bool, decode: bool) -> Seen<&'static str> {
        Seen { key, failed, shared, decode }
    }

    #[test]
    fn a_lost_device_drops_its_players_and_a_new_one_takes_the_rest() {
        let mut f = Fallback::new();
        let players = [seen("a", false, true, false), seen("b", false, false, false)];
        assert_eq!(f.retry(&players, true), [false, true]);
        assert_eq!(f.new_device(&[seen("b", false, false, false)]), [false]);
    }

    #[test]
    fn a_device_made_later_takes_the_players_made_without_one() {
        let f = Fallback::new();
        assert_eq!(f.new_device(&[seen("a", false, false, false), seen("b", false, false, false)]), [false, false]);
    }

    #[test]
    fn a_decode_failure_falls_back_for_a_while_then_tries_shared_again() {
        let mut f = Fallback::new();
        assert_eq!(f.retry(&[seen("a", true, true, true)], false), [false]);
        assert!(f.own(&"a"));
        let mine = [seen("a", false, false, false)];
        for _ in 1..FIRST {
            assert_eq!(f.retry(&mine, false), [true]);
        }
        assert_eq!(f.retry(&mine, false), [false]); // made again on the shared device
        assert!(!f.own(&"a"));
        f.retry(&[seen("a", true, true, true)], false); // fails again: twice as long
        assert_eq!(f.0[0].left, 2 * FIRST);
    }

    #[test]
    fn a_fallback_survives_a_new_device_until_it_runs_out() {
        let mut f = Fallback::new();
        f.retry(&[seen("a", true, true, true)], false);
        assert_eq!(f.new_device(&[seen("a", false, false, false), seen("b", false, false, false)]), [true, false]);
    }

    #[test]
    fn a_player_the_shared_device_refused_tries_it_again_later() {
        let mut f = Fallback::new();
        f.fell_back(&"a");
        let mine = [seen("a", false, false, false)];
        for _ in 1..FIRST {
            assert_eq!(f.retry(&mine, false), [true]);
        }
        assert_eq!(f.retry(&mine, false), [false]);
        f.fell_back(&"a"); // refused again
        assert_eq!(f.0[0].left, 2 * FIRST);
    }

    #[test]
    fn a_missing_file_does_not_fall_back() {
        let mut f = Fallback::new();
        assert_eq!(f.retry(&[seen("a", true, true, false)], false), [false]);
        assert!(!f.own(&"a"));
    }

    #[test]
    fn a_fallback_holds_for_its_video_only() {
        let mut f = Fallback::new();
        f.retry(&[seen("a", true, true, true)], false);
        assert!(f.own(&"a") && !f.own(&"b"));
    }

    #[test]
    fn a_failing_own_device_sends_the_player_back_to_the_shared_one() {
        let mut f = Fallback::new();
        f.retry(&[seen("a", true, true, true)], false);
        assert_eq!(f.retry(&[seen("a", true, false, true)], false), [false]);
        assert!(!f.own(&"a"));
    }

    #[test]
    fn the_wait_stops_doubling_at_its_most() {
        let mut f = Fallback::new();
        for _ in 0..12 {
            f.retry(&[seen("a", true, true, true)], false);
        }
        assert_eq!(f.0[0].left, MOST);
    }
}
