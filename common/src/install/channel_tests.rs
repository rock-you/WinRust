use super::*;
use crate::dev_updates::{Arch, DevBuild};

fn sample_build(run_id: u64, run_number: u64, sha: &str) -> DevBuild {
    DevBuild {
        run_id,
        run_number,
        commit_sha: sha.into(),
        arch: Arch::X64,
        artifact_id: 100 + run_id,
        artifact_name: "WinRust".into(),
        size_bytes: 1024,
        sha256: "0".repeat(64),
        download_url: format!("https://api.github.com/repos/HuhDept/WinRust/actions/artifacts/{}/zip", 100 + run_id),
        expires_at: None,
    }
}

const SHA_Z: &str = "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz";
const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_F: &str = "ffffffffffffffffffffffffffffffffffffffff";

#[test]
fn channel_defaults_to_stable_for_fresh_and_unknown_values() {
    assert_eq!(UpdateChannel::from_dword(None), UpdateChannel::Stable);
    assert_eq!(UpdateChannel::from_dword(Some(0)), UpdateChannel::Stable);
    assert_eq!(UpdateChannel::from_dword(Some(99)), UpdateChannel::Stable);
    assert_eq!(UpdateChannel::from_dword(Some(1)), UpdateChannel::Developer);
    assert_eq!(UpdateChannel::Stable.to_dword(), 0);
    assert_eq!(UpdateChannel::Developer.to_dword(), 1);
}

#[test]
fn build_identity_roundtrips_rejects_corrupt_and_separates_channel() {
    let id = DevBuildIdentity {
        commit_sha: SHA_F.into(),
        run_id: 51897143622,
        run_number: 4306,
        arch: Arch::X64,
        version: "v0.8.9".into(),
    };
    let text = format_dev_build(&id);
    assert_eq!(parse_dev_build(&text), Some(id.clone()));
    assert_eq!(id.display_label(), "Commit fffffff");
    assert_eq!(id.commit_url(), format!("https://github.com/HuhDept/WinRust/commit/{SHA_F}"));
    assert_eq!(installed_version_display(Some("v0.8.9"), None), "v0.8.9");
    assert_eq!(installed_version_display(Some("v0.8.9"), Some(&id)), "Commit fffffff");

    for bad in ["", "commit=bad\nrun_id=1\nrun_number=1\narch=x64\nversion=v0.8.9\n", "commit=ffffffffffffffffffffffffffffffffffffffff\nrun_id=0\nrun_number=1\narch=x64\nversion=v0.8.9\n", &format!("commit={SHA_Z}\nrun_id=1\nrun_number=1\narch=x64\nversion=v0.8.9\n")] {
        assert_eq!(parse_dev_build(bad), None, "{bad:?}");
    }

    let dir = std::env::temp_dir().join(format!("winrust-ch-id-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(installed_dev_build_in(&dir), None);
    write_dev_build_in(&dir, &id).unwrap();
    assert_eq!(installed_dev_build_in(&dir), Some(id));
    clear_dev_build_in(&dir).unwrap();
    assert_eq!(installed_dev_build_in(&dir), None);
    clear_dev_build_in(&dir).unwrap(); // idempotent when absent
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dev_comparison_uses_monotonic_run_never_lexicographic_sha() {
    let installed = DevBuildIdentity {
        commit_sha: SHA_F.into(),
        run_id: 200,
        run_number: 4306,
        arch: Arch::X64,
        version: "v0.8.9".into(),
    };
    // Stable -> Developer with identical semver.
    assert_eq!(compare_dev_build(None, &sample_build(200, 4306, SHA_F)), DevUpdateDecision::UpdateAvailable);
    // Same commit -> no duplicate update.
    assert_eq!(compare_dev_build(Some(&installed), &sample_build(201, 4307, SHA_F)), DevUpdateDecision::UpToDate);
    // Newer run_number with lexicographically smaller SHA -> still an update!
    assert_eq!(compare_dev_build(Some(&installed), &sample_build(201, 4307, SHA_A)), DevUpdateDecision::UpdateAvailable);
    // Older run_number -> downgrade refused!
    assert_eq!(compare_dev_build(Some(&installed), &sample_build(199, 4305, SHA_F.replace('f', "e").as_str())), DevUpdateDecision::DowngradeRefused);
    // Tie-break by run_id when run_number matches.
    assert_eq!(compare_dev_build(Some(&installed), &sample_build(201, 4306, SHA_A)), DevUpdateDecision::UpdateAvailable);
}

#[test]
fn wait_for_next_stable_requires_strictly_newer_semver() {
    assert!(!should_offer_stable_after_wait("v0.8.9", "v0.8.9"));
    assert!(!should_offer_stable_after_wait("v0.8.9", "v0.8.8"));
    assert!(should_offer_stable_after_wait("v0.8.9", "v0.8.10"));
    assert!(should_offer_stable_after_wait("v0.8.9", "v0.9.0"));
    assert!(!should_offer_stable_after_wait("bad", "v0.9.0"));
}

#[test]
fn dev_update_state_roundtrips_and_discards_invalid_commit() {
    let b = sample_build(51897143622, 4306, SHA_A);
    let text = format!("checked=1700000000\ncommit={SHA_A}\nrun_id={}\nrun_number={}\nnote=ok\n", b.run_id, b.run_number);
    let st = parse_dev_update_state(&text);
    assert_eq!((st.checked, st.commit_sha.as_deref(), st.run_id, st.run_number, st.note.as_str()), (Some(1700000000), Some(SHA_A), Some(51897143622), Some(4306), "ok"));
    let bad = parse_dev_update_state("checked=5\ncommit=not-a-sha\nrun_id=0\nrun_number=abc\nnote=err\n");
    assert_eq!((bad.checked, bad.commit_sha, bad.run_id, bad.run_number), (Some(5), None, None, None));
}

#[test]
fn pending_refresh_uses_version_txt_when_ahead_of_plugins_txt() {
    let dir = std::env::temp_dir().join(format!("winrust-ch-pend-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("version.txt"), "v0.9.1").unwrap();
    fs::write(dir.join("plugins.txt"), "v0.9.0").unwrap();
    assert!(plugins_refresh_pending_for_home(&dir), "version.txt ahead of plugins.txt must stay pending");
    fs::write(dir.join("plugins.txt"), "v0.9.1").unwrap();
    assert!(!plugins_refresh_pending_for_home(&dir));
    // Missing version.txt with pending-stable.txt still reports pending.
    fs::remove_file(dir.join("version.txt")).unwrap();
    super::super::write_pending_stable_in(&dir, "v0.9.1").unwrap();
    assert!(plugins_refresh_pending_for_home(&dir));
    let _ = fs::remove_dir_all(&dir);
}
