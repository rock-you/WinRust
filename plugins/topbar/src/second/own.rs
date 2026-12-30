//! What a monitor's Oxid dock has of its own (`glass-screens.txt`, written by Oxid's settings), lent to the main dock's
//! code for a call. A dock without settings of its own is the main one with the parts "Several monitors" leaves it.

use super::dock::Hides;
use super::*;
use crate::{Opt, opt};
use i18n::style::{self as st, AutoHide, GlassCfg, Parts};

type Own = Option<(GlassCfg, AutoHide)>;
/// A dock's settings (None: the main dock's), its parts, and whether "Several monitors" takes Search off it.
type Dock = (Own, Parts, bool);

thread_local! {
    static KEYS: RefCell<HashMap<isize, String>> = RefCell::new(HashMap::new()); // `mon_id` -> the monitor's stable key
    static SEEN: RefCell<Vec<(isize, Dock)>> = const { RefCell::new(Vec::new()) }; // what the docks were placed for
}

/// The monitors may have changed: their keys are asked for again.
pub(super) fn forget_keys() {
    KEYS.with_borrow_mut(HashMap::clear);
}

/// `mon_id` of the monitor `m`.
pub(super) unsafe fn id_of(m: [i32; 4]) -> isize {
    crate::mon_id(MonitorFromPoint(POINT { x: (m[0] + m[2]) / 2, y: (m[1] + m[3]) / 2 }, MONITOR_DEFAULTTONEAREST))
}

unsafe fn key_of(mon: isize) -> String {
    if let Some(k) = KEYS.with_borrow(|k| k.get(&mon).cloned()) {
        return k;
    }
    let key = super::monitors::monitors().into_iter().find(|&(m, ..)| id_of(m) == mon);
    let key = key.and_then(|(.., dev)| winrust_common::bar_displays::monitor_key(&dev)).unwrap_or_default();
    KEYS.with_borrow_mut(|k| k.insert(mon, key.clone()));
    key
}

/// The dock on the monitor `mon`. Settings of its own say themselves whether it has Search.
unsafe fn of(mon: isize) -> Dock {
    let own = if crate::mac_dock() { st::screen_dock(&key_of(mon)) } else { None };
    match own {
        Some(s) => (Some((s.cfg, s.parts.hide)), s.parts, false),
        None => {
            let has = |o| opt(o) == 0;
            let parts = Parts { start: has(Opt::SecondNoStart), pins: has(Opt::SecondNoPins), tray: has(Opt::SecondNoTray), clock: has(Opt::SecondNoClock), widgets: has(Opt::SecondNoWidgets), hide: st::lend(None, st::autohide_mode) };
            (None, parts, opt(Opt::SecondNoSearch) != 0)
        }
    }
}

/// Runs `f` with the settings of the dock on `mon`; `f` gets what the dock leaves out, and whether the pins that are
/// not running are among it.
pub(super) unsafe fn lend<R>(mon: isize, f: impl FnOnce(Hides, bool) -> R) -> R {
    let (own, p, search) = of(mon);
    st::lend(own, || f(Hides { start: !p.start, search, tray: !p.tray, clock: !p.clock, widgets: !p.widgets }, !p.pins))
}

/// Once a second: whether a dock's settings changed since the last call.
pub(super) unsafe fn changed() -> bool {
    let now: Vec<_> = bars().into_iter().filter(|(w, _)| !is_extra(*w)).map(|(_, m)| id_of(m)).map(|id| (id, of(id))).collect();
    let same = SEEN.with_borrow(|s| s.len() != now.len() || *s == now); // bars that came or went were placed just now
    SEEN.set(now);
    !same
}

/// Whether `f` holds for one of the bars beside the main one, asked with its settings.
pub(super) unsafe fn any(f: impl Fn(Hides) -> bool) -> bool {
    bars().into_iter().filter(|(w, _)| !is_extra(*w)).any(|(_, m)| lend(id_of(m), |hides, _| f(hides)))
}

/// A dock beside the main one shows the bell.
pub(crate) unsafe fn any_bell() -> bool {
    crate::mac_dock() && any(|_| st::glass_cfg().bell)
}

/// A dock beside the main one has liquid glass.
pub(crate) unsafe fn any_liquid() -> bool {
    crate::mac_dock() && any(|_| st::glass_cfg().liquid)
}
