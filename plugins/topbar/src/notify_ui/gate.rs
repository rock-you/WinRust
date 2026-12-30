//! Pure eligibility gate for notification cards: cheap checks first, then the screen-owner signals (#4004).

use super::*;

/// Cheap pure gates: toasts enabled, not quiet, Windows accepts this QUNS state, and it is not an exclusive
/// fullscreen or presentation state. No Windows calls: `allow_card` only samples the display owner after these pass.
pub(super) fn cheap_allows(no_toasts: bool, quiet: bool, quns: Option<i32>) -> bool {
    !no_toasts && !quiet
        && notif::quns_allows_toast(quns)
        && !quns_is_exclusive_fullscreen(quns.unwrap_or(0))
}

/// Whether a non-screenshot card may pop up, from the values `allow_card` computes: the cheap gates, no fullscreen
/// window on the bar's monitor, and no exclusive display owner (D3DKMTCheckExclusiveOwnership). When topbar is the
/// shell its own QUNS answer is QUNS_BUSY, so an exclusive fullscreen game would otherwise pass the checks above.
pub(super) fn toast_allowed(no_toasts: bool, quiet: bool, quns: Option<i32>, fullscreen: bool, exclusive_owner: bool) -> bool {
    cheap_allows(no_toasts, quiet, quns) && !fullscreen && !exclusive_owner
}
