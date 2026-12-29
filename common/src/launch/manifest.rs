//! Whether an executable's manifest asks for UIAccess.
//!
//! A `uiAccess="true"` program (osk.exe) only starts through the shell: started with CreateProcessW / CreateProcessAsUser
//! it exits at once without a window (#4011).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Stamp {
    len: u64,
    modified: u128,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path: String,
    exe: Option<Stamp>,
    manifest: Option<Stamp>,
}

/// Results by lower-case path and file stamps; cleared when full so a long session cannot grow it without bound.
static CACHE: OnceLock<Mutex<HashMap<CacheKey, bool>>> = OnceLock::new();
const CACHE_MAX: usize = 512;

/// True when a manifest's `requestedExecutionLevel` asks for `uiAccess="true"`. Decodes UTF-8 and UTF-16 (BOM) XML;
/// comments, text and other elements are ignored.
pub fn manifest_wants_ui_access(manifest: &[u8]) -> bool {
    use quick_xml::{Reader, events::Event};
    let text = match manifest {
        [0xFF, 0xFE, rest @ ..] => {
            let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        [0xFE, 0xFF, rest @ ..] => {
            let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(manifest.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(manifest)).into_owned(),
    };
    let mut reader = Reader::from_str(&text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) | Ok(Event::Empty(tag)) => {
                if tag.local_name().as_ref().eq_ignore_ascii_case(b"requestedExecutionLevel")
                    && tag.attributes().flatten().any(|a| {
                        a.key.local_name().as_ref().eq_ignore_ascii_case(b"uiaccess")
                            && String::from_utf8_lossy(&a.value).trim().eq_ignore_ascii_case("true")
                    })
                {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// True when the executable's embedded manifest (RT_MANIFEST, id 1) asks for UIAccess, else an `<exe>.manifest`
/// beside it when the exe has no embedded manifest resource. Results are cached by path and file stamps: a launch
/// check must not map the exe on every click, but an updated exe or manifest is seen.
pub fn ui_access_exe(exe: &Path) -> bool {
    let manifest = external_manifest_path(exe);
    let key = CacheKey {
        path: exe.to_string_lossy().replace('/', "\\").to_ascii_lowercase(),
        exe: stamp(exe),
        manifest: stamp(&manifest),
    };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&found) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return found;
    }
    let found = match embedded_wants_ui_access(exe) {
        Some(wants) => wants,
        None => std::fs::read(&manifest).is_ok_and(|m| manifest_wants_ui_access(&m)),
    };
    let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
    if map.len() >= CACHE_MAX {
        map.clear();
    }
    map.insert(key, found);
    found
}

fn external_manifest_path(exe: &Path) -> PathBuf {
    let mut os = exe.as_os_str().to_os_string();
    os.push(".manifest");
    PathBuf::from(os)
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    Some(Stamp { len: meta.len(), modified })
}

/// `None` when the exe cannot be loaded or has no embedded manifest resource.
fn embedded_wants_ui_access(exe: &Path) -> Option<bool> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{FindResourceW, LoadLibraryExW, LoadResource, LockResource, SizeofResource, LOAD_LIBRARY_AS_DATAFILE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CREATEPROCESS_MANIFEST_RESOURCE_ID, RT_MANIFEST};
    let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let module = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_AS_DATAFILE);
        if module.is_null() { return None; }
        let res = FindResourceW(module, CREATEPROCESS_MANIFEST_RESOURCE_ID as usize as *const u16, RT_MANIFEST);
        let wanted = if res.is_null() { None } else {
            let data = LockResource(LoadResource(module, res));
            let size = SizeofResource(module, res) as usize;
            Some(!data.is_null() && size > 0 && manifest_wants_ui_access(std::slice::from_raw_parts(data as *const u8, size)))
        };
        FreeLibrary(module);
        wanted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_declares_ui_access() {
        assert!(manifest_wants_ui_access(br#"<requestedExecutionLevel level="highestAvailable" uiAccess="true"/>"#));
        assert!(manifest_wants_ui_access(br#"<requestedExecutionLevel UIAccess = 'TRUE'/>"#));
        assert!(manifest_wants_ui_access(br#"<?xml version="1.0" encoding="UTF-8"?><assembly><trustInfo><requestedExecutionLevel level="asInvoker" uiAccess="true" /></trustInfo></assembly>"#));
        fn utf16_bom(text: &str, big_endian: bool) -> Vec<u8> {
            let mut bytes = if big_endian { vec![0xFE, 0xFF] } else { vec![0xFF, 0xFE] };
            for unit in text.encode_utf16() {
                bytes.extend(if big_endian { unit.to_be_bytes() } else { unit.to_le_bytes() });
            }
            bytes
        }
        assert!(manifest_wants_ui_access(&utf16_bom(
            r#"<?xml version="1.0" encoding="UTF-16"?><requestedExecutionLevel level="asInvoker" uiAccess="true"/>"#, false
        )));
        assert!(manifest_wants_ui_access(&utf16_bom(r#"<requestedExecutionLevel uiAccess='true'/>"#, true)));
        assert!(!manifest_wants_ui_access(&utf16_bom(r#"<requestedExecutionLevel uiAccess="false"/>"#, false)));
        assert!(manifest_wants_ui_access(&[&[0xEF, 0xBB, 0xBF][..], br#"<requestedExecutionLevel uiAccess="true"/>"#].concat()));
        assert!(!manifest_wants_ui_access(br#"<requestedExecutionLevel level="asInvoker" uiAccess="false"/>"#));
        assert!(!manifest_wants_ui_access(br#"<requestedExecutionLevel level="asInvoker"/>"#));
        assert!(!manifest_wants_ui_access(br#"<!-- <requestedExecutionLevel uiAccess="true"/> --><requestedExecutionLevel level="asInvoker"/>"#));
        assert!(!manifest_wants_ui_access(br#"<requestedExecutionLevel level="asInvoker"/><description>uiAccess="true"</description>"#));
        assert!(!manifest_wants_ui_access(br#"<other uiAccess="true"/>"#));
        assert!(!manifest_wants_ui_access(b""));
    }

    #[test]
    fn the_on_screen_keyboard_asks_for_ui_access_and_notepad_does_not() {
        let osk = Path::new(r"C:\Windows\System32\osk.exe");
        let notepad = Path::new(r"C:\Windows\System32\notepad.exe");
        if osk.exists() { assert!(ui_access_exe(osk), "osk.exe asks for UIAccess"); }
        if notepad.exists() { assert!(!ui_access_exe(notepad), "notepad.exe does not"); }
        assert!(!ui_access_exe(Path::new(r"C:\no\such\program.exe")), "a missing file does not");
    }

    #[test]
    fn the_verdict_follows_a_changed_external_manifest() {
        let dir = std::env::temp_dir().join(format!("winrust-manifest-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("changed.exe");
        let manifest = dir.join("changed.exe.manifest");
        std::fs::write(&manifest, r#"<requestedExecutionLevel uiAccess="true"/>"#).unwrap();
        assert!(ui_access_exe(&exe));
        std::fs::write(&manifest, r#"<requestedExecutionLevel uiAccess="false"/>"#).unwrap();
        assert!(!ui_access_exe(&exe), "a changed manifest must not use the cached verdict");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_embedded_manifest_wins_over_an_external_one() {
        let osk = Path::new(r"C:\Windows\System32\osk.exe");
        if !osk.exists() { return; }
        let dir = std::env::temp_dir().join(format!("winrust-manifest-embedded-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("copy.exe");
        std::fs::copy(osk, &copy).unwrap();
        std::fs::write(format!("{}.manifest", copy.display()), r#"<requestedExecutionLevel uiAccess="false"/>"#).unwrap();
        assert!(ui_access_exe(&copy), "the embedded manifest wins; an external one is ignored");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
