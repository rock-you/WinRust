//! A single cancellable depth-first walk with a shared budget for the entire listing.
use super::*;

pub(super) struct Pace {
    pub(super) era: u32,
    pub(super) hwnd: usize,
    pub(super) meter: Option<Meter>,
    pub(super) checked: Instant,
    pub(super) slice: Instant,
    pub(super) visited: usize,
    pub(super) limit: Option<usize>,
    pub(super) slow: bool,
    pub(super) cap: usize,
}
impl Pace {
    pub(super) fn ready(&mut self) -> bool {
        if cancelled(self.era) {
            return false;
        }
        // Yield only while walking uncached directories. Cache hits do not
        // incur a timer or a delay, and HDDs already have a per-directory delay.
        if self.visited > 0 && self.meter.is_some() && !self.slow && self.slice.elapsed() >= Duration::from_millis(8) {
            std::thread::sleep(Duration::from_millis(10));
            self.slice = Instant::now();
            if cancelled(self.era) {
                return false;
            }
        }
        if self.checked.elapsed() < Duration::from_millis(100) {
            return true;
        }
        loop {
            if cancelled(self.era) {
                return false;
            }
            if !jobs::busy()
                && (self.hwnd == 0 || unsafe { IsIconic(self.hwnd as HWND) == 0 })
                && !self.meter.as_mut().is_some_and(Meter::busy)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
            self.slice = Instant::now();
        }
        self.checked = Instant::now();
        true
    }
}

pub(super) fn identity(path: &Path, serial: u32) -> Option<u64> {
    let (_, vol, id) = journal::directory(path)?;
    (vol == serial).then_some(id)
}

// Directory totals are committed post-order. An unreadable, cancelled, or
// budget-limited subtree never contributes a partial total to its parent.
pub(super) fn walk_known(root: &Path, root_id: u64, parent: u64, idx: &mut Index, pace: &mut Pace) -> Option<u64> {
    enum Step {
        Enter(PathBuf, u64, Option<u64>),
        Finish(u64, u64, u64, Vec<u64>, Vec<u32>),
    }
    let mut stack = vec![Step::Enter(root.to_owned(), parent, Some(root_id))];
    let mut budget = 32;
    let mut sum = 0u64;
    let mut cacheable = idx.journal != 0;
    while let Some(step) = stack.pop() {
        if cancelled(pace.era) {
            return None;
        }
        match step {
            Step::Enter(path, parent, known) => {
                if !pace.ready() {
                    return None;
                }
                let id = known.or_else(|| identity(&path, idx.serial))?;
                if let Some(n) = idx.lookup(id, parent) {
                    sum = sum.checked_add(n)?;
                    continue;
                }
                if pace.limit.is_some_and(|max| pace.visited >= max) {
                    return None;
                }
                if stack.is_empty() {
                    idx.reserve_walk(pace.cap);
                }
                if pace.slow {
                    std::thread::sleep(Duration::from_millis(16));
                }
                pace.visited += 1;
                let start = sum;
                let cap = pace.cap;
                let mut count = 0usize;
                let mut links = Vec::new();
                let mut singles = Vec::new();
                let wide = wide_path(&path);
                let mut scratch = wide.clone();
                let Listed::Ok(bytes, subs) = scan_entries(
                    &wide,
                    &mut budget,
                    || {
                        count += 1;
                        cancelled(pace.era) || (count.is_multiple_of(128) && !pace.ready())
                    },
                    |entry| {
                        let (bytes, id, n) = stat::size(&mut scratch, &entry.cFileName)?;
                        if cacheable {
                            if singles.len() / 7 + links.len() >= cap {
                                cacheable = false;
                            } else if n > 1 {
                                links.push(id);
                            } else {
                                singles.push(tag(id));
                            }
                        }
                        Some(bytes)
                    },
                ) else {
                    return None;
                };
                sum = sum.checked_add(bytes)?;
                links.sort_unstable();
                links.dedup();
                stack.push(Step::Finish(id, parent, start, links, singles));
                for sub in subs {
                    stack.push(Step::Enter(PathBuf::from(OsString::from_wide(&sub)), id, None));
                }
            }
            Step::Finish(id, parent, start, links, singles) => {
                if idx.used() + links.len() + singles.len().div_ceil(7) >= pace.cap {
                    cacheable = false;
                }
                if cacheable {
                    idx.single_count += singles.len();
                    if let Some(old) = idx.nodes.insert(id, Node { parent, bytes: sum - start, singles: singles.into_boxed_slice() }) {
                        idx.single_count -= old.singles.len();
                    }
                    idx.link_count += links.len();
                    for file in links {
                        idx.links.entry(file).or_default().push(id);
                    }
                }
            }
        }
    }
    Some(sum)
}
