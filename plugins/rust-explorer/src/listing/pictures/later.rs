//! rust-explorer: pictures the Shell finishes later (WM_PICTURE, `sh/later.rs`), and un-asking rows whose
//! queued ask was pruned by a viewport move or a rename (#4267).

use super::*;

/// Queued asks a viewport move pruned (`thumbq::look_at`): their rows go back to unasked by identity, so a
/// later paint there asks afresh instead of showing a placeholder for an ask that no longer exists (#4267).
pub(crate) fn unask(pruned: &[thumbq::Ask]) {
    for a in pruned {
        set_pending_state(a.era, a.row, &norm_path_key(&a.path), a.time, a.size, -2);
    }
}

/// WM_PICTURE: O(1) filter against `PENDING_LATER` so only files that actually returned `WTS_E_EXTRACTIONPENDING`
/// re-queue for their finished thumbnail (#3040).
pub(crate) unsafe fn made_later(wp: WPARAM, lp: LPARAM) {
    let Some(path) = (unsafe { sh::picture_path(wp, lp) }) else { return };
    crate::preview::made_later(&path);
    let key = norm_path_key(&path);
    let era = wm::LISTING.current();
    let expected = {
        let mut p = pending_later().lock().unwrap_or_else(|e| e.into_inner());
        p.era == era && p.paths.remove(&key)
    };
    if !expected { return; }
    negative().lock().unwrap_or_else(|e| e.into_inner()).remove_path(&key);
    let hit = ST.with_borrow(|st| if st.thumbs {
        asked_row(&st.dir, &st.rows, &path).map(|i| (i, st.rows[i].time, st.rows[i].size))
    } else { None });
    if let Some((row, time, size)) = hit {
        // Counted like every other ask (#4267); a refusal un-asks the row so the drain's retry or the
        // next paint near it asks again instead of stranding it pending with nothing queued.
        let ask = thumbq::Ask { era, cgen: cache_gen(), row, path, make: false, time, size };
        if !thumbq::THUMBS.push_admitted(ask, || wm::LISTING.current()) {
            set_pending_state(era, row, &key, time, size, -2);
        }
    }
}

/// The row of `path` in `dir` that is still waiting for a real thumbnail (`r.thumb == -1`).
pub(super) fn asked_row(dir: &Path, rows: &[Row], path: &Path) -> Option<usize> {
    let path = path.to_string_lossy();
    rows.iter().position(|r| !r.hdr && r.thumb == -1 && same_path(&crate::exact::row_path(dir, &r.name).to_string_lossy(), &path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, time: u64, thumb: i32) -> Row { Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time, icon: -1, thumb, hdr: false, grp: -1 } }

    #[test]
    fn a_picture_made_later_goes_to_pending_rows_only() {
        let hits = [row("done.png", 1, 3), row("unasked.png", 1, -2), row(r"D:\other\pending.png", 1, -1), row("nothumb.txt", 1, NO_THUMB)];
        let at = |p: &str| asked_row(Path::new(r"D:\photos"), &hits, Path::new(p));
        assert_eq!(at(r"D:\Photos\done.png"), None);
        assert_eq!(at(r"D:\photos\unasked.png"), None);
        assert_eq!(at(r"D:\other\pending.png"), Some(2));
        assert_eq!(at(r"D:\photos\nothumb.txt"), None);
    }
}
