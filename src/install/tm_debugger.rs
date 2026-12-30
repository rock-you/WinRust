//! When the IFEO `Debugger` value of taskmgr.exe is ours to write again. Also a test target (std only).

/// Repairs the IFEO `Debugger` value only when missing/blank or pointing to a stale `rtaskmgr` path,
/// leaving another Task Manager replacement (such as Process Explorer) untouched.
pub(crate) fn should_repair_tm_debugger(current: Option<&str>, expected: &str) -> bool {
    match current.map(str::trim).filter(|s| !s.is_empty()) {
        None => true,
        Some(cur) => cur.to_ascii_lowercase().contains("rtaskmgr-win32.exe") && !cur.eq_ignore_ascii_case(expected),
    }
}

#[cfg(test)]
mod tests {
    use super::should_repair_tm_debugger;

    #[test]
    fn repair_tm_debugger_only_restores_missing_or_stale_rtaskmgr() {
        let expected = r#""C:\Program Files\rtaskmgr\rtaskmgr-win32.exe""#;
        assert!(should_repair_tm_debugger(None, expected));
        assert!(should_repair_tm_debugger(Some(""), expected));
        assert!(should_repair_tm_debugger(Some("   "), expected));
        assert!(should_repair_tm_debugger(Some(r"C:\Program Files\rtaskmgr\rtaskmgr-win32.exe"), expected));
        assert!(!should_repair_tm_debugger(Some(expected), expected));
        assert!(!should_repair_tm_debugger(Some(r#""c:\program files\rtaskmgr\rtaskmgr-win32.exe""#), expected));
        assert!(!should_repair_tm_debugger(Some(r#""C:\Tools\procexp64.exe""#), expected));
        assert!(!should_repair_tm_debugger(Some(r#""C:\Tools\rtaskmgr-wrapper.exe""#), expected));
    }
}
