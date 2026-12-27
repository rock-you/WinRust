//! Tabs opened again after they were closed.
use super::tabs::open;
use std::{cell::RefCell, path::PathBuf};

thread_local!(static CLOSED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) }); // files of closed tabs, the last one at the end

/// The tab of `path` was closed.
pub(super) fn keep(path: PathBuf) {
    CLOSED.with_borrow_mut(|c| c.push(path));
}

/// Opens the file of the tab closed last; files that are gone by now are passed over.
pub(super) fn reopen() {
    if let Some(p) = CLOSED.with_borrow_mut(last_there) {
        open(p);
    }
}

fn last_there(closed: &mut Vec<PathBuf>) -> Option<PathBuf> {
    std::iter::from_fn(|| closed.pop()).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::last_there;

    #[test]
    fn the_last_closed_file_that_still_exists_comes_back() {
        let here = std::env::current_exe().unwrap();
        let gone = here.with_extension("no-such-file");
        let mut closed = vec![here.clone(), gone.clone(), here.clone(), gone];
        assert_eq!(last_there(&mut closed), Some(here.clone()));
        assert_eq!(last_there(&mut closed), Some(here));
        assert_eq!(last_there(&mut closed), None);
        assert!(closed.is_empty());
    }
}
