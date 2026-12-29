//! Coalesce worker replies. One list pass, details refresh and sort per burst.
//! The notification contains no pointer; stale replies cannot outlive a folder.
use super::*;

#[derive(Clone, Copy)]
struct Value {
    time: u64,
    bytes: u64,
    estimate: bool,
}
type Rows = HashMap<String, Value>;
static PENDING: Mutex<Option<(u32, Rows)>> = Mutex::new(None);

pub(super) struct Batch<'a> {
    request: &'a Request,
    rows: Rows,
    last: Instant,
}

impl<'a> Batch<'a> {
    pub fn new(request: &'a Request) -> Self {
        Self { request, rows: Rows::new(), last: Instant::now() }
    }
    pub fn add(&mut self, i: usize, bytes: u64, estimate: bool) {
        let (name, time) = &self.request.items[i];
        self.rows.insert(name.clone(), Value { time: *time, bytes, estimate });
        if self.last.elapsed() >= Duration::from_millis(45) {
            self.flush();
        }
    }
    pub fn flush(&mut self) {
        let r = self.request;
        if self.rows.is_empty() || cancelled(r.era) {
            return;
        }
        let Ok(mut pending) = PENDING.lock() else { return };
        if cancelled(r.era) {
            return;
        }
        self.last = Instant::now();
        if let Some((era, rows)) = pending.as_mut()
            && *era == r.era
        {
            rows.extend(self.rows.drain());
            return;
        }
        *pending = Some((r.era, std::mem::take(&mut self.rows)));
        if unsafe { PostMessageW(r.hwnd as HWND, wm::WM_SIZE_RESULTS, r.era as usize, 0) } == 0 {
            *pending = None;
        }
    }
}

fn take(era: u32) -> Option<Rows> {
    let mut pending = PENDING.lock().ok()?;
    if pending.as_ref()?.0 != era {
        return None;
    }
    pending.take().map(|(_, rows)| rows)
}

fn apply(rows: &Rows, r: &mut Row) -> Option<u64> {
    if !r.dir || r.hdr {
        return None;
    }
    let val = rows.get(&r.name)?;
    if val.time != r.time {
        return None;
    }
    note(&r.name, val.estimate.then_some(val.bytes));
    r.size = if val.estimate { SIZE_UNKNOWN } else { val.bytes };
    Some(val.bytes)
}

pub(crate) fn deliver(h: HWND, era: u32) {
    let Some(rows) = take(era) else { return };
    if cancelled(era) || ui::searching() || !enabled() {
        return;
    }
    let (list, main, first, last, max) = ST.with_borrow_mut(|st| {
        let mut first = usize::MAX;
        let mut last = 0;
        let mut max = 0;
        for (i, row) in st.rows.iter_mut().enumerate() {
            if let Some(n) = apply(&rows, row) {
                first = first.min(i);
                last = i;
                max = max.max(n);
            }
        }
        for row in st.hidden.iter_mut().flatten() {
            apply(&rows, row);
        }
        (st.list, st.main_list, first, last, max)
    });
    if first == usize::MAX {
        return;
    }
    put(list, LVM_REDRAWITEMS, first, last as isize);
    unsafe {
        ui::status_dirty(h);
        ui::folder_size_fits(main, max);
        if SORT_COL.load(Relaxed) == 3 {
            SetTimer(h, RESORT_TIMER, 120, None);
        }
    }
    details::refresh();
}

#[cfg(test)]
pub(super) fn values(era: u32) -> Vec<(u64, isize)> {
    take(era).unwrap_or_default().into_values().map(|v| (v.bytes, v.estimate as isize)).collect()
}

#[test]
fn estimate_replaces_an_older_exact_size_only_for_the_same_row() {
    let mut r = Row { avail: 0, name: "x".into(), time: 1, display_date: None, dir: true, hdr: false, grp: 0, icon: -1, thumb: -1, size: 50 };
    let mut rows = Rows::new();
    rows.insert("x".into(), Value { time: 2, bytes: 70, estimate: true });
    assert_eq!(apply(&rows, &mut r), None);
    assert_eq!(r.size, 50);
    r.time = 2;
    assert_eq!(apply(&rows, &mut r), Some(70));
    assert_eq!(r.size, SIZE_UNKNOWN);
    assert!(preview("x").unwrap().starts_with('≈'));
    rows.insert("x".into(), Value { time: 2, bytes: 80, estimate: false });
    apply(&rows, &mut r);
    assert_eq!(r.size, 80);
    assert!(preview("x").is_none());
}
