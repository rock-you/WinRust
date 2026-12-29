//! Name of the folder `with_payload` unpacks into. Also a test target (std only).
use std::path::{Path, PathBuf};

/// Every payload staging folder starts with this, so a sweep can tell ours from anything else in `home`.
pub(crate) const PREFIX: &str = "plugin-launcher-tmp-";

/// One staging folder under `home` (`%ProgramFiles%\WinRust`): the PID says whose it is, the nonce (a
/// timestamp) keeps it apart from a leftover of an earlier run whose PID was recycled (#3657).
pub(crate) fn staging_dir(home: &Path, pid: u32, nonce: u64) -> PathBuf {
    home.join(format!("{PREFIX}{pid}-{nonce}"))
}

/// The PID written into a staging folder name, exactly as `staging_dir` writes it: unsigned decimals with
/// no padding, sign or extra segments, so a look-alike folder is never taken for ours.
pub(crate) fn staging_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(PREFIX)?;
    let (pid, nonce) = rest.split_once('-')?;
    let pid: u32 = pid.parse().ok()?;
    let nonce: u64 = nonce.parse().ok()?;
    (pid > 0 && rest == format!("{pid}-{nonce}")).then_some(pid)
}

/// The PID in a pre-#3657 staging name (`plugin-launcher-tmp-<pid>`, no nonce), exactly as the old code
/// wrote it. Only the root sweep reads these; the current shape is `staging_pid`'s.
pub(crate) fn legacy_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(PREFIX)?;
    let pid: u32 = rest.parse().ok()?;
    (pid > 0 && rest == format!("{pid}")).then_some(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_dir_is_under_home_not_the_program_files_root() {
        let home = Path::new(r"C:\Program Files\WinRust");
        let d = staging_dir(home, 10004, 42);
        assert_eq!(d, home.join("plugin-launcher-tmp-10004-42"));
        assert_eq!(d.parent(), Some(home));
    }

    #[test]
    fn staging_pid_reads_back_the_pid() {
        assert_eq!(staging_pid("plugin-launcher-tmp-10004-42"), Some(10004));
        assert_eq!(staging_pid("plugin-launcher-tmp-1-0"), Some(1));
        for pid in [1u32, 42, 10004, u32::MAX] {
            let name = staging_dir(Path::new("h"), pid, 7).file_name().unwrap().to_string_lossy().into_owned();
            assert_eq!(staging_pid(&name), Some(pid), "{name}");
        }
    }

    #[test]
    fn staging_pid_rejects_anything_but_the_exact_shape() {
        for name in [
            "plugin-launcher-tmp-10004",       // the pre-#3657 name, without a nonce
            "plugin-launcher-tmp-",            //
            "plugin-launcher-tmp-0-42",        // no PID 0
            "plugin-launcher-tmp-0100-42",     // padded
            "plugin-launcher-tmp-+100-42",     // signed (parse would take it)
            "plugin-launcher-tmp-100-042",     // padded nonce
            "plugin-launcher-tmp-100-",        //
            "plugin-launcher-tmp--100-42",     //
            "plugin-launcher-tmp-100-42-7",    // extra segment
            "plugin-launcher-tmp-100-x",       //
            "plugin-launcher-tmp-4294967296-42", // a PID past u32
            "plugin-launcher-tmp-100-18446744073709551616", // a nonce past u64
            "update-10004-42",                 // the updater's own staging shape
            "WinRust",                         //
            "",                                //
        ] {
            assert_eq!(staging_pid(name), None, "{name}");
        }
    }

    #[test]
    fn legacy_pid_reads_only_the_pre_3657_shape() {
        assert_eq!(legacy_pid("plugin-launcher-tmp-10004"), Some(10004));
        assert_eq!(legacy_pid("plugin-launcher-tmp-1"), Some(1));
        for name in [
            "plugin-launcher-tmp-10004-42", // the current shape is staging_pid's
            "plugin-launcher-tmp-",
            "plugin-launcher-tmp-0",
            "plugin-launcher-tmp-0100",
            "plugin-launcher-tmp-+100",
            "plugin-launcher-tmp-4294967296",
            "plugin-launcher-tmp-100-x",
            "update-10004",
            "",
        ] {
            assert_eq!(legacy_pid(name), None, "{name}");
        }
    }

    #[test]
    fn different_nonces_never_collide() {
        let home = Path::new(r"C:\Program Files\WinRust");
        assert_ne!(staging_dir(home, 10004, 1), staging_dir(home, 10004, 2));
        assert_ne!(staging_dir(home, 10004, 1), staging_dir(home, 10005, 1));
    }
}
