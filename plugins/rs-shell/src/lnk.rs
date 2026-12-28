/// Extracts the local target `.exe` path from a Windows `.lnk` (MS-SHLLINK) binary's LinkInfo block, if present.
/// Combines LocalBasePath with CommonPathSuffix (preferring Unicode offsets when LinkInfoHeaderSize >= 0x24).
pub(crate) fn parse_lnk_target(bytes: &[u8]) -> Option<String> {
    const CLSID: [u8; 16] = [0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46];
    let u16_le = |o: usize| bytes.get(o..o.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_le = |o: usize| bytes.get(o..o.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u32_le(0)? != 0x4C || bytes.get(4..20)? != CLSID { return None; }
    let flags = u32_le(0x14)?;
    let mut pos = 76usize;
    if flags & 0x01 != 0 {
        let id_len = u16_le(pos)? as usize;
        pos = pos.checked_add(2)?.checked_add(id_len)?;
    }
    if flags & 0x02 == 0 { return None; }
    let info_size = u32_le(pos)? as usize;
    let hdr_size = u32_le(pos.checked_add(4)?)? as usize;
    let info_flags = u32_le(pos.checked_add(8)?)?;
    if hdr_size < 0x1C || info_size < hdr_size || info_flags & 1 == 0 { return None; }
    let info_end = pos.checked_add(info_size)?.min(bytes.len());
    let read_utf16 = |off_field: usize| -> Option<String> {
        let off = u32_le(pos.checked_add(off_field)?)? as usize;
        let start = pos.checked_add(off)?;
        if off == 0 || start >= info_end { return None; }
        let units: Vec<u16> = bytes[start..info_end]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    };
    let read_ansi = |off_field: usize| -> Option<String> {
        let off = u32_le(pos.checked_add(off_field)?)? as usize;
        let start = pos.checked_add(off)?;
        if off == 0 || start >= info_end { return None; }
        let slice = &bytes[start..info_end];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        Some(String::from_utf8_lossy(&slice[..end]).into_owned())
    };
    let join_suffix = |mut base: String, suffix: Option<String>| -> String {
        if let Some(s) = suffix.filter(|s| !s.is_empty()) {
            if !base.ends_with(['\\', '/']) && !s.starts_with(['\\', '/']) {
                base.push('\\');
            }
            base.push_str(&s);
        }
        base
    };
    let path = if hdr_size >= 0x24 {
        read_utf16(0x1C).map(|b| join_suffix(b, read_utf16(0x20)))
    } else {
        None
    };
    // shortcut: ANSI LinkInfo without Unicode offsets is read as lossy UTF-8; non-ASCII Windows shortcuts normally write Unicode offsets
    let path = path.or_else(|| read_ansi(0x10).map(|b| join_suffix(b, read_ansi(0x18))))?;
    path.to_ascii_lowercase().ends_with(".exe").then_some(path)
}

/// Keep the full path so two packages with the same exe name stay distinct.
pub(crate) fn lnk_target(cmd: &str) -> Option<(String, String)> {
    let raw = cmd.trim().trim_matches('"');
    if !raw.to_ascii_lowercase().ends_with(".lnk") { return None; }
    let bytes = std::fs::read(raw).ok()?;
    Some((parse_lnk_target(&bytes)?, winrust_common::launch::shortcut_arguments(&bytes)))
}

/// Starts a `.lnk` without `cmd.exe`: a shortcut naming a local `.exe` starts that exe with the shortcut's arguments
/// and "Start in" folder. Anything else goes to the shell with error UI suppressed, so a blocked or broken Startup
/// shortcut never pops a "no associated app" dialog from the launcher's `cmd /c start`.
pub(crate) fn launch_shortcut(cmd: &str) -> Option<(String, String)> {
    let raw = cmd.trim().trim_matches('"');
    if !raw.to_ascii_lowercase().ends_with(".lnk") { return None; }
    if let Some((exe, args)) = lnk_target(raw) {
        let ok = winrust_common::launch::new_instance(&exe, &args, raw);
        crate::shell::log(&format!("start shortcut {raw} -> {ok} ({exe})"));
        return ok.then_some((exe, args));
    }
    let ok = shell_execute_quiet(raw);
    crate::shell::log(&format!("start shell {raw} -> {ok}"));
    ok.then(|| (String::new(), String::new()))
}

/// `ShellExecuteExW("open", file)` without error boxes. Used for shortcuts whose target is not a local `.exe`.
fn shell_execute_quiet(path: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::UI::Shell::{SHELLEXECUTEINFOW, ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let file: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
    info.lpFile = file.as_ptr();
    info.nShow = SW_SHOWNORMAL;
    let ok = unsafe { ShellExecuteExW(&mut info) } != 0;
    if ok && !info.hProcess.is_null() {
        unsafe { CloseHandle(info.hProcess); }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal MS-SHLLINK: ANSI LinkInfo to `exe`, then Unicode COMMAND_LINE_ARGUMENTS.
    fn shortcut(exe: &str, args: &str) -> Vec<u8> {
        let mut b = vec![0u8; 76];
        b[..4].copy_from_slice(&0x4Cu32.to_le_bytes());
        b[4..20].copy_from_slice(&[0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46]);
        b[0x14..0x18].copy_from_slice(&(0x02u32 | 0x20 | 0x80).to_le_bytes());
        let path = exe.as_bytes();
        let info_size = (0x1Cu32 + path.len() as u32 + 1).to_le_bytes();
        b.extend_from_slice(&info_size); // LinkInfo size
        b.extend_from_slice(&0x1Cu32.to_le_bytes()); // LinkInfoHeaderSize
        b.extend_from_slice(&1u32.to_le_bytes()); // VolumeIDAndLocalBasePath
        b.extend_from_slice(&0u32.to_le_bytes()); // VolumeIDOffset
        b.extend_from_slice(&0x1Cu32.to_le_bytes()); // LocalBasePathOffset
        b.extend_from_slice(&0u32.to_le_bytes()); // CommonNetworkLinkOffset
        b.extend_from_slice(&0u32.to_le_bytes()); // CommonPathSuffixOffset
        b.extend_from_slice(path);
        b.push(0);
        let units: Vec<u16> = args.encode_utf16().collect();
        b.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for u in units { b.extend_from_slice(&u.to_le_bytes()); }
        b
    }

    #[test]
    fn shortcut_target_keeps_its_arguments() {
        let path = std::env::temp_dir().join(format!("winrust-lnk-args-{}.lnk", std::process::id()));
        std::fs::write(&path, shortcut(r"C:\soft\app.exe", r#"--auto "x y""#)).unwrap();
        let raw = path.to_string_lossy().into_owned();
        assert_eq!(lnk_target(&raw), Some((r"C:\soft\app.exe".into(), r#"--auto "x y""#.into())));
        assert_eq!(lnk_target(&format!("\"{raw}\"")), Some((r"C:\soft\app.exe".into(), r#"--auto "x y""#.into())));
        let _ = std::fs::remove_file(&path);
        assert_eq!(lnk_target("C:\\missing\\nope.lnk"), None);
        assert_eq!(lnk_target("notepad.exe"), None);
        assert_eq!(lnk_target(&raw), None, "removed");
    }
}

