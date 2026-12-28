//! topbar flyouts: "Uninstall" in Start's right-click menu for Store apps (#1898) and desktop programs (#3923).
//! Store packages are listed and removed by PowerShell (for the current user only, on a worker). Desktop programs open
//! WinRust Settings' Installed apps page unelevated with the program's name: topbar never runs UninstallString itself.

use super::*;

static REMOVABLE: Mutex<Vec<String>> = Mutex::new(Vec::new()); // package families the user may remove, in lower case
static LISTED: Mutex<Vec<String>> = Mutex::new(Vec::new()); // the families Start listed when REMOVABLE was last read
static GONE: Mutex<Vec<String>> = Mutex::new(Vec::new()); // removed here: the Apps folder may list them a little longer

const APPS_FOLDER_PREFIX: &str = r"shell:AppsFolder\";

/// Strips a case-insensitive `shell:AppsFolder\` prefix from `path`.
pub(super) fn strip_apps_folder(path: &str) -> Option<&str> {
    let len = APPS_FOLDER_PREFIX.len();
    path.get(..len).filter(|s| s.eq_ignore_ascii_case(APPS_FOLDER_PREFIX)).map(|_| &path[len..])
}

/// The package family (lower case) of a Start entry, None for anything but a packaged app. Its letters are checked: the pin
/// list is a file any program can write, and the family goes into a command.
pub(super) fn family_of(path: &str) -> Option<String> {
    let rest = strip_apps_folder(path)?;
    let (family, _) = rest.split_once('!')?;
    let plain = family.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    (plain && family.contains('_')).then(|| family.to_lowercase())
}

/// The families that may go, from `family|IsFramework|NonRemovable|SignatureKind` lines. The Store stays too: without it
/// nothing brings an app back.
fn parse(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| match l.trim().split('|').collect::<Vec<_>>()[..] {
            [family, "False", fixed, kind] if fixed != "True" && kind != "System" => Some(family.to_lowercase()),
            _ => None,
        })
        .filter(|f| !f.starts_with("microsoft.windowsstore_"))
        .collect()
}

/// What the question calls the app `id`: its name, then the other apps of the same package, which go with it.
/// `names`: by app id in lower case.
fn names_of(names: &HashMap<String, String>, id: &str) -> Vec<String> {
    let id = id.to_lowercase();
    let family = id.split_once('!').map_or("", |x| x.0);
    let mut rest: Vec<String> = names.iter().filter(|(k, _)| **k != id && k.split_once('!').is_some_and(|x| x.0 == family)).map(|(_, n)| n.clone()).collect();
    rest.sort();
    let mut v = vec![names.get(&id).cloned().unwrap_or_else(|| family.to_string())];
    v.extend(rest);
    v
}

/// Runs `script` in a hidden Windows PowerShell: what it wrote, or Windows' reason for the failure.
fn powershell(script: &str) -> Result<String, String> {
    const BELOW_NORMAL: u32 = 0x4000;
    let script = format!("$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new(); try {{ {script} }} catch {{ $_.Exception.Message; exit 1 }}");
    let out = Command::new(winrust_common::launch::system_program("powershell.exe")).args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .env("PSModulePath", winrust_common::launch::system_modules())
        .creation_flags(NO_WINDOW | BELOW_NORMAL).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() { Ok(text) } else if text.is_empty() { Err(out.status.to_string()) } else { Err(text) }
}

/// After Start's list was read: which of its packages may be removed, asked again only when other packages are listed.
pub(super) fn refresh(apps: &[AppEntry]) {
    static TURN: Mutex<()> = Mutex::new(()); // one at a time, so an older answer never replaces a newer one
    let mut now: Vec<String> = apps.iter().filter_map(|a| family_of(&a.path_str)).collect();
    now.sort_unstable();
    now.dedup();
    if std::mem::replace(&mut *LISTED.lock().unwrap(), now.clone()) == now {
        return;
    }
    crate::shared::spawn(|| {
        let _turn = TURN.lock().unwrap();
        match powershell(r#"Get-AppxPackage | ForEach-Object { "$($_.PackageFamilyName)|$($_.IsFramework)|$($_.NonRemovable)|$($_.SignatureKind)" }"#) {
            Ok(out) => *REMOVABLE.lock().unwrap() = parse(&out),
            Err(_) => LISTED.lock().unwrap().clear(), // asked again with the next list
        }
    });
}

const WIN_TOOLS_FOLDERS: [&str; 7] = [
    "administrative tools", "accessories", "system tools", "windows powershell",
    "windows accessories", "windows administrative tools", "windows system",
];
const WIN_FOLDER_IDS: [&str; 3] = [
    r"{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}\",
    r"{d65231b0-b2f1-4857-a4ce-a8e7c6ea7d27}\",
    r"{f38bf404-1d43-42f2-9305-67de0b28fc23}\",
];
const PROGFILES_IDS: [&str; 3] = [
    r"{6d809377-6af0-444b-8957-a3773f02200e}\",
    r"{7c5a40ef-a0fb-4bfc-874a-c0f2e0b9fa8e}\",
    r"{905e63b6-c1bf-494e-b29c-65b732d3d21a}\",
];
const WINRUST_DIRS: [&str; 14] = [
    "winrust", "topbar", "rust-explorer", "winrust-files", "rs-search",
    "rtaskmgr", "rust-settings", "rust-shortcuts", "photoview",
    "winrust-disk", "wintools", "debloat", "purge", "plugin-launcher",
];

/// Normalizes Windows paths for containment checks: strips `\\?\`, lowercases,
/// collapses duplicate/`.` separators, and resolves `..` without popping past root.
fn norm_path(raw: &str) -> String {
    let s = raw.trim().trim_matches('"');
    let s = s.strip_prefix(r"\\?\").unwrap_or(s).to_lowercase().replace('/', "\\");
    let is_unc = s.starts_with(r"\\");
    let mut parts: Vec<&str> = Vec::new();
    for seg in s.split('\\') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            let min = usize::from(!is_unc && parts.first().is_some_and(|p| p.len() == 2 && p.ends_with(':')));
            if parts.len() > min {
                parts.pop();
            }
            continue;
        }
        parts.push(seg);
    }
    if is_unc { format!(r"\\{}", parts.join("\\")) } else { parts.join("\\") }
}

fn is_under_dir(path_norm: &str, dir_norm: &str) -> bool {
    !dir_norm.is_empty() && path_norm.strip_prefix(dir_norm).is_some_and(|r| r.is_empty() || r.starts_with('\\'))
}

fn is_winrust_path(path_norm: &str, roots_norm: &[&str]) -> bool {
    roots_norm.iter().any(|root| {
        !root.is_empty()
            && path_norm
                .strip_prefix(root)
                .and_then(|r| r.strip_prefix('\\'))
                .is_some_and(|rest| WINRUST_DIRS.contains(&rest.split('\\').next().unwrap_or("")))
    })
}

/// Pure classifier for whether a Start entry is an uninstallable desktop program (excluding Store apps,
/// Windows' own tools, and WinRust's components).
fn is_desktop_removable(path: &str, target: &str, windir: &str, roots: &[&str]) -> bool {
    let p = path.trim();
    if p.is_empty() || p.starts_with(GROUP) || family_of(p).is_some() {
        return false;
    }
    let windir = norm_path(windir);
    let roots_norm: Vec<String> = roots.iter().map(|r| norm_path(r)).collect();
    let root_refs: Vec<&str> = roots_norm.iter().map(String::as_str).collect();
    if let Some(id) = strip_apps_folder(p) {
        let low = norm_path(id);
        if low.is_empty() || low.starts_with("microsoft.windows.") || WIN_FOLDER_IDS.iter().any(|g| low.starts_with(g)) {
            return false;
        }
        if let Some(rest) = PROGFILES_IDS.iter().find_map(|g| low.strip_prefix(g)) {
            let first = rest.split('\\').next().unwrap_or("");
            return !WINRUST_DIRS.contains(&first);
        }
        return !is_under_dir(&low, &windir) && !is_winrust_path(&low, &root_refs);
    }
    if p.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("shell:")) {
        return false;
    }
    let p_norm = norm_path(p);
    if let Some(folder) = p_norm.split_once(r"\start menu\programs\").and_then(|(_, rest)| rest.split_once('\\')).map(|(f, _)| f) {
        if WIN_TOOLS_FOLDERS.contains(&folder) || folder == "winrust" {
            return false;
        }
    }
    let t_norm = norm_path(target);
    for candidate in [p_norm.as_str(), t_norm.as_str()] {
        if !candidate.is_empty() && (is_under_dir(candidate, &windir) || is_winrust_path(candidate, &root_refs)) {
            return false;
        }
    }
    true
}

fn desktop_target(path: &str) -> String {
    if !path.get(path.len().saturating_sub(4)..).is_some_and(|ext| ext.eq_ignore_ascii_case(".lnk")) {
        return String::new();
    }
    let w = wide(path);
    if let Some(target) = LNK_SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&w).map(|(t, _)| t.clone())) {
        return target;
    }
    unsafe { crate::lnk_path(&w) }
}

fn desktop_removable(path: &str) -> bool {
    let windir = std::env::var("SystemRoot").unwrap_or_default();
    let roots: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramData", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok())
        .collect();
    let root_refs: Vec<&str> = roots.iter().map(String::as_str).collect();
    let target = desktop_target(path);
    is_desktop_removable(path, &target, &windir, &root_refs)
}

/// Best display name to pre-fill in Settings' Installed apps search for a desktop program.
fn desktop_query_from(path: &str, apps_name: Option<&str>, ids: Option<&HashMap<String, String>>) -> String {
    if let Some(name) = apps_name.map(str::trim).filter(|s| !s.is_empty()) {
        return name.to_string();
    }
    if let Some(id) = strip_apps_folder(path) {
        if let Some(name) = ids.and_then(|m| m.get(&id.to_lowercase())).map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return name.to_string();
        }
        let tail = id.rsplit(['\\', '/']).next().unwrap_or(id);
        return std::path::Path::new(tail).file_stem().and_then(|s| s.to_str()).unwrap_or(tail).trim().to_string();
    }
    std::path::Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("").trim().to_string()
}

fn desktop_query(path: &str) -> String {
    let apps_name = lock_apps().iter().find(|a| a.path_str.eq_ignore_ascii_case(path)).map(|a| a.name.clone());
    let names = APP_NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let ids = names.as_ref().map(|(_, ids)| ids);
    desktop_query_from(path, apps_name.as_deref(), ids)
}

/// Whether the menu of the Start entry `path` offers to uninstall it.
pub(super) fn removable(path: &str) -> bool {
    if let Some(f) = family_of(path) {
        return REMOVABLE.lock().unwrap().contains(&f);
    }
    desktop_removable(path)
}

/// The Apps folder item `id` belongs to a package removed here and not installed again since.
pub(super) fn gone(id: &str) -> bool {
    let family = id.split_once('!').map_or("", |x| x.0).to_lowercase();
    GONE.lock().unwrap().contains(&family) && unsafe { crate::package_dir(&family) }.is_none()
}

pub(super) fn label() -> &'static str {
    t!("Удалить", "Uninstall", ar: "إلغاء التثبيت", ja: "アンインストール", pt: "Desinstalar", zh: "卸载", cs: "Odinstalovat", es: "Desinstalar", de: "Deinstallieren", fr: "Désinstaller", tr: "Kaldır", tw: "解除安裝", ko: "제거", uk: "Видалити", pl: "Odinstaluj")
}

/// For Store apps: asks first (Cancel has the focus), then removes the package for this user in the background.
/// For desktop programs: opens WinRust Settings' Installed apps page unelevated, searching for that program (#3923).
pub(super) unsafe fn ask(path: &str) {
    let Some(family) = family_of(path) else {
        if !desktop_removable(path) {
            return;
        }
        let query = desktop_query(path);
        let opened = crate::launch::winrust_settings().is_some_and(|exe| {
            AllowSetForegroundWindow(u32::MAX);
            if query.is_empty() {
                winrust_common::launch::executable_args(&exe, &["apps"])
            } else {
                winrust_common::launch::executable_args(&exe, &["apps", &query])
            }
        });
        if !opened {
            winrust_common::settings::open("ms-settings:appsfeatures");
        }
        return;
    };
    let id = strip_apps_folder(path).unwrap_or(path);
    let name = APP_NAMES.lock().unwrap().as_ref().map_or_else(|| vec![family.clone()], |(_, ids)| names_of(ids, id)).join(", ");
    let question = tf!("Удалить «{}»?\nПриложение и его данные будут удалены для вашей учётной записи.", "Uninstall \"{}\"?\nThe app and its data will be removed for your account.", ar: "إلغاء تثبيت \"{}\"؟\nستتم إزالة التطبيق وبياناته لحسابك.", ja: "「{}」をアンインストールしますか?\nアプリとそのデータがこのアカウントから削除されます。", pt: "Desinstalar \"{}\"?\nO app e os dados dele serão removidos da sua conta.", zh: "要卸载“{}”吗？\n将从你的帐户中删除该应用及其数据。", cs: "Odinstalovat „{}“?\nAplikace a její data budou odebrány z vašeho účtu.", es: "¿Desinstalar «{}»?\nLa aplicación y sus datos se quitarán de tu cuenta.", de: "„{}“ deinstallieren?\nDie App und ihre Daten werden für Ihr Konto entfernt.", fr: "Désinstaller « {} » ?\nL’application et ses données seront supprimées pour votre compte.", tr: "\"{}\" kaldırılsın mı?\nUygulama ve verileri hesabınızdan kaldırılacak.", tw: "要解除安裝「{}」嗎？\n應用程式及其資料將從您的帳戶中移除。", ko: "\"{}\"을(를) 제거할까요?\n앱과 앱 데이터가 이 계정에서 제거됩니다.", uk: "Видалити «{}»?\nПрограму та її дані буде видалено для вашого облікового запису.", pl: "Odinstalować „{}”?\nAplikacja i jej dane zostaną usunięte z Twojego konta.", name);
    if !crate::confirm("\u{E74D}", question, label(), true) {
        return;
    }
    let called = name.clone();
    let started = crate::shared::spawn(move || match powershell(&format!("Get-AppxPackage | Where-Object {{ $_.PackageFamilyName -eq '{family}' }} | Remove-AppxPackage")) {
        Ok(_) => forget(family),
        Err(why) => failed(&called, &why),
    });
    if !started {
        failed(&name, &std::io::Error::last_os_error().to_string());
    }
}

/// Takes the removed package out of Start's pins and list, on the worker that removed it.
fn forget(family: String) {
    pinned_load(); // Start may not have been opened yet, and the search card writes the same file
    {
        let mut layout = lock_pins();
        let pins: Vec<String> = layout.all_paths().into_iter().filter(|p| family_of(p).as_ref() == Some(&family)).map(str::to_string).collect();
        if !pins.is_empty() {
            pins.iter().for_each(|p| _ = layout.unpin(p));
            save_pins(&layout);
        }
    }
    GONE.lock().unwrap().push(family);
    let hw = START_HW.load(Relaxed);
    if hw != 0 {
        unsafe { PostMessageW(hw as HWND, WM_APP_APPS, 1, 0) };
    }
    // a read that began before the removal would bring the app back: let it end, then read again
    while APPS_LOADING.load(Acquire) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    load_apps();
}

fn failed(name: &str, why: &str) {
    let text = tf!("Не удалось удалить «{}».\n\n{}", "Could not uninstall \"{}\".\n\n{}", ar: "تعذّر إلغاء تثبيت \"{}\".\n\n{}", ja: "「{}」をアンインストールできませんでした。\n\n{}", pt: "Não foi possível desinstalar \"{}\".\n\n{}", zh: "无法卸载“{}”。\n\n{}", cs: "„{}“ se nepodařilo odinstalovat.\n\n{}", es: "No se pudo desinstalar «{}».\n\n{}", de: "„{}“ konnte nicht deinstalliert werden.\n\n{}", fr: "Impossible de désinstaller « {} ».\n\n{}", tr: "\"{}\" kaldırılamadı.\n\n{}", tw: "無法解除安裝「{}」。\n\n{}", ko: "\"{}\"을(를) 제거하지 못했습니다.\n\n{}", uk: "Не вдалося видалити «{}».\n\n{}", pl: "Nie udało się odinstalować „{}”.\n\n{}", name, why);
    unsafe { MessageBoxW(null_mut(), wide(&text).as_ptr(), wide("WinRust").as_ptr(), MB_OK | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_packaged_apps_have_a_family() {
        assert_eq!(family_of(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").as_deref(), Some("microsoft.windowscalculator_8wekyb3d8bbwe"));
        for p in [r"C:\Apps\x.lnk", r"shell:AppsFolder\Microsoft.Windows.Explorer", r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\VLC\vlc.exe",
            r"shell:AppsFolder\Desktop!App", r"shell:AppsFolder\a_b'; calc; '!App", "group:Tools!x", ""] {
            assert_eq!(family_of(p), None, "{p}");
        }
    }

    #[test]
    fn system_framework_and_fixed_packages_are_not_offered() {
        let out = "A.App_1|False|False|Store\r\nB.Sys_1|False|True|System\r\nC.Lib_1|True|False|Store\r\nD.Fixed_1|False|True|Store\r\nE.Shell_1|False|False|System\r\n\
            F.Side_1|False|False|Developer\r\nG.Old_1|False||Store\r\nMicrosoft.WindowsStore_8wekyb3d8bbwe|False|False|Store\r\nnoise\r\n";
        assert_eq!(parse(out), ["a.app_1", "f.side_1", "g.old_1"]);
    }

    #[test]
    fn the_question_names_every_app_of_the_package() {
        let names: HashMap<String, String> = [("mail_1!mail", "Mail"), ("mail_1!calendar", "Calendar"), ("mail_12!x", "Other"), ("c:\\x.exe", "X")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        assert_eq!(names_of(&names, "Mail_1!Mail"), ["Mail", "Calendar"]);
        assert_eq!(names_of(&names, "Mail_12!X"), ["Other"]);
        assert_eq!(names_of(&names, "New_1!App"), ["new_1"]);
    }

    #[test]
    fn desktop_classifier_excludes_windows_tools_winrust_and_store_apps() {
        let win = r"C:\Windows";
        let roots = [r"C:\Program Files", r"C:\Program Files (x86)", r"C:\ProgramData", r"C:\Users\me\AppData\Local"];
        // Regular desktop programs are offered
        assert!(is_desktop_removable(
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Firefox.lnk",
            r"C:\Program Files\Mozilla Firefox\firefox.exe",
            win,
            &roots,
        ));
        assert!(is_desktop_removable(
            r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\VideoLAN\VLC\vlc.exe",
            "",
            win,
            &roots,
        ));
        assert!(is_desktop_removable(
            r"C:\Users\me\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Steam\Portal 2.url",
            "",
            win,
            &roots,
        ));
        // Store apps are handled by the Store path, not the desktop path
        assert!(!is_desktop_removable(
            r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "",
            win,
            &roots,
        ));
        // Windows tools (paths, Start folders, AppsFolder IDs, classic panels)
        for (p, t) in [
            (r"C:\Windows\System32\devmgmt.msc", ""),
            (r"C:\Windows\System32\appwiz.cpl", ""),
            (r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Accessories\Notepad.lnk", r"C:\Windows\System32\notepad.exe"),
            (r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Administrative Tools\Services.lnk", ""),
            (r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Command Prompt.lnk", r"C:\Windows\System32\cmd.exe"),
            (r"shell:AppsFolder\Microsoft.Windows.Explorer", ""),
            (r"shell:AppsFolder\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe", ""),
            (r"shell:ControlPanelFolder", ""),
        ] {
            assert!(!is_desktop_removable(p, t, win, &roots), "should exclude Windows tool: {p}");
        }
        // WinRust components (shortcuts, direct paths, AppsFolder GUID paths)
        for (p, t) in [
            (r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinRust\WinRust Settings.lnk", r"C:\Program Files\rust-settings\rust-settings.exe"),
            (r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\PhotoView.lnk", r"C:\Program Files\photoview\photoview.exe"),
            (r"C:\Program Files\topbar\topbar.exe", ""),
            (r"C:\Program Files\WinRust\WinRust.exe", ""),
            (r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\rust-settings\rust-settings.exe", ""),
            (r"C:\ProgramData\plugin-launcher\plugin-launcher.exe", ""),
            (r"C:\Users\me\AppData\Local\WinRust\topbar.exe", ""),
            (r"\\?\C:\Program Files\.\\WinRust\\WinRust.exe", ""),
        ] {
            assert!(!is_desktop_removable(p, t, win, &roots), "should exclude WinRust component: {p}");
        }
        // Path traversal out of WinRust or into Windows
        assert!(is_desktop_removable(r"C:\Program Files\WinRust\..\OtherApp\app.exe", "", win, &roots));
        assert!(!is_desktop_removable(r"C:\Program Files\..\Windows\System32\cmd.exe", "", win, &roots));
    }

    #[test]
    fn desktop_query_prefers_start_name_then_apps_folder_then_file_stem() {
        let ids: HashMap<String, String> = [(r"{6d809377-6af0-444b-8957-a3773f02200e}\videolan\vlc\vlc.exe".into(), "VLC media player".into())].into();
        assert_eq!(desktop_query_from(r"C:\Apps\Firefox.lnk", Some("Mozilla Firefox"), Some(&ids)), "Mozilla Firefox");
        assert_eq!(desktop_query_from(r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\VideoLAN\VLC\vlc.exe", None, Some(&ids)), "VLC media player");
        assert_eq!(desktop_query_from(r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\7-Zip\7zFM.exe", None, Some(&ids)), "7zFM");
        assert_eq!(desktop_query_from(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Mozilla Firefox.lnk", None, None), "Mozilla Firefox");
    }
}
