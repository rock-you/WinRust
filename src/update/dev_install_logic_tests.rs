use super::*;
use winrust_common::install::{
    PendingStable, extract_embedded_dev_identity_from_bytes, plugins_refresh_pending_for_home,
    write_pending_stable_entry_in, write_plugin_markers_in,
};

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("winrust-devlogic-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn id(sha: &str, rid: u64, rnum: u64, ver: &str) -> DevBuildIdentity {
    DevBuildIdentity { commit_sha: sha.into(), run_id: rid, run_number: rnum, arch: Arch::X64, version: ver.into() }
}

const SHA_OLD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_NEW: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_NEWER: &str = "cccccccccccccccccccccccccccccccccccccccc";

#[test]
fn unsigned_consent_blocks_system_noninteractive_and_declined() {
    assert!(verify_unsigned_consent(true, true, true).is_err());
    assert!(verify_unsigned_consent(false, false, true).is_err());
    assert!(verify_unsigned_consent(true, false, false).is_err());
    assert_eq!(verify_unsigned_consent(true, false, true), Ok(()));
}

#[test]
fn cross_version_unsigned_upgrade_uses_downloaded_embedded_version_and_rejects_mismatch() {
    let img = format!("MZ...commit={SHA_NEW}\nrun_id=600\nrun_number=205\narch=x64\nversion=v0.9.1\n...END");
    let extracted = extract_embedded_dev_identity_from_bytes(img.as_bytes(), SHA_NEW, 600, 205, Arch::X64);
    let verified = verify_staged_dev_identity(extracted, SHA_NEW, 600, 205, Arch::X64, None).unwrap();
    assert_eq!(verified.version, "v0.9.1");
    assert!(verify_staged_dev_identity(Some(verified.clone()), SHA_NEW, 600, 205, Arch::X64, Some("v0.9.0")).is_err());
    assert!(verify_staged_dev_identity(None, SHA_NEW, 600, 205, Arch::X64, None).is_err());

    let d = tmp_dir("crossver");
    let exe = d.join("WinRust.exe");
    fs::write(&exe, b"old-0.9.0").unwrap();
    let old = id(SHA_OLD, 500, 200, "v0.9.0");
    write_dev_build_in(&d, &old).unwrap();
    fs::write(d.join("version.txt"), "v0.9.0").unwrap();
    write_plugin_markers_in(&d, "v0.9.0", &old.plugin_marker()).unwrap();

    let (out, lock) = execute_dev_swap_in(
        &d, &exe, &verified,
        || Ok(()),
        || { fs::write(&exe, b"new-0.9.1").unwrap(); Ok(()) },
        |_, ()| Ok(()),
        || {
            assert_eq!(fs::read_to_string(d.join("version.txt")).unwrap(), "v0.9.1");
            assert!(plugins_refresh_pending_in(&d, "v0.9.1"));
            write_plugin_markers_in(&d, "v0.9.1", &verified.plugin_marker())?;
            Ok("v0.9.1: updated topbar.exe".into())
        },
        || Ok(()),
    );
    assert_eq!((out, lock), (DevRecoveryOutcome::Installed("v0.9.1: updated topbar.exe".into()), Some(())));
    assert!(!plugins_refresh_pending_for_home(&d));
    assert_eq!(installed_dev_build_in(&d), Some(verified));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn unreadable_rollback_markers_stop_the_swap_and_keep_the_originals() {
    use std::os::windows::fs::OpenOptionsExt;

    let d = tmp_dir("locked-marker");
    let exe = d.join("WinRust.exe");
    let old = id(SHA_OLD, 500, 200, "v0.9.0");
    let next = id(SHA_NEW, 600, 205, "v0.9.1");
    fs::write(&exe, b"original").unwrap();
    write_dev_build_in(&d, &old).unwrap();
    fs::write(d.join("version.txt"), &old.version).unwrap();
    write_plugin_markers_in(&d, &old.version, &old.plugin_marker()).unwrap();

    for name in ["dev-build.txt", "version.txt", "plugins-build.txt"] {
        let path = d.join(name);
        let original = fs::read(&path).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let mut swapped = false;
        let (out, _) = execute_dev_swap_in(
            &d, &exe, &next,
            || Ok(()),
            || {
                drop(held); // the sharing violation lasts only through the snapshot
                swapped = true;
                fs::write(&exe, b"replacement").map_err(|e| e.to_string())
            },
            |t, ()| fs::write(t, b"original").map_err(|e| e.to_string()),
            || Err(IDENTITY_MISMATCH_ERR.into()),
            || Ok(()),
        );
        assert!(path.is_file(), "{name} lost after {out:?}");
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!swapped);
        assert!(matches!(out, DevRecoveryOutcome::AbortedBeforeSwap(ref e) if e.contains(name)));
    }
    assert_eq!(installed_dev_build_in(&d), Some(old));
    assert!(!plugins_refresh_pending_for_home(&d));
    assert_eq!(fs::read(&exe).unwrap(), b"original");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn marker_snapshot_distinguishes_absent_files_from_unreadable_contents() {
    let d = tmp_dir("marker-snapshot");
    assert_eq!(snapshot_markers(&d).unwrap(), [None, None, None]);
    fs::write(d.join("version.txt"), "v0.9.0\r\n").unwrap();
    assert_eq!(snapshot_markers(&d).unwrap(), [None, Some("v0.9.0\r\n".into()), None]);
    fs::write(plugins_build_file_in(&d), [0xff]).unwrap();
    assert!(snapshot_markers(&d).unwrap_err().contains("plugins-build.txt"));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn preference_revocation_mid_download_aborts_before_touching_program_files() {
    let d = tmp_dir("pref-revoke");
    let exe = d.join("WinRust.exe");
    fs::write(&exe, b"original").unwrap();
    fs::write(d.join("version.txt"), "v0.9.0").unwrap();
    let next = id(SHA_NEW, 600, 205, "v0.9.0");
    let mut swapped = false;
    let (out, lock) = execute_dev_swap_in(
        &d, &exe, &next,
        || Err("unattended developer auto-update disabled before install".into()),
        || { swapped = true; Ok(()) },
        |_, ()| panic!("must not roll back when swap never ran"),
        || panic!("must not run Stage 2"),
        || Ok(()),
    );
    assert!(!swapped && lock.is_none());
    assert!(matches!(out, DevRecoveryOutcome::AbortedBeforeSwap(_)));
    assert_eq!(fs::read(&exe).unwrap(), b"original");
    assert_eq!(installed_dev_build_in(&d), None);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn stage2_partial_failure_and_lock_contention_preserve_consistent_retryable_state() {
    let d = tmp_dir("partial-stage2");
    let exe = d.join("WinRust.exe");
    let old = id(SHA_OLD, 500, 200, "v0.9.0");
    let next = id(SHA_NEW, 600, 205, "v0.9.0");
    fs::write(&exe, b"old-exe").unwrap();
    write_dev_build_in(&d, &old).unwrap();
    fs::write(d.join("version.txt"), "v0.9.0").unwrap();
    write_plugin_markers_in(&d, "v0.9.0", &old.plugin_marker()).unwrap();

    let mut rollback_called = false;
    let (res, _) = execute_dev_swap_in(
        &d, &exe, &next,
        || Ok(()),
        || { fs::write(&exe, b"new-exe").unwrap(); Ok(()) },
        |_, ()| { rollback_called = true; Ok(()) },
        || Err("autoupdate: already running".into()),
        || Ok(()),
    );
    assert!(!rollback_called);
    assert!(matches!(res, DevRecoveryOutcome::PendingPluginRefresh { .. }));
    assert_eq!(fs::read(&exe).unwrap(), b"new-exe");
    assert_eq!(installed_dev_build_in(&d), Some(next.clone()));
    assert!(plugins_refresh_pending_for_home(&d));

    // Empty Ok without updating plugins-build.txt must NOT report Installed.
    let (res2, _) = execute_dev_swap_in(&d, &exe, &next, || Ok(()), || Ok(()), |_, ()| Ok(()), || Ok(String::new()), || Ok(()));
    assert!(matches!(res2, DevRecoveryOutcome::PendingPluginRefresh { .. }));
    assert!(plugins_refresh_pending_for_home(&d));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn identity_mismatch_rolls_back_cleanly_and_reports_incomplete_when_rollback_fails() {
    let d = tmp_dir("rollback-verify");
    let exe = d.join("WinRust.exe");
    let old = id(SHA_OLD, 500, 200, "v0.9.0");
    let next = id(SHA_NEW, 600, 205, "v0.9.0");
    fs::write(&exe, b"old-exe").unwrap();
    write_dev_build_in(&d, &old).unwrap();
    fs::write(d.join("version.txt"), "v0.9.0").unwrap();
    write_plugin_markers_in(&d, "v0.9.0", &old.plugin_marker()).unwrap();

    let (ok_rb, _) = execute_dev_swap_in(
        &d, &exe, &next,
        || Ok(()),
        || {
            let backup = d.join("WinRust.exe.old123");
            fs::rename(&exe, &backup).unwrap();
            fs::write(&exe, b"bad-exe").unwrap();
            Ok(backup)
        },
        |t, backup| fs::rename(backup, t).map_err(|e| e.to_string()),
        || Err(IDENTITY_MISMATCH_ERR.into()),
        || Ok(()),
    );
    assert!(matches!(ok_rb, DevRecoveryOutcome::RolledBackCleanly { .. }));
    assert_eq!(fs::read(&exe).unwrap(), b"old-exe");
    assert_eq!(installed_dev_build_in(&d), Some(old));
    assert!(!plugins_refresh_pending_for_home(&d));

    let (bad_rb, _) = execute_dev_swap_in(
        &d, &exe, &next,
        || Ok(()),
        || { fs::write(&exe, b"bad-exe").unwrap(); Ok(()) },
        |_, ()| Err("access denied".into()),
        || Err(IDENTITY_MISMATCH_ERR.into()),
        || Ok(()),
    );
    assert!(matches!(bad_rb, DevRecoveryOutcome::RollbackIncomplete { .. }));
    assert!(plugins_refresh_pending_for_home(&d));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn post_stage2_recovery_reacquires_lock_and_never_overwrites_concurrent_newer_install_or_stable() {
    let d = tmp_dir("concurrent-recovery");
    let exe = d.join("WinRust.exe");
    let old = id(SHA_OLD, 500, 200, "v0.9.0");
    let mid = id(SHA_NEW, 600, 205, "v0.9.0");
    let newer = id(SHA_NEWER, 700, 206, "v0.9.1");
    fs::write(&exe, b"old-exe").unwrap();
    write_dev_build_in(&d, &old).unwrap();
    fs::write(d.join("version.txt"), "v0.9.0").unwrap();
    write_plugin_markers_in(&d, "v0.9.0", &old.plugin_marker()).unwrap();

    // Case 1: cannot reacquire UpdateLock after Stage 2 -> zero rollback, zero post-lock, zero marker/progress mutation.
    let mut restored = false;
    let (r_busy, busy_lock) = execute_dev_swap_in(
        &d, &exe, &mid,
        || Ok(()),
        || { fs::write(&exe, b"mid-exe").unwrap(); Ok(()) },
        |_, ()| { restored = true; Ok(()) },
        || Err(IDENTITY_MISMATCH_ERR.into()),
        || Err::<(), String>("autoupdate: already running".into()),
    );
    assert!(!restored && busy_lock.is_none());
    assert!(matches!(r_busy, DevRecoveryOutcome::ConcurrentUpdateActive { .. }));
    assert_eq!(fs::read(&exe).unwrap(), b"mid-exe");
    assert_eq!(installed_dev_build_in(&d), Some(mid.clone()));

    // Case 2: a newer concurrent dev install completes while Stage 2 ran -> recovery MUST NOT roll back or touch markers.
    let (r_superseded, _) = execute_dev_swap_in(
        &d, &exe, &mid,
        || Ok(()),
        || { fs::write(&exe, b"mid-exe").unwrap(); Ok(()) },
        |_, ()| panic!("must NEVER roll back over a newer concurrent install"),
        || {
            fs::write(&exe, b"newer-exe").unwrap();
            write_dev_build_in(&d, &newer).unwrap();
            fs::write(d.join("version.txt"), "v0.9.1").unwrap();
            write_plugin_markers_in(&d, "v0.9.1", &newer.plugin_marker()).unwrap();
            Err(IDENTITY_MISMATCH_ERR.into())
        },
        || Ok(()),
    );
    assert!(matches!(r_superseded, DevRecoveryOutcome::SupersededByConcurrentInstall { .. }));
    assert_eq!(fs::read(&exe).unwrap(), b"newer-exe");
    assert_eq!(installed_dev_build_in(&d), Some(newer.clone()));
    assert!(!plugins_refresh_pending_for_home(&d));

    // Case 3: a concurrent Stable restore begins while Stage 2 ran (`pending-stable.txt` written) -> MUST NOT touch it.
    let (r_stable, _) = execute_dev_swap_in(
        &d, &exe, &mid,
        || Ok(()),
        || Ok(()),
        |_, ()| panic!("must NEVER roll back over a concurrent Stable restore"),
        || {
            write_pending_stable_entry_in(&d, &PendingStable::restore("v0.9.1")).unwrap();
            Err(IDENTITY_MISMATCH_ERR.into())
        },
        || Ok(()),
    );
    assert!(matches!(r_stable, DevRecoveryOutcome::SupersededByConcurrentInstall { .. }));
    assert_eq!(read_pending_stable_in(&d).as_deref(), Some("v0.9.1"));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn progress_guard_drop_and_finalize_never_clobber_newer_concurrent_operation() {
    use winrust_common::install::parse_dev_progress;

    let d = tmp_dir("prog-guard");
    let prog_file = d.join("dev-install-progress.txt");
    let expected = id(SHA_NEW, 600, 205, "v0.9.0");

    // 1. Unexpected drop while still owner clears active=1 and records failure.
    {
        let _abandoned = DevProgressGuard::start_in(prog_file.clone(), 20, "Downloading…");
    }
    let after_drop = parse_dev_progress(&fs::read_to_string(&prog_file).unwrap());
    assert!(!after_drop.active && after_drop.stage == "Failed" && after_drop.error.is_some());

    // 2. Newer operation claims ownership; older guard's step, finalize, and Drop MUST NOT overwrite it or state.
    let mut old_guard = DevProgressGuard::start_in(prog_file.clone(), 15, "Old install");
    let new_guard = DevProgressGuard::start_in(prog_file.clone(), 40, "Newer install");
    let new_id = new_guard.op_id().to_string();
    old_guard.step(80, "Old late step");
    let mut state_written = false;
    let res = finalize_dev_outcome(
        DevRecoveryOutcome::SupersededByConcurrentInstall { reason: "superseded".into() },
        Some(()),
        &expected,
        true,
        &mut old_guard,
        |_, _| state_written = true,
    );
    assert!(res.is_err() && !state_written && old_guard.is_finished());
    drop(old_guard);
    let cur = parse_dev_progress(&fs::read_to_string(&prog_file).unwrap());
    assert_eq!((cur.active, cur.pct, cur.op_id.as_str(), cur.stage.as_str()), (true, 40, new_id.as_str(), "Newer install"));

    // 3. Even WITHOUT disown(), an older guard dropping unexpectedly cannot overwrite the newer owner.
    {
        let stale_guard = DevProgressGuard::start_in(prog_file.clone(), 10, "Stale op");
        let newer2 = DevProgressGuard::start_in(prog_file.clone(), 55, "Active newer op");
        let newer2_id = newer2.op_id().to_string();
        drop(stale_guard); // unexpected drop while newer2 owns the file
        let cur2 = parse_dev_progress(&fs::read_to_string(&prog_file).unwrap());
        assert_eq!((cur2.active, cur2.pct, cur2.op_id.as_str(), cur2.stage.as_str()), (true, 55, newer2_id.as_str(), "Active newer op"));
        drop(newer2);
    }

    // 4. ConcurrentUpdateActive also disowns and skips state write.
    let mut busy_guard = DevProgressGuard::start_in(prog_file.clone(), 25, "Busy op");
    new_guard.step(70, "Ignored because busy_guard claimed");
    let mut busy_state = false;
    let res2 = finalize_dev_outcome::<()>(
        DevRecoveryOutcome::ConcurrentUpdateActive { reason: "busy".into() },
        None,
        &expected,
        false,
        &mut busy_guard,
        |_, _| busy_state = true,
    );
    assert!(res2.is_err() && !busy_state);
    drop(busy_guard);
    let _ = fs::remove_dir_all(&d);
}
