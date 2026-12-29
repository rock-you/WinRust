//! Console, terminal, VS Code, shortcut target, and shared menu label helpers.
use crate::*;

/// Opens a command prompt in `dir`.
pub(crate) fn open_cmd(dir: &Path) {
    let comspec = env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
    let d = dir.to_string_lossy();
    // cmd refuses a network folder as its current folder and opens in C:\Windows: `pushd` gives the folder a drive letter
    let _ = match system32().filter(|_| d.starts_with(r"\\") && !d.starts_with(r"\\?\")) {
        Some(sys) => spawn_console(Path::new(&comspec), &cmd_args(&d), &sys, SW_SHOWNORMAL),
        None => spawn_console(Path::new(&comspec), "", dir, SW_SHOWNORMAL),
    };
}

/// Starts the console program `exe` with `args` in `dir`, in a console of its own and with that console's input and output.
/// `Command` would hand it ours, and rs-shell starts us with NUL: cmd and PowerShell read its end and close at once (#1890).
pub(crate) fn spawn_console(exe: &Path, args: &str, dir: &Path, show: i32) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{CREATE_NEW_CONSOLE, CreateProcessW, PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW};
    let (mut cmd, cwd) = (w(&format!("\"{}\" {args}", exe.display())), w(&dir.to_string_lossy()));
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = show as u16;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(ptr::null(), cmd.as_mut_ptr(), ptr::null(), ptr::null(), 0, CREATE_NEW_CONSOLE, ptr::null(), cwd.as_ptr(), &si, &mut pi) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        CloseHandle(pi.hThread);
        Ok(OwnedHandle::from_raw_handle(pi.hProcess as _))
    }
}

/// A folder on disk a console can start in: not the Recycle Bin, a phone or the inside of an archive.
pub(crate) fn console_dir(dir: &Path) -> bool { dir.is_absolute() && dir.is_dir() && zipx::split_zip(dir).is_none() && !sh::is_portable(&dir.to_path_buf()) }

/// cmd's arguments to start in `dir`. Inside quotes only `%` still means something to cmd (file names cannot hold `"`):
/// each one goes outside the quotes as `^%`, so a folder named `%x%` is not expanded; /V:OFF keeps `!` plain.
pub(crate) fn cmd_args(dir: &str) -> String { format!("/V:OFF /k pushd \"{}\"", dir.replace('%', "\"^%\"")) }

/// PowerShell's command to go to `dir`: a single-quoted literal path, PowerShell's four single-quote characters doubled.
pub(crate) fn ps_cd(dir: &str) -> String {
    let q: String = dir.chars().flat_map(|c| if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') { vec![c, c] } else { vec![c] }).collect();
    format!("Set-Location -LiteralPath '{q}'")
}

const POWERSHELL: &str = r"WindowsPowerShell\v1.0\powershell.exe";

pub(crate) fn system32() -> Option<PathBuf> {
    let mut sys = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(sys.as_mut_ptr(), 260) } as usize;
    (n > 0 && n < sys.len()).then(|| PathBuf::from(String::from_utf16_lossy(&sys[..n])))
}

/// Windows PowerShell in `dir`.
pub(crate) fn open_ps(h: HWND, dir: &Path) {
    let Some(sys) = system32() else { return };
    if let Err(e) = spawn_console(&sys.join(POWERSHELL), "", dir, SW_SHOWNORMAL) { warn(h, &e.to_string()); }
}

/// cmd or Windows PowerShell as administrator in `dir` (UAC asks), by full path from System32. An elevated System32
/// program starts in System32 whatever folder is asked for, so the folder goes in its arguments.
pub(crate) fn open_admin(h: HWND, dir: &Path, ps: bool) {
    let Some(sys) = system32() else { return };
    let d = dir.to_string_lossy();
    let (exe, args) = if ps { (sys.join(POWERSHELL), format!("-NoExit -Command \"{}\"", ps_cd(&d))) } else { (sys.join("cmd.exe"), cmd_args(&d)) };
    crate::actions::run_admin_in(h, &exe, Some(&args), Some(dir));
}

pub(crate) fn cmd_admin_label() -> &'static str { t!("Открыть cmd от имени администратора", "Open cmd as administrator", ar: "فتح cmd كمسؤول", ja: "管理者としてコマンド プロンプトを開く", pt: "Abrir cmd como administrador", zh: "以管理员身份打开命令提示符", es: "Abrir cmd como administrador", de: "cmd als Administrator öffnen", fr: "Ouvrir l’invite de commandes en tant qu’administrateur", tr: "cmd'yi yönetici olarak aç", tw: "以系統管理員身分開啟命令提示字元", uk: "Відкрити cmd від імені адміністратора", pl: "Otwórz cmd jako administrator") }

pub(crate) fn ps_label() -> &'static str { t!("Открыть PowerShell здесь", "Open PowerShell here", ar: "فتح PowerShell هنا", ja: "ここで PowerShell を開く", pt: "Abrir PowerShell aqui", zh: "在此处打开 PowerShell", cs: "Otevřít PowerShell zde", es: "Abrir PowerShell aquí", de: "PowerShell hier öffnen", fr: "Ouvrir PowerShell ici", tr: "PowerShell'i burada aç", tw: "在此處開啟 PowerShell", ko: "여기에서 PowerShell 열기", uk: "Відкрити PowerShell тут", pl: "Otwórz tutaj PowerShell") }

pub(crate) fn ps_admin_label() -> &'static str { t!("Открыть PowerShell от имени администратора", "Open PowerShell as administrator", ar: "فتح PowerShell كمسؤول", ja: "管理者として PowerShell を開く", pt: "Abrir PowerShell como administrador", zh: "以管理员身份打开 PowerShell", es: "Abrir PowerShell como administrador", de: "PowerShell als Administrator öffnen", fr: "Ouvrir PowerShell en tant qu’administrateur", tr: "PowerShell'i yönetici olarak aç", tw: "以系統管理員身分開啟 PowerShell", uk: "Відкрити PowerShell від імені адміністратора", pl: "Otwórz PowerShell jako administrator", cs: "Otevřít PowerShell jako správce", ko: "관리자 권한으로 PowerShell 열기") }

pub(crate) fn wt() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps\wt.exe")).filter(|p| p.symlink_metadata().is_ok()) // an app alias: is_file() is false for it
}

/// Visual Studio Code, installed for this user or for everybody.
pub(crate) fn code() -> Option<PathBuf> {
    [("LOCALAPPDATA", r"Programs\Microsoft VS Code\Code.exe"), ("ProgramFiles", r"Microsoft VS Code\Code.exe")]
        .into_iter()
        .find_map(|(v, sub)| Some(PathBuf::from(env::var_os(v)?).join(sub)).filter(|p| p.is_file()))
}

pub(crate) fn term_label() -> &'static str { t!("Открыть в Терминале", "Open in Terminal", ar: "فتح في Terminal", ja: "ターミナルで開く", pt: "Abrir no Terminal", zh: "在终端中打开", es: "Abrir en Terminal", de: "In Terminal öffnen", fr: "Ouvrir dans le terminal", tr: "Terminal'de aç", tw: "在終端機中開啟", uk: "Відкрити в Терміналі", pl: "Otwórz w Terminalu") }

pub(crate) fn code_label() -> &'static str { t!("Открыть в VS Code", "Open in VS Code", ar: "فتح في VS Code", ja: "VS Code で開く", pt: "Abrir no VS Code", zh: "在 VS Code 中打开", es: "Abrir en VS Code", de: "In VS Code öffnen", fr: "Ouvrir dans VS Code", tr: "VS Code'da aç", tw: "在 VS Code 中開啟", uk: "Відкрити у VS Code", pl: "Otwórz w VS Code") }

fn term_command(exe: &Path, dir: &Path) -> std::process::Command {
    // A semicolon in a literal -d path would start a second Terminal command.
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["-d", "."]).current_dir(dir);
    cmd
}

fn code_command(exe: &Path, paths: &[PathBuf]) -> std::process::Command {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(paths);
    cmd
}

pub(crate) fn open_term(h: HWND, dir: &Path) {
    if let Some(exe) = wt() {
        if let Err(e) = term_command(&exe, dir).spawn() { warn(h, &e.to_string()); }
    }
}

pub(crate) fn open_code(h: HWND, paths: &[PathBuf]) {
    if let Some(exe) = code() {
        if let Err(e) = code_command(&exe, paths).spawn() { warn(h, &e.to_string()); }
    }
}

/// Where a shortcut points, when that still exists ("Open file location" on a .lnk).
pub(crate) fn link_target(lnk: &Path) -> Option<PathBuf> { link_path(lnk).filter(|t| t.exists()) }

/// The file or folder a shortcut names, there or not.
pub(crate) fn link_path(lnk: &Path) -> Option<PathBuf> {
    use windows::{core::{Interface, PCWSTR}, Win32::{System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ}, UI::Shell::{IShellLinkW, ShellLink}}};
    if !lnk.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) { return None; }
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(PCWSTR(w(&lnk.to_string_lossy()).as_ptr()), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, ptr::null_mut(), 0).ok()?; // no resolve: a dead link must not make the menu wait
        let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        (n > 0).then(|| PathBuf::from(String::from_utf16_lossy(&b[..n])))
    }
}

/// Opens a folder window on `target`'s folder with it selected (the file manager's own `/select` command line).
pub(crate) fn show_in_folder(target: &Path) {
    use std::os::windows::process::CommandExt;
    // argv-quoted: a `"` in the name must not end the argument early
    let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).raw_arg(format!("/select,{}", winrust_common::launch::quoted_arg(&target.display().to_string()))).spawn();
}

/// Always opens a dedicated new window on `target`'s folder with `target` selected (bypasses single-window forwarding).
pub(crate) fn show_in_new_window(target: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new(env::current_exe().unwrap_or_default())
        .arg("--new-window")
        .raw_arg(format!("/select,{}", winrust_common::launch::quoted_arg(&target.display().to_string())))
        .spawn();
}

/// Opens `target`'s parent folder in a new foreground tab of the current window and selects `target`.
pub(crate) fn open_location_in_tab(h: HWND, target: &Path) {
    let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) else {
        show_in_folder(target);
        return;
    };
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned());
    tab_open_front(h, parent.to_path_buf(), move || { if let Some(n) = name { select_row(&n); } });
}

/// The item to reveal in its parent folder for "Open file location" (Recent, Home, Search, or a `.lnk` shortcut).
pub(crate) fn location_target(dir: &Path, paths: &[PathBuf], searching: bool, recent: bool) -> Option<PathBuf> {
    let [p] = paths else { return None };
    if sh::is_portable(p) { return None; }
    if recent || is_home(dir) || searching {
        return p.parent().filter(|d| !d.as_os_str().is_empty()).map(|_| p.clone());
    }
    link_target(p)
}

pub(crate) fn open_location_label() -> &'static str {
    t!("Открыть расположение файла", "Open file location", ar: "فتح موقع الملف", ja: "ファイルの場所を開く", pt: "Abrir local do arquivo", zh: "打开文件位置", cs: "Otevřít umístění souboru", es: "Abrir ubicación del archivo", de: "Dateispeicherort öffnen", fr: "Ouvrir l’emplacement du fichier", tr: "Dosya konumunu aç", tw: "開啟檔案位置", ko: "파일 위치 열기", uk: "Відкрити розташування файлу", pl: "Otwórz lokalizację pliku")
}

pub(crate) fn open_location_new_window_label() -> &'static str {
    t!("Открыть расположение файла в новом окне", "Open file location in new window", ar: "فتح موقع الملف في نافذة جديدة", ja: "ファイルの場所を新しいウィンドウで開く", pt: "Abrir local do arquivo em nova janela", zh: "在新窗口中打开文件位置", cs: "Otevřít umístění souboru v novém okně", es: "Abrir ubicación del archivo en una ventana nueva", de: "Dateispeicherort in neuem Fenster öffnen", fr: "Ouvrir l’emplacement du fichier dans une nouvelle fenêtre", tr: "Dosya konumunu yeni pencerede aç", tw: "在新視窗中開啟檔案位置", ko: "새 창에서 파일 위치 열기", uk: "Відкрити розташування файлу в новому вікні", pl: "Otwórz lokalizację pliku w nowym oknie")
}

/// "Copy as path" as Explorer writes it: quoted, one per line.
pub(crate) fn path_text(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join("\r\n")
}

pub(crate) fn open_label() -> &'static str { t!("Открыть", "Open", ar: "فتح", ja: "開く", pt: "Abrir", zh: "打开", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기", uk: "Відкрити", pl: "Otwórz") }

pub(crate) fn copy_path_label() -> &'static str { t!("Копировать как путь", "Copy as path", ar: "نسخ كمسار", pt: "Copiar como caminho", zh: "复制文件地址", es: "Copiar como ruta", de: "Als Pfad kopieren", fr: "Copier en tant que chemin d’accès", tw: "複製為路徑", uk: "Копіювати як шлях", pl: "Kopiuj jako ścieżkę") }

pub(crate) fn properties_label() -> &'static str { t!("Свойства", "Properties", ar: "خصائص", ja: "プロパティ", pt: "Propriedades", zh: "属性", es: "Propiedades", de: "Eigenschaften", fr: "Propriétés", tr: "Özellikler", tw: "內容", uk: "Властивості", pl: "Właściwości") }

pub(crate) fn more_label() -> &'static str { t!("Дополнительные параметры", "Show more options", ar: "إظهار المزيد من الخيارات", pt: "Mostrar mais opções", zh: "显示更多选项", es: "Mostrar más opciones", de: "Weitere Optionen anzeigen", fr: "Afficher plus d’options", tw: "顯示其他選項", uk: "Додаткові параметри", pl: "Pokaż więcej opcji") }

pub(crate) fn cmd_label() -> &'static str { t!("Открыть командную строку здесь", "Open cmd here", ar: "فتح cmd هنا", ja: "ここでコマンド プロンプトを開く", pt: "Abrir cmd aqui", zh: "在此处打开命令提示符", es: "Abrir cmd aquí", de: "Eingabeaufforderung hier öffnen", fr: "Ouvrir l’invite de commandes ici", tr: "cmd'yi burada aç", tw: "在此處開啟命令提示字元", uk: "Відкрити командний рядок тут", pl: "Otwórz tutaj cmd") }

pub(crate) fn open_tab_label() -> &'static str { t!("Открыть в новой вкладке", "Open in new tab", ar: "فتح في علامة تبويب جديدة", ja: "新しいタブで開く", pt: "Abrir em nova guia", zh: "在新标签页中打开", es: "Abrir en nueva pestaña", de: "In neuem Tab öffnen", fr: "Ouvrir dans un nouvel onglet", tr: "Yeni sekmede aç", tw: "在新分頁中開啟", ko: "새 탭에서 열기", uk: "Відкрити в новій вкладці", pl: "Otwórz w nowej karcie") }

pub(crate) const MENU_CALC_SIZE: u32 = 0x901B;

pub(crate) fn calc_size_label() -> &'static str { t!("Вычислить размер", "Calculate size", ar: "حساب الحجم", ja: "サイズを計算", pt: "Calcular tamanho", zh: "计算大小", es: "Calcular tamaño", de: "Größe berechnen", fr: "Calculer la taille", tr: "Boyutu hesapla", tw: "計算大小", ko: "크기 계산", uk: "Обчислити розмір", pl: "Oblicz rozmiar") }

pub(crate) fn calc_all_sizes_label() -> &'static str { t!("Вычислить размеры папок", "Calculate folder sizes", ar: "حساب أحجام المجلدات", ja: "フォルダーのサイズを計算", pt: "Calcular tamanhos das pastas", zh: "计算文件夹大小", es: "Calcular tamaños de carpetas", de: "Ordnergrößen berechnen", fr: "Calculer la taille des dossiers", tr: "Klasör boyutlarını hesapla", tw: "計算資料夾大小", ko: "폴더 크기 계산", uk: "Обчислити розміри тек", pl: "Oblicz rozmiary folderów") }


#[cfg(test)]
mod launch_tests {
    use super::*;
    #[test]
    fn scripts_and_programs_get_their_verbs() {
        assert_eq!(super::super::script_verbs(Path::new(r"C:\a\x.BAT")), (true, true));
        assert_eq!(super::super::script_verbs(Path::new("x.ps1")), (false, true));
        assert_eq!(super::super::script_verbs(Path::new("x.exe")), (true, false));
        assert_eq!(super::super::script_verbs(Path::new("x.txt")), (false, false));
    }
    #[test]
    fn editor_gets_all_files_as_separate_arguments() {
        let paths = [PathBuf::from(r"C:\my project\a b.rs"), PathBuf::from(r"D:\ä & b\test;2.rs")];
        let cmd = code_command(Path::new("Code.exe"), &paths);
        assert!(cmd.get_args().eq(paths.iter().map(|p| p.as_os_str())));
    }
    #[test]
    fn terminal_keeps_special_characters_out_of_its_command_line() {
        let dir = Path::new(r"C:\my project\ä; new-tab & b");
        let cmd = term_command(Path::new("wt.exe"), dir);
        assert_eq!(cmd.get_current_dir(), Some(dir));
        assert!(cmd.get_args().eq(["-d", "."]));
    }
    #[test]
    fn location_target_covers_recent_home_and_search_items() {
        let hit = PathBuf::from(r"D:\Videos\clip 01.mkv");
        let root = Path::new(r"C:\");
        assert_eq!(location_target(root, std::slice::from_ref(&hit), true, false), Some(hit.clone()));
        assert_eq!(location_target(root, std::slice::from_ref(&hit), false, true), Some(hit.clone()));
        assert_eq!(location_target(Path::new(HOME), std::slice::from_ref(&hit), false, false), Some(hit.clone()));
        assert_eq!(location_target(Path::new(r"D:\Videos"), std::slice::from_ref(&hit), false, false), None);
        assert_eq!(location_target(root, &[hit.clone(), hit], true, true), None);
        let args = ["--new-window".to_string(), r#"/select,"D:\Videos\clip 01.mkv""#.to_string()];
        assert_eq!(crate::startup::parse_start_target(args.into_iter()), (PathBuf::from(r"D:\Videos"), Some("clip 01.mkv".into())));
    }
}
