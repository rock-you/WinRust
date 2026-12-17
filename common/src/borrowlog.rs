//! A `RefCell` that remembers which borrows are open and from where. The desktop-freeze class of bug is a
//! thread-local `RefCell` still borrowed when a synchronous call re-enters the same thread (a window message
//! sent from inside the borrow) — the panic reads "already borrowed" and only its backtrace hinted at the
//! chain. Wrap the cells the window procedures share in [`Audited`], and when that panic happens again the
//! crash hook (winrust_common::crash) writes the open borrows and their call sites into crash.log directly:
//! the conflict point is named, not guessed from a trace.

#![allow(unsafe_op_in_unsafe_fn)]
use std::{
    cell::{Ref, RefCell, RefMut},
    ops::{Deref, DerefMut},
    panic::Location,
};

struct Held {
    at: &'static Location<'static>,
    shared: bool,
    id: u64,
}

thread_local! {
    static HELD: RefCell<Vec<Held>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// A `RefCell` whose open borrows the panic hook can list. The borrow guards work like the plain ones;
/// dropping releases the record, and guards may drop out of order.
pub struct Audited<T> {
    cell: RefCell<T>,
}

impl<T> Audited<T> {
    pub const fn new(v: T) -> Self {
        Self { cell: RefCell::new(v) }
    }

    /// Shared borrow; the call site is remembered until the guard drops. Err = someone holds it already —
    /// that holder is exactly what `snapshot` shows the panic hook.
    #[track_caller]
    pub fn borrow(&self) -> Result<Share<'_, T>, std::cell::BorrowError> {
        let at = Location::caller();
        let inner = self.cell.try_borrow()?;
        Ok(Share { inner, id: record(true, at) })
    }

    /// Exclusive borrow; the call site is remembered until the guard drops.
    #[track_caller]
    pub fn borrow_mut(&self) -> Result<Own<'_, T>, std::cell::BorrowMutError> {
        let at = Location::caller();
        let inner = self.cell.try_borrow_mut()?;
        Ok(Own { inner, id: record(false, at) })
    }
}

fn record(shared: bool, at: &'static Location<'static>) -> u64 {
    let id = NEXT_ID.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    HELD.with_borrow_mut(|v| v.push(Held { at, shared, id }));
    id
}

/// A shared borrow: read-only access plus the audit entry.
pub struct Share<'a, T> {
    inner: Ref<'a, T>,
    id: u64,
}
impl<T> Drop for Share<'_, T> {
    fn drop(&mut self) {
        HELD.with_borrow_mut(|v| v.retain(|h| h.id != self.id));
    }
}
impl<T> Deref for Share<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.inner
    }
}

/// An exclusive borrow: mutable access plus the audit entry.
pub struct Own<'a, T> {
    inner: RefMut<'a, T>,
    id: u64,
}
impl<T> Drop for Own<'_, T> {
    fn drop(&mut self) {
        HELD.with_borrow_mut(|v| v.retain(|h| h.id != self.id));
    }
}
impl<T> Deref for Own<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.inner
    }
}
impl<T> DerefMut for Own<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.inner
    }
}

/// The open borrows of this thread, newest first, as "`file:line`" plus "(mut)" for exclusive ones. Empty
/// when none are open — or when the thread's locals are already being torn down: the hook runs while a
/// panic unwinds and must not panic itself.
pub fn snapshot() -> String {
    std::panic::catch_unwind(|| {
        HELD.with_borrow(|v| {
            v.iter().rev().map(|h| format!("{}{}", h.at, if h.shared { "" } else { "(mut)" })).collect::<Vec<_>>().join(" | ")
        })
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_audit_names_the_conflicting_borrow() {
        let a = Audited::new(1i32);
        let g = a.borrow().unwrap();
        let s = snapshot();
        assert!(s.contains("borrowlog.rs"), "the call site is recorded: {s}");
        assert!(a.borrow_mut().is_err(), "an open share refuses a mut borrow");
        let g2 = a.borrow().unwrap();
        assert_eq!(snapshot().split(" | ").count(), 2, "both shared borrows are listed");
        drop(g);
        drop(g2);
        assert_eq!(snapshot(), "", "all guards dropped, the audit is empty again");
    }

    #[test]
    fn an_open_mut_refuses_everything_and_drops_cleanly() {
        let a = Audited::new(String::new());
        let g = a.borrow_mut().unwrap();
        let s = snapshot();
        assert!(s.contains("(mut)"), "the exclusive borrow is marked: {s}");
        assert!(a.borrow().is_err(), "an open mut refuses a share");
        assert!(a.borrow_mut().is_err(), "an open mut refuses another mut");
        drop(g);
        assert_eq!(snapshot(), "");
    }

    #[test]
    fn guards_may_drop_out_of_order() {
        let a = Audited::new(());
        let g1 = a.borrow().unwrap();
        let g2 = a.borrow().unwrap();
        drop(g2);
        assert_eq!(snapshot().split(" | ").count(), 1, "only the first is left");
        drop(g1);
        assert_eq!(snapshot(), "");
    }
}
