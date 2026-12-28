use super::*;
use crate::{dev_updates::Arch, install::{DevBuildIdentity, write_dev_build_in}};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("winrust-transition-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_dev() -> DevBuildIdentity {
    DevBuildIdentity {
        commit_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        run_id: 42, run_number: 100, arch: Arch::X64, version: "v0.9.0".into(),
    }
}

#[test]
fn parse_pending_stable_accepts_valid_and_rejects_malformed_markers() {
    assert_eq!(parse_pending_stable("v0.8.10"), Some(PendingStable::wait("v0.8.10")));
    assert_eq!(parse_pending_stable(" 0.9.0\r\n"), Some(PendingStable::wait("0.9.0")));
    assert_eq!(parse_pending_stable("restore:v0.8.10"), Some(PendingStable::restore("v0.8.10")));
    assert_eq!(parse_pending_stable(" restore: 0.9.0 \n"), Some(PendingStable::restore("0.9.0")));
    assert_eq!(parse_pending_stable("restore:v0.8.10\r\n"), Some(PendingStable::restore("v0.8.10")));
    for bad in ["", "   ", "restore:", "restore:   ", "restore:bad", "restore:v0.8.10 extra", "wait:v0.8.10", "v0.8.10\nfoo", "v0.8.10 --yes", "restore:v0.8.10\nextra"] {
        assert_eq!(parse_pending_stable(bad), None, "bad={bad:?}");
    }
    assert_eq!(PendingStable::wait("v0.8.10").encode(), "v0.8.10");
    assert_eq!(PendingStable::restore("v0.8.10").encode(), "restore:v0.8.10");
}

#[test]
fn map_wait_baseline_delete_treats_absent_as_ok_and_propagates_errors() {
    assert_eq!(map_wait_baseline_delete(Ok(true)), Ok(()));
    assert_eq!(map_wait_baseline_delete(Ok(false)), Ok(()));
    let err = map_wait_baseline_delete(Err(5)).unwrap_err();
    assert!(err.contains(DEV_WAIT_BASELINE_VALUE) && err.contains("5"), "{err}");
}

#[test]
fn pending_stable_file_round_trips_and_overrides_dev_marker() {
    let dir = temp_home("roundtrip");
    assert_eq!(read_pending_stable_entry_in(&dir), None);
    assert_eq!(read_pending_stable_in(&dir), None);
    assert!(clear_pending_stable_in(&dir).is_ok());
    assert!(write_pending_stable_entry_in(&dir, &PendingStable::restore("not-a-ver")).is_err());
    assert!(!pending_stable_file_in(&dir).exists());

    let dev = sample_dev();
    write_dev_build_in(&dir, &dev).unwrap();
    assert_eq!(expected_marker_for_home(&dir, "v0.9.0"), dev.plugin_marker());

    write_pending_stable_in(&dir, "v0.9.0").unwrap();
    assert_eq!(read_pending_stable_entry_in(&dir), Some(PendingStable::wait("v0.9.0")));
    assert_eq!(read_pending_stable_in(&dir).as_deref(), Some("v0.9.0"));
    assert_eq!(expected_marker_for_home(&dir, "v0.9.0"), "stable:v0.9.0");

    write_pending_stable_entry_in(&dir, &PendingStable::restore("v0.8.10")).unwrap();
    assert_eq!(read_pending_stable_entry_in(&dir), Some(PendingStable::restore("v0.8.10")));
    assert_eq!(expected_marker_for_home(&dir, "v0.8.10"), "stable:v0.8.10");

    clear_pending_stable_in(&dir).unwrap();
    assert_eq!(read_pending_stable_entry_in(&dir), None);
    assert!(clear_pending_stable_in(&dir).is_ok());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn retry_entry_point_recovers_legacy_restore_wait_and_retains_state_on_failure() {
    let dir = temp_home("retry-legacy");
    let helper = dir.join("rust-settings.exe");
    let installed = dir.join("WinRust.exe");
    fs::write(&helper, b"h").unwrap();
    fs::write(&installed, b"w").unwrap();
    let dev = sample_dev();
    let restore = PendingStable::restore("v0.8.10");

    // 1. Legacy Restore: child failure retains dev-build.txt, pending-stable.txt, and never persists Stable.
    write_dev_build_in(&dir, &dev).unwrap();
    write_pending_stable_entry_in(&dir, &restore).unwrap();
    fs::write(dir.join("version.txt"), "v0.8.10").unwrap();
    fs::write(dir.join("plugins.txt"), "v0.9.0").unwrap();
    fs::write(plugins_build_file_in(&dir), dev.plugin_marker()).unwrap();
    let mut reg_stable = false;
    let err = retry_installed_apply_in(&helper, &installed, &dir, |_exe, args| {
        assert_eq!(args, &["autoupdate", "apply"]);
        Err("plugin locked".into())
    }, || { reg_stable = true; Ok(()) }, || panic!("Restore must not call clear_wait_reg"));
    assert!(err.is_err() && !reg_stable);
    assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));
    assert_eq!(read_pending_stable_entry_in(&dir), Some(restore.clone()));

    // 2. Legacy Restore: DevWaitBaseline delete error inside persist_stable_reg retains all recovery metadata.
    let reg_err = retry_installed_apply_in(&helper, &installed, &dir, |_exe, args| {
        assert_eq!(args, &["autoupdate", "apply"]);
        fs::write(dir.join("plugins.txt"), "v0.8.10").unwrap();
        Ok("legacy ok".into())
    }, || map_wait_baseline_delete(Err(5)), || panic!("Restore must not call clear_wait_reg"));
    assert!(reg_err.unwrap_err().contains(DEV_WAIT_BASELINE_VALUE));
    assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));
    assert_eq!(read_pending_stable_entry_in(&dir), Some(restore.clone()));

    // 3. Restart retry succeeds when DevWaitBaseline is already absent (Ok(false)); persists before clearing metadata.
    let ok = retry_installed_apply_in(&helper, &installed, &dir, |_exe, args| {
        assert_eq!(args, &["autoupdate", "apply"]);
        Ok(String::new())
    }, || {
        assert!(pending_stable_file_in(&dir).is_file(), "must persist Stable before clearing pending-stable.txt");
        reg_stable = true;
        map_wait_baseline_delete(Ok(false))
    }, || panic!("Restore must not call clear_wait_reg"));
    assert!(ok.is_ok() && reg_stable);
    assert_eq!(installed_dev_build_in(&dir), None);
    assert_eq!(read_pending_stable_entry_in(&dir), None);
    assert_eq!(fs::read_to_string(plugins_build_file_in(&dir)).unwrap(), "stable:v0.8.10");
    assert!(!plugins_refresh_pending_for_home(&dir));

    // 4. Legacy Wait: DevWaitBaseline deletion failure retains pending-stable.txt and dev-build.txt.
    let wait = PendingStable::wait("v0.8.10");
    write_dev_build_in(&dir, &dev).unwrap();
    write_pending_stable_entry_in(&dir, &wait).unwrap();
    fs::remove_file(plugins_build_file_in(&dir)).unwrap();
    let wait_err = retry_installed_apply_in(&helper, &installed, &dir, |_exe, _args| Ok(String::new()),
        || panic!("Wait must not call persist_stable_reg"),
        || map_wait_baseline_delete(Err(5)));
    assert!(wait_err.unwrap_err().contains("clear wait baseline:"));
    assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));
    assert_eq!(read_pending_stable_entry_in(&dir), Some(wait));
    assert!(plugins_refresh_pending_for_home(&dir));

    // 5. Restart retry for Wait clears baseline before removing recovery metadata; subsequent retry is idempotent.
    let mut cleared_wait = false;
    let ok_wait = retry_installed_apply_in(&helper, &installed, &dir, |_exe, _args| Ok(String::new()),
        || panic!("Wait must not call persist_stable_reg"),
        || {
            assert!(pending_stable_file_in(&dir).is_file(), "must clear DevWaitBaseline before clearing pending-stable.txt");
            cleared_wait = true;
            map_wait_baseline_delete(Ok(true))
        });
    assert!(ok_wait.is_ok() && cleared_wait);
    assert_eq!(installed_dev_build_in(&dir), None);
    assert_eq!(read_pending_stable_entry_in(&dir), None);
    assert_eq!(fs::read_to_string(plugins_build_file_in(&dir)).unwrap(), "stable:v0.8.10");
    let idem = retry_installed_apply_in(&helper, &installed, &dir, |_exe, _args| Ok(String::new()),
        || panic!("already finalized"), || panic!("already finalized"));
    assert!(idem.is_ok());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn retry_entry_point_rejects_conflicting_markers_and_skips_parent_double_finalize() {
    let dir = temp_home("retry-new");
    let updater = dir.join("WinRust Updater.exe");
    let installed = dir.join("WinRust.exe");
    fs::write(&updater, b"u").unwrap();
    fs::write(&installed, b"w").unwrap();
    let dev = sample_dev();
    let restore = PendingStable::restore("v0.8.10");

    // Conflicting stable: marker still rejected and state retained.
    write_dev_build_in(&dir, &dev).unwrap();
    write_pending_stable_entry_in(&dir, &restore).unwrap();
    fs::write(dir.join("version.txt"), "v0.8.10").unwrap();
    fs::write(dir.join("plugins.txt"), "v0.8.10").unwrap();
    fs::write(plugins_build_file_in(&dir), "stable:v0.8.9").unwrap();
    assert!(retry_installed_apply_in(&updater, &installed, &dir, |_exe, _args| Ok(String::new()), || Ok(()), || Ok(())).is_err());
    assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));
    assert_eq!(read_pending_stable_entry_in(&dir), Some(restore.clone()));

    // Same-semver stale dev:* marker with unchanged plugins.txt must NOT be misclassified as legacy_done.
    fs::write(plugins_build_file_in(&dir), dev.plugin_marker()).unwrap();
    assert!(retry_installed_apply_in(&updater, &installed, &dir, |_exe, _args| Ok(String::new()), || panic!("must not persist"), || Ok(())).is_err());
    assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));
    assert_eq!(read_pending_stable_entry_in(&dir), Some(restore));

    // New launcher child finalizes transition itself; parent must NOT double-finalize registry state.
    fs::write(dir.join("version.txt"), "v0.9.0").unwrap();
    write_pending_stable_entry_in(&dir, &PendingStable::restore("v0.9.0")).unwrap();
    let reg_calls = std::cell::Cell::new(0usize);
    let ok = retry_installed_apply_in(&updater, &installed, &dir, |_exe, args| {
        assert_eq!(args, &["autoupdate", "apply"]);
        run_stage2_with_dev_backup_in(&dir, None, || {
            write_plugin_markers_in(&dir, "v0.9.0", "stable:v0.9.0")?;
            Ok("new ok".into())
        }, || { reg_calls.set(reg_calls.get() + 1); Ok(()) }, || panic!("Restore must not call clear_wait_reg"))
    }, || panic!("parent must not double-finalize after child finalized"), || panic!("Restore must not call clear_wait_reg"));
    assert!(ok.is_ok() && reg_calls.get() == 1);
    assert_eq!(installed_dev_build_in(&dir), None);
    assert_eq!(read_pending_stable_entry_in(&dir), None);
    assert_eq!(fs::read_to_string(plugins_build_file_in(&dir)).unwrap(), "stable:v0.9.0");

    // Wait child finalizes itself; parent must NOT call clear_wait_reg again.
    write_dev_build_in(&dir, &dev).unwrap();
    write_pending_stable_entry_in(&dir, &PendingStable::wait("v0.9.0")).unwrap();
    let wait_calls = std::cell::Cell::new(0usize);
    let ok_wait = retry_installed_apply_in(&updater, &installed, &dir, |_exe, _args| {
        run_stage2_with_dev_backup_in(&dir, None, || {
            write_plugin_markers_in(&dir, "v0.9.0", "stable:v0.9.0")?;
            Ok("wait ok".into())
        }, || panic!("Wait must not call persist_stable_reg"), || { wait_calls.set(wait_calls.get() + 1); Ok(()) })
    }, || panic!("Wait must not call persist_stable_reg"), || panic!("parent must not double-clear Wait baseline"));
    assert!(ok_wait.is_ok() && wait_calls.get() == 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_absent_marker_rejects_read_errors_invalid_data_and_same_semver_dev_noop() {
    let dir = temp_home("legacy-marker-read");
    let dev = sample_dev(); // version = v0.9.0
    let restore = PendingStable::restore("v0.9.0");
    let marker_f = plugins_build_file_in(&dir);
    fs::write(dir.join("version.txt"), "v0.9.0").unwrap();
    fs::write(dir.join("plugins.txt"), "v0.9.0").unwrap();

    // 1. Directory at plugins-build.txt (read error) must fail closed and retain dev-build.txt + pending-stable.txt.
    write_dev_build_in(&dir, &dev).unwrap();
    fs::create_dir_all(&marker_f).unwrap();
    assert!(run_stage2_with_dev_backup_in(&dir, Some(&restore), || Ok(String::new()),
        || panic!("read error must not persist"), || Ok(())).is_err());
    assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));
    assert_eq!(read_pending_stable_entry_in(&dir), Some(restore.clone()));
    fs::remove_dir_all(&marker_f).unwrap();

    // 2. Invalid UTF-8 bytes and whitespace-only markers must fail closed (not treated as absent).
    for bad in [&b"\xff\xfe"[..], b"   \r\n"] {
        fs::write(&marker_f, bad).unwrap();
        assert!(run_stage2_with_dev_backup_in(&dir, Some(&restore), || Ok(String::new()),
            || panic!("invalid/empty marker must not persist"), || Ok(())).is_err());
        assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));
        assert_eq!(read_pending_stable_entry_in(&dir), Some(restore.clone()));
    }
    fs::remove_file(&marker_f).unwrap();

    // 3. Genuinely absent marker with same-semver dev identity and unchanged plugins.txt must fail closed on empty Ok.
    assert!(run_stage2_with_dev_backup_in(&dir, Some(&restore), || Ok(String::new()),
        || panic!("same-semver dev noop must not persist"), || Ok(())).is_err());
    assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));
    assert_eq!(read_pending_stable_entry_in(&dir), Some(restore.clone()));

    // 4. Corrupt/unreadable dev-build backup with absent marker and unchanged plugins.txt must fail closed.
    fs::write(dev_build_file_in(&dir), "corrupt").unwrap();
    assert!(run_stage2_with_dev_backup_in(&dir, Some(&restore), || Ok(String::new()),
        || panic!("unknown dev backup must not persist"), || Ok(())).is_err());
    assert!(dev_build_file_in(&dir).is_file());
    assert_eq!(read_pending_stable_entry_in(&dir), Some(restore.clone()));

    // 5. Same-semver dev identity with unreadable plugins.txt before Stage 2 must not be treated as changed.
    write_dev_build_in(&dir, &dev).unwrap();
    fs::remove_file(dir.join("plugins.txt")).unwrap();
    fs::create_dir_all(dir.join("plugins.txt")).unwrap();
    assert!(run_stage2_with_dev_backup_in(&dir, Some(&restore), || {
        fs::remove_dir_all(dir.join("plugins.txt")).unwrap();
        fs::write(dir.join("plugins.txt"), "v0.9.0").unwrap();
        Ok(String::new())
    }, || panic!("unreadable plug_before must not count as changed"), || Ok(())).is_err());
    assert_eq!(installed_dev_build_in(&dir), Some(dev.clone()));

    // 6. Same-semver dev identity succeeds when plugins.txt genuinely changed during Stage 2.
    fs::write(dir.join("plugins.txt"), "v0.8.9").unwrap();
    let mut persisted = false;
    let ok_changed = run_stage2_with_dev_backup_in(&dir, Some(&restore), || {
        fs::write(dir.join("plugins.txt"), "v0.9.0").unwrap();
        Ok("legacy changed".into())
    }, || { persisted = true; Ok(()) }, || panic!("Restore must not call clear_wait_reg"));
    assert!(ok_changed.is_ok() && persisted);
    assert_eq!(fs::read_to_string(&marker_f).unwrap(), "stable:v0.9.0");
    fs::remove_file(&marker_f).unwrap();

    // 7. Legitimate legacy installation (no dev-build.txt, genuinely absent plugins-build.txt) succeeds.
    persisted = false;
    let ok_legacy = run_stage2_with_dev_backup_in(&dir, Some(&restore), || Ok(String::new()),
        || { persisted = true; Ok(()) }, || panic!("Restore must not call clear_wait_reg"));
    assert!(ok_legacy.is_ok() && persisted);
    assert_eq!(read_pending_stable_entry_in(&dir), None);
    assert_eq!(fs::read_to_string(&marker_f).unwrap(), "stable:v0.9.0");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn write_atomic_replaces_cleanly_and_cleans_up_on_error() {
    let dir = temp_home("write-atomic");
    let target = dir.join("state.txt");
    write_atomic(&target, "first").unwrap();
    write_atomic(&target, "second").unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "second");
    let leftover = fs::read_dir(&dir).unwrap().filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
    assert_eq!(leftover, 0);
    // Target is a directory so rename fails; temp file must be cleaned up.
    let bad = dir.join("is-dir");
    fs::create_dir_all(&bad).unwrap();
    assert!(write_atomic(&bad, "boom").is_err());
    let leftover = fs::read_dir(&dir).unwrap().filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
    assert_eq!(leftover, 0);
    let _ = fs::remove_dir_all(&dir);
}
