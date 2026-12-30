use std::path::Path;
use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar, WideCharToMultiByte};

pub(super) const MAX: u64 = 50 << 20;

/// How the file was stored; saving keeps it, so opening and saving changes nothing else.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Enc {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Ansi,
}

/// The line end a file is saved with: the one most of its lines have, so one pasted CRLF does not rewrite a whole LF file.
pub(super) fn mostly_lf(s: &str) -> bool {
    let crlf = s.matches("\r\n").count();
    s.matches('\n').count() > 2 * crlf
}

pub(super) fn ansi_to_string(b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    unsafe {
        let n = MultiByteToWideChar(CP_ACP, 0, b.as_ptr(), b.len() as i32, std::ptr::null_mut(), 0);
        let mut u = vec![0u16; n.max(0) as usize];
        MultiByteToWideChar(CP_ACP, 0, b.as_ptr(), b.len() as i32, u.as_mut_ptr(), n);
        String::from_utf16_lossy(&u)
    }
}

/// None when the ANSI code page cannot hold the text.
pub(super) fn string_to_ansi(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() {
        return Some(vec![]);
    }
    let u: Vec<u16> = s.encode_utf16().collect();
    let mut b = vec![0u8; u.len() * 4];
    let n = unsafe { WideCharToMultiByte(CP_ACP, 0, u.as_ptr(), u.len() as i32, b.as_mut_ptr(), b.len() as i32, std::ptr::null(), std::ptr::null_mut()) };
    b.truncate(n.max(0) as usize);
    // a UTF-8 system code page forbids the used-default flag, so compare the way back instead
    (n > 0 && ansi_to_string(&b) == s).then_some(b)
}

/// None = not a text file.
pub fn decode(b: &[u8]) -> Option<(String, Enc)> {
    let utf16 = |b: &[u8], f: fn([u8; 2]) -> u16| {
        b.len().is_multiple_of(2).then(|| String::from_utf16(&b.chunks(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>()).ok()).flatten()
    };
    let r = match b {
        [0xEF, 0xBB, 0xBF, rest @ ..] => (String::from_utf8(rest.to_vec()).ok()?, Enc::Utf8Bom),
        [0xFF, 0xFE, rest @ ..] => (utf16(rest, u16::from_le_bytes)?, Enc::Utf16Le),
        [0xFE, 0xFF, rest @ ..] => (utf16(rest, u16::from_be_bytes)?, Enc::Utf16Be),
        _ => match std::str::from_utf8(b) {
            Ok(s) => (s.to_string(), Enc::Utf8),
            // the system code page cannot read some bytes (always so when it is UTF-8): saving would write \u{FFFD} over them
            Err(_) => (Some(ansi_to_string(b)).filter(|s| !s.contains('\u{FFFD}'))?, Enc::Ansi),
        },
    };
    (!r.0.contains('\0')).then_some(r)
}

/// Some text logs carry embedded NULs. Be conservative: only preview UTF-8 with a text
/// header, text after the last NUL, sparse NULs and no other binary controls.
pub(super) fn nul_preview(bytes: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(bytes).ok()?;
    let s = s.strip_prefix('\u{feff}').unwrap_or(s);
    let (head, _) = s.split_once('\0')?;
    let tail = s.rsplit_once('\0')?.1;
    if !head.contains('\n') || head.trim().is_empty() || tail.trim().is_empty()
        || s.as_bytes().iter().filter(|&&b| b == 0).count() > s.len() / 8
        || s.chars().any(|c| c.is_control() && !matches!(c, '\0' | '\r' | '\n' | '\t'))
    { return None; }
    Some(s.replace('\0', "\u{2400}"))
}

/// Text the system code page cannot read whole: some of its bytes come out as \u{FFFD}.
pub(super) fn bad_bytes_preview(b: &[u8]) -> Option<String> {
    let s = ansi_to_string(b);
    let bad = s.matches('\u{FFFD}').count();
    (bad > 0 && bad <= s.len() / 8 && !s.chars().any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))).then_some(s)
}

pub fn encode(s: &str, e: Enc) -> Option<Vec<u8>> {
    Some(match e {
        Enc::Utf8 => s.as_bytes().to_vec(),
        Enc::Utf8Bom => [&[0xEF, 0xBB, 0xBF], s.as_bytes()].concat(),
        Enc::Utf16Le => [0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
        Enc::Utf16Be => [0xFE, 0xFF].into_iter().chain(s.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
        Enc::Ansi => string_to_ansi(s)?,
    })
}

/// Read the existing disk snapshot before the save conflict check.
pub(super) fn read_before_save(p: &Path, base: Option<&[u8]>) -> std::io::Result<Option<Vec<u8>>> {
    // A missing file or a verified unchanged oversized file needs no conflict dialog.
    let file = match std::fs::File::open(p) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let len = file.metadata()?.len();
    snapshot(file, len, base, MAX)
}

fn snapshot(mut file: impl std::io::Read, len: u64, base: Option<&[u8]>, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::{Error, ErrorKind, Read};
    let too_large = || Error::from(ErrorKind::FileTooLarge);
    if len > limit {
        // Save As can create a larger file than Open accepts. Compare that baseline
        // in chunks, without loading another copy or offering an oversized reload.
        let old = base.filter(|b| b.len() as u64 == len).ok_or_else(too_large)?;
        let mut buf = [0; 64 * 1024];
        for chunk in old.chunks(buf.len()) {
            file.read_exact(&mut buf[..chunk.len()])?;
            if &buf[..chunk.len()] != chunk { return Err(too_large()); }
        }
        if file.read(&mut buf[..1])? != 0 { return Err(too_large()); }
        return Ok(None);
    }
    // A log can keep growing after metadata was read.
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit { return Err(too_large()); }
    Ok(Some(bytes))
}

#[test]
fn save_checks_growth_and_large_previous_saves() {
    use std::io::ErrorKind::FileTooLarge;
    let mut growing = &b"abcdef"[..];
    assert_eq!(snapshot(&mut growing, 2, None, 4).unwrap_err().kind(), FileTooLarge);
    assert_eq!(growing, b"f");
    assert_eq!(snapshot(&b"abcd"[..], 4, None, 4).unwrap().unwrap(), b"abcd");
    let old = vec![b'a'; 65537];
    let check = |bytes: &[u8]| snapshot(bytes, old.len() as u64, Some(&old), 4);
    assert!(check(&old).unwrap().is_none());
    assert!(check(&old[..65536]).is_err());
    let mut changed = old.clone();
    changed.push(b'b');
    assert_eq!(check(&changed).unwrap_err().kind(), FileTooLarge);
    changed.remove(0);
    assert_eq!(check(&changed).unwrap_err().kind(), FileTooLarge);
}

/// Writes beside the target and swaps it in: a failed write leaves the old file whole. An existing file keeps its
/// permissions, encryption and streams (ReplaceFileW), a symlink stays a link.
pub fn write_atomic(p: &Path, b: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use windows_sys::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
    let p = &std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let wide = |s: &std::ffi::OsStr| std::os::windows::ffi::OsStrExt::encode_wide(s).chain([0]).collect::<Vec<u16>>();
    let r = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(b).and_then(|_| f.sync_all())).and_then(|_| {
        let swapped = unsafe { ReplaceFileW(wide(p.as_os_str()).as_ptr(), wide(&tmp).as_ptr(), std::ptr::null(), REPLACEFILE_IGNORE_MERGE_ERRORS, std::ptr::null(), std::ptr::null()) } != 0;
        // a new file, or a file system without ReplaceFileW
        if swapped { Ok(()) } else { std::fs::rename(&tmp, p) }
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

