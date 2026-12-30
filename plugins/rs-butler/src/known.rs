//! The events worth waking the owner for, and why: what an experienced hand would look up first. Everything else the logs hold
//! is only counted (the same error five times in a quarter of an hour is a finding too, see `detect`), not explained.
//! Severity 2 is an alarm, 1 a warning.

pub const WARN: u8 = 1;
pub const CRIT: u8 = 2;

/// `(severity, what it means)` for a `(provider, event id)` pair.
pub fn lookup(provider: &str, id: u32) -> Option<(u8, &'static str)> {
    Some(match (provider, id) {
        ("Microsoft-Windows-Kernel-Power", 41) => (CRIT, "The computer restarted without a clean shutdown: a power cut, a hang, or a blue screen."),
        ("Microsoft-Windows-WER-SystemErrorReporting", 1001) | ("BugCheck", 1001) => (CRIT, "Windows stopped with a bugcheck (a blue screen); the dump is in %SystemRoot%\\Minidump."),
        ("disk", 7) => (CRIT, "A bad block on a drive: back it up now and read its SMART data."),
        ("disk", 11) => (CRIT, "A controller error on a drive: the cable, the port, or the drive itself."),
        ("disk", 51) => (WARN, "An error during a paging operation: a drive that answers too slowly, or one removed at the wrong moment."),
        ("disk", 130) => (WARN, "A storage device was reset after it stopped answering."),
        ("disk", 153) => (WARN, "An I/O operation was retried: the drive took too long to answer."),
        ("disk", 157) => (WARN, "A drive was removed without being ejected: a USB disk, or a loose connector."),
        ("Ntfs", 55) | ("Microsoft-Windows-Ntfs", 55) => (CRIT, "The file system found corruption or could not finish a delayed write; run chkdsk on that volume."),
        ("Ntfs", 140) | ("Microsoft-Windows-Ntfs", 140) => (WARN, "A write to the volume was lost: the drive did not confirm a flush in time."),
        ("Microsoft-Windows-WHEA-Logger", 18) | ("Microsoft-Windows-WHEA-Logger", 19) => (CRIT, "A fatal hardware error (a machine check): the processor, its memory, or a PCIe device."),
        ("Microsoft-Windows-WHEA-Logger", 17) => (WARN, "A hardware error the machine corrected (a CPU, cache or bus error that ECC fixed). Many in a short time mean failing hardware."),
        ("Microsoft-Windows-WHEA-Logger", 1) => (WARN, "A corrected PCIe error: a card or a slot that is not seated well, or a driver."),
        ("Microsoft-Windows-WHEA-Logger", 46) | ("Microsoft-Windows-WHEA-Logger", 47) => (WARN, "A corrected memory error: a DIMM that is going, or an XMP profile it does not like."),
        ("volmgr", 161) => (WARN, "Windows could not write the crash dump after a bugcheck."),
        ("volmgr", 46) => (WARN, "The crash dump could not be initialized: check the page file and the dump settings."),
        ("EventLog", 6008) => (CRIT, "The previous shutdown was unexpected."),
        ("Microsoft-Windows-Resource-Exhaustion-Detector", 2004) => (WARN, "Windows ran out of virtual memory; the event names the programs that used the most."),
        ("Service Control Manager", 7000 | 7001 | 7009 | 7011 | 7023 | 7024 | 7031 | 7034) => (WARN, "A service failed to start, timed out or crashed; its name is in the message."),
        ("Microsoft-Windows-Kernel-Processor-Power", 37) => (WARN, "The processor limited its speed: a thermal or a power limit."),
        ("Display", 4101) => (WARN, "The display driver stopped answering and was restarted."),
        ("Tcpip", 4227) | ("Tcpip", 4231) => (WARN, "TCP ran out of ports or memory for connections."),
        ("Microsoft-Windows-Dhcp-Client", 1002) | ("Microsoft-Windows-Dhcp-Client", 1003) => (WARN, "A network adapter did not get an address."),
        ("Microsoft-Windows-Defender", 1116) => (WARN, "Defender found malware; the event names it and the file."),
        _ => return None,
    })
}

/// WinRust's own programs (`payload.txt`, and the names they are installed under): their crashes are the butler's to report first.
pub const OURS: &[&str] = &[
    "topbar.exe", "reshell.exe", "rust-capture.exe", "oxid-settings.exe", "rusty-lyrics.exe", "rust-explorer.exe", "rs-shell.exe", "rs.exe",
    "rs-launcher.exe", "rtaskmgr-win32.exe", "rs-du.exe", "debloat.exe", "rs-butler.exe", "rust-settings.exe", "rs-wallpaper.exe",
    "rust-shortcuts.exe", "wintools.exe", "wiztree.exe", "photoview.exe", "purge.exe",
];

/// Whether a crashed program is one of ours; its name in the list's spelling.
pub fn ours(app: &str) -> Option<&'static str> {
    let app = app.trim().trim_start_matches(r"\??\");
    OURS.iter().find(|o| app.rsplit(['\\', '/']).next().is_some_and(|f| f.eq_ignore_ascii_case(o))).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_answers_with_a_severity_and_a_reason() {
        assert_eq!(lookup("disk", 7).map(|k| k.0), Some(CRIT));
        assert!(lookup("Microsoft-Windows-WHEA-Logger", 17).unwrap().1.starts_with("A hardware error"));
        assert_eq!(lookup("Service Control Manager", 7031).map(|k| k.0), Some(WARN));
        assert_eq!(lookup("disk", 8), None);
        assert_eq!(lookup("Application Error", 1000), None);
    }

    #[test]
    fn our_programs_are_recognised_however_they_are_spelled() {
        assert_eq!(ours("topbar.exe"), Some("topbar.exe"));
        assert_eq!(ours(r"C:\Program Files\rtaskmgr\RTASKMGR-WIN32.EXE"), Some("rtaskmgr-win32.exe"));
        assert_eq!(ours(r"\??\C:\x\rs.exe"), Some("rs.exe"));
        assert_eq!(ours("chrome.exe"), None);
    }
}
