//! The "Start in" folder and arguments of a Windows shortcut (MS-SHLLINK), without COM, and starting its program with them.

use std::path::{Path, PathBuf};

/// The "Start in" folder of a `.lnk`, when the shortcut sets one that exists. `%VAR%` is expanded as the shell does.
pub(super) fn working_dir(lnk: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(lnk).ok()?;
    let dir = expand_env(&parse_working_dir(&bytes)?);
    Path::new(&dir).is_dir().then(|| PathBuf::from(dir))
}

fn parse_working_dir(bytes: &[u8]) -> Option<String> {
    string_data(bytes, 0x10)
}

/// Starts the program `exe` the shortcut `lnk` points to, with the shortcut's arguments and "Start in" folder and the
/// desktop user's normal token. Handing the shortcut to explorer.exe starts a whole Explorer first, which is most of the
/// wait after a click on a pin. False when nothing was started: the shell has to open the shortcut then. That is also the
/// way for whatever `direct_start` leaves to it, and there is no `runas /trustlevel` here, as Explorer gets a better token.
pub fn shortcut_target(lnk: &Path, exe: &Path) -> bool {
    let Some((line, dir)) = std::fs::read(lnk).ok().and_then(|bytes| direct_start(&bytes, exe)) else { return false };
    if super::elevated() { super::as_session_user(&line, dir.as_deref()) } else { super::create_process(&line, dir.as_deref()) }
}

/// The command line and folder that start a shortcut's program as the shell would. None when only the shell can: it asks
/// for administrator rights, installs an advertised (MSI) program, applies a compatibility layer, a window state or
/// `%VAR%` arguments, keeps the look of a console window in the shortcut, grants UIAccess and warns about a download.
fn direct_start(bytes: &[u8], exe: &Path) -> Option<(String, Option<PathBuf>)> {
    const SHELL_ONLY: u32 = 0x1000 | 0x2000 | 0x2_0000; // HasDarwinID, RunAsUser, RunWithShimLayer
    const SW_SHOWNORMAL: u32 = 1;
    let u32_le = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u32_le(0)? != 0x4C || u32_le(0x14)? & SHELL_ONLY != 0 || u32_le(0x3C)? > SW_SHOWNORMAL { return None; }
    let args = shortcut_arguments(bytes);
    let mut mark = exe.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    if args.contains('%') || super::manifest::ui_access_exe(exe) || super::console_exe(exe) || std::fs::File::open(mark).is_ok() { return None; }
    let start_in = parse_working_dir(bytes).map(|d| PathBuf::from(expand_env(&d))).filter(|d| d.is_dir());
    Some((super::paths::shortcut_line(&exe.to_string_lossy(), &args), start_in.or_else(|| super::exe_dir(exe))))
}

/// Raw COMMAND_LINE_ARGUMENTS of a shortcut, empty when not specified.
pub fn shortcut_arguments(bytes: &[u8]) -> String {
    string_data(bytes, 0x20).unwrap_or_default()
}

fn string_data(bytes: &[u8], field: u32) -> Option<String> {
    const CLSID: [u8; 16] = [0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46];
    let u16_le = |o: usize| bytes.get(o..o.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_le = |o: usize| bytes.get(o..o.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u32_le(0)? != 0x4C || bytes.get(4..20)? != CLSID { return None; }
    let flags = u32_le(0x14)?;
    if flags & field == 0 { return None; }
    let mut pos = 76usize;
    if flags & 0x01 != 0 { // HasLinkTargetIDList
        let id_len = u16_le(pos)? as usize;
        pos = pos.checked_add(2)?.checked_add(id_len)?;
    }
    if flags & 0x02 != 0 { // HasLinkInfo
        let info_size = u32_le(pos)? as usize;
        pos = pos.checked_add(info_size)?;
    }
    let unicode = flags & 0x80 != 0; // IsUnicode
    // StringData order: NAME_STRING, RELATIVE_PATH, WORKING_DIR, COMMAND_LINE_ARGUMENTS, ICON_LOCATION
    for bit in [0x04u32, 0x08, 0x10, 0x20, 0x40] {
        if flags & bit == 0 { continue; }
        let chars = u16_le(pos)? as usize;
        let start = pos.checked_add(2)?;
        let end = start.checked_add(if unicode { chars.checked_mul(2)? } else { chars })?;
        let raw = bytes.get(start..end)?;
        pos = end;
        if bit == field {
            let value = if unicode {
                let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            } else {
                ansi(raw)
            };
            return (!value.trim().is_empty()).then_some(value);
        }
    }
    None
}

/// An ANSI string in the system code page (shortcuts without IsUnicode).
fn ansi(raw: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
    let n = unsafe { MultiByteToWideChar(CP_ACP, 0, raw.as_ptr(), raw.len() as i32, std::ptr::null_mut(), 0) };
    if n <= 0 { return String::from_utf8_lossy(raw).into_owned(); }
    let mut out = vec![0u16; n as usize];
    unsafe { MultiByteToWideChar(CP_ACP, 0, raw.as_ptr(), raw.len() as i32, out.as_mut_ptr(), n) };
    String::from_utf16_lossy(&out)
}

/// `%VAR%` in a "Start in" folder, as the shell expands it; an unknown name stays as written.
fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) if j > 0 => {
                let name = &after[..j];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => { out.push('%'); out.push_str(name); out.push('%'); }
                }
                rest = &after[j + 1..];
            }
            _ => { out.push('%'); rest = after; }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header-only shortcut with the given LinkFlags groups (bit, string), in StringData order.
    fn make(groups: &[(u32, &str)], unicode: bool) -> Vec<u8> {
        let mut b = vec![0u8; 76];
        b[..4].copy_from_slice(&0x4Cu32.to_le_bytes());
        b[4..20].copy_from_slice(&[0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46]);
        let mut flags = 0u32;
        for (bit, _) in groups { flags |= bit; }
        if unicode { flags |= 0x80; }
        b[0x14..0x18].copy_from_slice(&flags.to_le_bytes());
        for (_, text) in groups {
            let chars: Vec<u16> = text.encode_utf16().collect();
            b.extend_from_slice(&(chars.len() as u16).to_le_bytes());
            if unicode {
                for c in chars { b.extend_from_slice(&c.to_le_bytes()); }
            } else {
                b.extend_from_slice(text.as_bytes());
            }
        }
        b
    }

    #[test]
    fn start_in_is_read_after_the_earlier_string_fields() {
        let bytes = make(&[(0x04, "Name"), (0x08, r"..\rel"), (0x10, r"C:\My Work"), (0x20, "--arg")], true);
        assert_eq!(parse_working_dir(&bytes).as_deref(), Some(r"C:\My Work"));
        assert_eq!(shortcut_arguments(&bytes), "--arg");
        let ansi = make(&[(0x10, r"C:\Plain")], false);
        assert_eq!(shortcut_arguments(&ansi), "");
        assert_eq!(parse_working_dir(&ansi).as_deref(), Some(r"C:\Plain"));
        // no HasWorkingDir: nothing to apply
        assert_eq!(parse_working_dir(&make(&[(0x04, "Name")], true)), None);
        assert_eq!(parse_working_dir(b"not a shortcut"), None);
    }

    #[test]
    fn a_plain_shortcut_starts_its_program_with_its_arguments_and_folder() {
        let windows = PathBuf::from(std::env::var("SystemRoot").unwrap());
        let exe = windows.join("regedit.exe"); // a windowed program
        let (start_in, line) = (std::env::temp_dir(), format!("\"{}\"", exe.display()));
        let bytes = make(&[(0x10, &start_in.to_string_lossy()), (0x20, "--profile \"A B\"")], true);
        assert_eq!(direct_start(&bytes, &exe), Some((format!("{line} --profile \"A B\""), Some(start_in))));
        // no "Start in", or one that is gone: the program's own folder
        assert_eq!(direct_start(&make(&[], true), &exe), Some((line.clone(), Some(windows.clone()))));
        assert_eq!(direct_start(&make(&[(0x10, r"C:\no such folder\x")], true), &exe), Some((line, Some(windows))));
    }

    #[test]
    fn what_only_the_shell_can_apply_is_left_to_it() {
        let windows = PathBuf::from(std::env::var("SystemRoot").unwrap());
        let exe = windows.join("regedit.exe");
        for flag in [0x1000u32, 0x2000, 0x2_0000] { // an advertised program, Run as administrator, a compatibility layer
            assert_eq!(direct_start(&make(&[(flag, "")], true)[..76], &exe), None, "flag {flag:#x}");
        }
        for show in [3u32, 7] { // Run: maximized, minimized
            let mut bytes = make(&[], true);
            bytes[0x3C..0x40].copy_from_slice(&show.to_le_bytes());
            assert_eq!(direct_start(&bytes, &exe), None, "window state {show}");
        }
        assert_eq!(direct_start(&make(&[(0x20, r"%TEMP%\x")], true), &exe), None);
        assert_eq!(direct_start(&make(&[], true), &windows.join(r"System32\cmd.exe")), None, "a console program");
        assert_eq!(direct_start(b"not a shortcut", &exe), None);
        assert!(!shortcut_target(Path::new(r"C:\no such.lnk"), &exe));
        // a downloaded program: the shell shows its warning
        let marked = std::env::temp_dir().join(format!("winrust-marked-{}.exe", std::process::id()));
        std::fs::copy(&exe, &marked).unwrap();
        assert!(direct_start(&make(&[], true), &marked).is_some());
        std::fs::write(format!("{}:Zone.Identifier", marked.display()), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        assert_eq!(direct_start(&make(&[], true), &marked), None);
        std::fs::remove_file(marked).unwrap();
    }

    #[test]
    fn a_link_target_id_list_is_skipped_before_the_strings() {
        let mut b = vec![0u8; 76];
        b[..4].copy_from_slice(&0x4Cu32.to_le_bytes());
        b[4..20].copy_from_slice(&[0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46]);
        b[0x14..0x18].copy_from_slice(&(0x01u32 | 0x10 | 0x80).to_le_bytes());
        b.extend_from_slice(&3u16.to_le_bytes()); // an id list of 3 bytes
        b.extend_from_slice(&[1, 2, 3]);
        let dir: Vec<u16> = r"D:\Work".encode_utf16().collect();
        b.extend_from_slice(&(dir.len() as u16).to_le_bytes());
        for c in dir { b.extend_from_slice(&c.to_le_bytes()); }
        assert_eq!(parse_working_dir(&b).as_deref(), Some(r"D:\Work"));
    }

    #[test]
    fn environment_names_in_start_in_are_expanded() {
        assert_eq!(expand_env(r"%SystemRoot%\System32"), format!(r"{}\System32", std::env::var("SystemRoot").unwrap_or_default()));
        assert_eq!(expand_env(r"%NOPE_NOT_A_VAR%\x"), r"%NOPE_NOT_A_VAR%\x");
    }

    #[test]
    fn working_dir_reads_a_shortcut_file() {
        let dir = std::env::temp_dir();
        let file = dir.join(format!("winrust-start-in-{}.lnk", std::process::id()));
        let text = dir.to_string_lossy().to_string();
        std::fs::write(&file, make(&[(0x10, &text)], true)).unwrap();
        assert_eq!(working_dir(&file), Some(dir.clone()));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(working_dir(&file), None);
    }
}
