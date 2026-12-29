//! How a display-mode change is applied, as a pure choice plus the sequence of calls it makes, so the order and the
//! flags (and the rollback when a staged keep cannot be committed) are testable without touching the screen.
//! A saved change on a non-main display must be staged with CDS_UPDATEREGISTRY|CDS_NORESET and committed by a final
//! null call, as MSDN prescribes for changing several displays and as `move_monitor` already does; a direct saved
//! call there only flickers and never sticks (#4242). The preview stays a temporary CDS_FULLSCREEN call either way.

use super::Name;
use windows_sys::Win32::Graphics::Gdi::{CDS_FULLSCREEN, CDS_NORESET, CDS_UPDATEREGISTRY};

/// The flags of the staging call of a staged keep.
pub(super) const STAGE_FLAGS: u32 = CDS_UPDATEREGISTRY | CDS_NORESET;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Plan {
    Direct(u32),
    StagedKeep,
}

pub(super) fn plan(save: bool, secondary: bool) -> Plan {
    if save && secondary {
        Plan::StagedKeep
    } else {
        Plan::Direct(if save { CDS_UPDATEREGISTRY } else { CDS_FULLSCREEN })
    }
}

/// The device a selected display is addressed by: its own GDI name, or None (= the main display) for the main one,
/// so a single-display PC behaves exactly as before.
pub(super) fn target_name(sel: Option<(Name, bool)>) -> Option<Name> {
    sel.filter(|s| !s.1).map(|s| s.0)
}

/// One display call of a mode change, in the order `run` makes them; the caller maps each step to its Win32 call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Step {
    Test,
    Apply(u32),
    Stage,
    Commit,
    RollbackStage,
    RollbackCommit,
}

/// Runs the calls of `p` through `call` (true = the call succeeded). A staged keep whose commit fails has already
/// written the new mode to the registry, so the previous mode is staged and committed back before reporting
/// failure — otherwise a later revert (a null call that reapplies the registry) would apply the new mode
/// unexpectedly. Caveat, as in `make_primary`: queued (CDS_NORESET) changes cannot be taken back if the rollback
/// staging itself is refused; then nothing more is tried.
pub(super) fn run(p: Plan, mut call: impl FnMut(Step) -> bool) -> bool {
    if !call(Step::Test) {
        return false;
    }
    match p {
        Plan::Direct(flags) => call(Step::Apply(flags)),
        Plan::StagedKeep => {
            if !call(Step::Stage) {
                return false; // nothing was staged, there is nothing to put back
            }
            if call(Step::Commit) {
                return true;
            }
            if call(Step::RollbackStage) {
                let _ = call(Step::RollbackCommit);
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_change_on_a_secondary_display_is_staged_not_direct() {
        // #4242: a direct CDS_UPDATEREGISTRY call on a non-main display never sticks; Windows applies it only
        // through the staged sequence (CDS_NORESET, then a final null call).
        assert_eq!(plan(true, true), Plan::StagedKeep);
        assert_eq!(plan(true, false), Plan::Direct(CDS_UPDATEREGISTRY)); // the main display keeps its direct call
        assert_eq!(plan(false, true), Plan::Direct(CDS_FULLSCREEN)); // the preview is temporary either way
        assert_eq!(plan(false, false), Plan::Direct(CDS_FULLSCREEN));
        assert_eq!(STAGE_FLAGS, CDS_UPDATEREGISTRY | CDS_NORESET);
    }

    #[test]
    fn a_secondary_display_is_addressed_by_its_own_name_not_the_main_one() {
        let name = |s: &str| {
            let mut n = [0u16; 32];
            for (i, c) in s.encode_utf16().enumerate() {
                n[i] = c;
            }
            n
        };
        let (main, second) = (name(r"\\.\DISPLAY1"), name(r"\\.\DISPLAY2"));
        assert_eq!(target_name(Some((second, false))), Some(second)); // its own name reaches the Win32 calls
        assert_eq!(target_name(Some((main, true))), None); // the main display is the NULL device
        assert_eq!(target_name(None), None);
    }

    fn drive(p: Plan, results: &[bool]) -> (bool, Vec<Step>) {
        let (mut got, mut it) = (vec![], results.iter().copied());
        let ok = run(p, |s| {
            got.push(s);
            it.next().unwrap_or(true)
        });
        (ok, got)
    }

    #[test]
    fn a_direct_change_is_tested_then_applied_once() {
        assert_eq!(drive(Plan::Direct(CDS_FULLSCREEN), &[true, true]), (true, vec![Step::Test, Step::Apply(CDS_FULLSCREEN)]));
        assert_eq!(drive(Plan::Direct(CDS_UPDATEREGISTRY), &[true, false]), (false, vec![Step::Test, Step::Apply(CDS_UPDATEREGISTRY)]));
        assert_eq!(drive(Plan::Direct(CDS_FULLSCREEN), &[false]), (false, vec![Step::Test])); // a refused test stops everything
    }

    #[test]
    fn a_staged_keep_is_tested_staged_then_committed() {
        assert_eq!(drive(Plan::StagedKeep, &[true, true, true]), (true, vec![Step::Test, Step::Stage, Step::Commit]));
        // a refused staging staged nothing: no commit, and nothing to roll back
        assert_eq!(drive(Plan::StagedKeep, &[true, false]), (false, vec![Step::Test, Step::Stage]));
    }

    #[test]
    fn a_failed_commit_stages_and_commits_the_previous_mode_back() {
        // the registry already holds the new mode at this point: without the rollback a later revert would apply it
        let (ok, got) = drive(Plan::StagedKeep, &[true, true, false, true, true]);
        assert_eq!((ok, got), (false, vec![Step::Test, Step::Stage, Step::Commit, Step::RollbackStage, Step::RollbackCommit]));
        // a refused rollback staging cannot be taken back (see `run`): no rollback commit is attempted
        let (ok, got) = drive(Plan::StagedKeep, &[true, true, false, false]);
        assert_eq!((ok, got), (false, vec![Step::Test, Step::Stage, Step::Commit, Step::RollbackStage]));
        // a refused rollback commit is still attempted and still reported as a failure to keep
        let (ok, got) = drive(Plan::StagedKeep, &[true, true, false, true, false]);
        assert_eq!((ok, got), (false, vec![Step::Test, Step::Stage, Step::Commit, Step::RollbackStage, Step::RollbackCommit]));
    }
}
