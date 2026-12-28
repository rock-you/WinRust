//! Friendly app name cache, trusted indirect display names, and off-thread icon loading.

use super::MixerApp;
use std::collections::{HashMap, HashSet};
use std::mem::{size_of, zeroed};
use std::sync::Mutex;
use windows::{Win32::UI::Shell::SHLoadIndirectString, core::PCWSTR};

static EXE_NAME_CACHE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn trusted_roots() -> Vec<String> {
    let mut roots = Vec::new();
    if let Ok(sr) = std::env::var("SystemRoot") {
        let base = sr.trim_end_matches('\\');
        for sub in ["System32", "SysWOW64", "SystemApps", "ImmersiveControlPanel"] {
            roots.push(format!(r"{base}\{sub}\"));
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(pf) = std::env::var(var) {
            roots.push(format!(r"{}\", pf.trim_end_matches('\\')));
        }
    }
    roots
}

fn expand_trusted_prefix(path: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(rest) = path.strip_prefix('%') {
        let (var, tail) = rest.split_once('%')?;
        let allowed = ["SystemRoot", "windir", "ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .any(|v| v.eq_ignore_ascii_case(var));
        if !allowed {
            return None;
        }
        let base = env(var)?;
        Some(format!("{}{}", base.trim_end_matches('\\'), tail))
    } else {
        Some(path.to_string())
    }
}

/// Validates an `@...` indirect display name so the elevated bar never passes UNC or user-writable paths
/// to `SHLoadIndirectString`; untrusted values return `None` and fall back to the executable's metadata.
fn trusted_indirect_string(raw: &str, roots: &[String], env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let rest = raw.strip_prefix('@')?;
    if let Some(inner) = rest.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        let (pkg, res) = inner.split_once('?')?;
        let ok_pkg = !pkg.is_empty()
            && !pkg.contains("..")
            && pkg.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'));
        let ok_res = res.get(..14).is_some_and(|p| p.eq_ignore_ascii_case("ms-resource://"))
            && !res.contains('\0');
        return (ok_pkg && ok_res).then(|| raw.to_string());
    }
    let (path_part, id_part) = rest.rsplit_once(',')?;
    let id_str = id_part.trim();
    if id_str.parse::<i32>().is_err() {
        return None;
    }
    let path_part = path_part.trim();
    let path_part = path_part.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(path_part);
    let expanded = expand_trusted_prefix(path_part, env)?;
    if expanded.is_empty()
        || expanded.contains(['/', '%', '\0', '?', '*', '"', '<', '>', '|'])
        || expanded.contains(r"\\")
    {
        return None;
    }
    let bytes = expanded.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return None;
    }
    if expanded[2..].contains(':') || expanded[3..].split('\\').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return None;
    }
    let low = expanded.to_lowercase();
    let trusted = roots.iter().any(|root| low.starts_with(&root.to_lowercase()));
    trusted.then(|| format!("@{expanded},{id_str}"))
}

pub(super) fn resolve_display_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with('@') {
        let Some(safe) = trusted_indirect_string(trimmed, &trusted_roots(), &|k| std::env::var(k).ok()) else {
            return String::new();
        };
        let src: Vec<u16> = safe.encode_utf16().chain([0]).collect();
        let mut out = [0u16; 256];
        if unsafe { SHLoadIndirectString(PCWSTR(src.as_ptr()), &mut out, None) }.is_ok() {
            let end = out.iter().position(|&c| c == 0).unwrap_or(out.len());
            let loaded = String::from_utf16_lossy(&out[..end]).trim().to_string();
            if !loaded.is_empty() && !loaded.starts_with('@') {
                return loaded;
            }
        }
        return String::new();
    }
    trimmed.to_string()
}

pub(in crate::fly) fn title() -> &'static str {
    t!(
        "Микшер громкости", "Volume mixer",
        ar: "خالط مستوى الصوت", ja: "音量ミキサー", pt: "Mixer de volume", zh: "音量合成器", cs: "Směšovač hlasitosti",
        es: "Mezclador de volumen", de: "Lautstärkemixer", fr: "Mélangeur de volume",
        tr: "Ses düzeyi karıştırıcısı", tw: "音量混音器", ko: "볼륨 믹서", uk: "Мікшер гучності", pl: "Mikser głośności"
    )
}

pub(in crate::fly) fn sound_settings_label() -> &'static str {
    t!(
        "Параметры звука", "Sound settings",
        ar: "إعدادات الصوت", ja: "サウンド設定", pt: "Configurações de som", zh: "声音设置", cs: "Nastavení zvuku",
        es: "Configuración de sonido", de: "Soundeinstellungen", fr: "Paramètres audio",
        tr: "Ses ayarları", tw: "音效設定", ko: "소리 설정", uk: "Параметри звуку", pl: "Ustawienia dźwięku"
    )
}

fn system_sounds_label() -> &'static str {
    t!(
        "Системные звуки", "System sounds",
        ar: "أصوات النظام", ja: "システム サウンド", pt: "Sons do sistema", zh: "系统声音", cs: "Systémové zvuky",
        es: "Sonidos del sistema", de: "Systemklänge", fr: "Sons système", tr: "Sistem sesleri",
        tw: "系統音效", ko: "시스템 소리", uk: "Системні звуки", pl: "Dźwięki systemowe"
    )
}

fn cached_exe_name(exe: &str) -> String {
    let key = exe.to_lowercase();
    if let Ok(guard) = EXE_NAME_CACHE.lock() {
        if let Some(name) = guard.as_ref().and_then(|m| m.get(&key)) {
            return name.clone();
        }
    }
    let resolved = unsafe { crate::apps::version_strings(exe) }
        .into_iter()
        .next()
        .or_else(|| std::path::Path::new(exe).file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).map(str::to_string))
        .unwrap_or_default();
    if let Ok(mut guard) = EXE_NAME_CACHE.lock() {
        let map = guard.get_or_insert_with(HashMap::new);
        if map.len() >= 256 {
            map.clear();
        }
        map.insert(key, resolved.clone());
    }
    resolved
}

pub(super) fn friendly_name(pid: u32, display: &str, exe: &str) -> String {
    if pid == 0 {
        return system_sounds_label().to_string();
    }
    if !display.is_empty() {
        return display.to_string();
    }
    if !exe.is_empty() {
        let name = cached_exe_name(exe);
        if !name.is_empty() {
            return name;
        }
    }
    format!("PID {pid}")
}

/// Loads `HICON`s for exe paths not yet cached on the UI thread (keys normalized lowercase; safe on a worker thread).
pub(super) fn load_missing_icons(apps: &[MixerApp], known: &HashSet<String>) -> Vec<(String, isize)> {
    use windows_sys::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for app in apps {
        if app.exe.is_empty() {
            continue;
        }
        let key = app.exe.to_lowercase();
        if known.contains(&key) || !seen.insert(key.clone()) {
            continue;
        }
        let mut sfi: SHFILEINFOW = unsafe { zeroed() };
        let w = crate::wide(&app.exe);
        let ok = unsafe { SHGetFileInfoW(w.as_ptr(), 0, &mut sfi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON) } != 0;
        out.push((key, if ok { sfi.hIcon as isize } else { 0 }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_roots() -> Vec<String> {
        vec![
            r"C:\Windows\System32\".into(),
            r"C:\Windows\SysWOW64\".into(),
            r"C:\Windows\SystemApps\".into(),
            r"C:\Program Files\".into(),
            r"C:\Program Files (x86)\".into(),
        ]
    }

    fn fake_env(k: &str) -> Option<String> {
        match k.to_ascii_lowercase().as_str() {
            "systemroot" | "windir" => Some(r"C:\Windows".into()),
            "programfiles" => Some(r"C:\Program Files".into()),
            "programfiles(x86)" => Some(r"C:\Program Files (x86)".into()),
            _ => None,
        }
    }

    #[test]
    fn indirect_strings_only_allow_trusted_system_program_or_package_sources() {
        let roots = fake_roots();
        assert_eq!(
            trusted_indirect_string(r"@%SystemRoot%\System32\AudioSrv.Dll,-202", &roots, &fake_env).as_deref(),
            Some(r"@C:\Windows\System32\AudioSrv.Dll,-202"),
        );
        assert_eq!(
            trusted_indirect_string(r#"@"C:\Program Files\App\res.dll",-101"#, &roots, &fake_env).as_deref(),
            Some(r"@C:\Program Files\App\res.dll,-101"),
        );
        let pri = "@{Microsoft.WindowsSoundRecorder_11.2405.12.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.WindowsSoundRecorder/Resources/AppTitle}";
        assert_eq!(trusted_indirect_string(pri, &roots, &fake_env).as_deref(), Some(pri));

        for bad in [
            r"@\\attacker\share\x.dll,-1",
            r"@//attacker/share/x.dll,-1",
            r"@\\?\UNC\attacker\share\x.dll,-1",
            r"@C:\Users\Public\evil.dll,-1",
            r"@C:\Windows\Temp\evil.dll,-1",
            r"@C:\Windows\System32\..\Temp\evil.dll,-1",
            r"@C:\Windows\System32\foo.dll:ads,-1",
            r"@%TEMP%\evil.dll,-1",
            r"@{\\attacker\share\x.pri?ms-resource://x}",
            r"@{C:\Users\Public\x.pri?ms-resource://x}",
            r"@C:\Windows\System32\shell32.dll,-1;extra",
        ] {
            assert_eq!(trusted_indirect_string(bad, &roots, &fake_env), None, "{bad}");
        }
    }

    #[test]
    fn resolve_display_name_drops_unc_and_keeps_plain_or_system_names() {
        assert_eq!(resolve_display_name("Spotify"), "Spotify");
        assert_eq!(resolve_display_name(r"@\\127.0.0.1\share\x.dll,-1"), "");
        assert!(!resolve_display_name(r"@%SystemRoot%\System32\AudioSrv.Dll,-202").is_empty());
    }
}
