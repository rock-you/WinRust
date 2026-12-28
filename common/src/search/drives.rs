use std::{sync::{OnceLock, atomic::{AtomicUsize, Ordering::Relaxed}}, thread};

/// Overlap independent rs pipe requests, retaining drive order and successful empty replies.
/// Each server already parallelizes its scan, so use at most two helpers plus the caller,
/// even when Explorer supplies all 26 letters. Nobody touches a volume to discover services.
pub fn drive_replies(drives: &[char], query: impl Fn(char) -> Option<String> + Sync) -> Vec<String> {
    if drives.len() <= 1 {
        return drives.iter().copied().filter_map(query).collect();
    }

    let next = AtomicUsize::new(0);
    let replies: Vec<_> = drives.iter().map(|_| OnceLock::new()).collect();
    let worker = || loop {
        let i = next.fetch_add(1, Relaxed);
        let Some(&d) = drives.get(i) else { break };
        if let Some(reply) = query(d) {
            let _ = replies[i].set(reply);
        }
    };
    thread::scope(|scope| {
        for _ in 1..drives.len().min(3) {
            // If a helper cannot start, the caller still drains the queue.
            if thread::Builder::new().spawn_scoped(scope, worker).is_err() { break; }
        }
        worker();
    });
    replies.into_iter().filter_map(OnceLock::into_inner).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, mpsc, atomic::{AtomicUsize, Ordering::Relaxed}};
    use std::time::Duration;

    #[test]
    fn later_drive_can_answer_while_first_is_waiting() {
        let (send, receive) = mpsc::channel();
        let receive = Mutex::new(receive);
        let replies = drive_replies(&['C', 'D', 'E', 'F'], |d| match d {
            'C' => {
                receive.lock().unwrap().recv_timeout(Duration::from_secs(2)).expect("D must not wait for C");
                Some("first".into())
            }
            'D' => { send.send(()).unwrap(); Some("second".into()) }
            'E' => None,
            _ => Some(String::new()),
        });
        assert_eq!(replies, ["first", "second", ""]);
    }

    #[test]
    fn absent_services_and_single_drive_need_no_workers() {
        let caller = std::thread::current().id();
        assert!(drive_replies(&[], |_| panic!("no drives")).is_empty());
        assert!(drive_replies(&['C'], |_| {
            assert_eq!(std::thread::current().id(), caller);
            None
        }).is_empty());
        assert_eq!(drive_replies(&['C'], |_| Some(String::new())), [""]);
    }

    #[test]
    fn all_letters_are_asked_once_with_bounded_concurrency() {
        let letters: Vec<_> = ('A'..='Z').collect();
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let replies = drive_replies(&letters, |d| {
            peak.fetch_max(active.fetch_add(1, Relaxed) + 1, Relaxed);
            std::thread::yield_now();
            active.fetch_sub(1, Relaxed);
            Some(d.to_string())
        });
        assert_eq!(replies.concat(), "ABCDEFGHIJKLMNOPQRSTUVWXYZ");
        assert!(peak.load(Relaxed) <= 3);
    }
}
