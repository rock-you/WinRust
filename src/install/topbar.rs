//! topbar: the bottom bar instead of the taskbar, plus reshell hotkeys and the PowerShell profile block.
use crate::*;

pub(crate) fn bar_dir() -> PathBuf {
    program_files().join("topbar")
}

pub(crate) fn user_local_appdata() -> Option<PathBuf> {
    winrust_common::launch::user_profile().map(|p| p.join(r"AppData\Local"))
}

pub(crate) fn user_roaming_appdata() -> Option<PathBuf> {
    winrust_common::launch::user_profile().map(|p| p.join(r"AppData\Roaming"))
}

/// The bar's theme backups that are still there: it could not be started as the user, or did not finish. Done with the
/// user's own rights (a registry or folder link of theirs then leads nowhere they could not write anyway). With another
/// account's UAC, `HKCU` here is aimed at the signed-in user (WINRUST_SID). A failed write keeps the backup.
/// The backup names, the "none" value and the notice match `plugins/topbar/src/system_theme.rs`: keep them in step.
fn restore_theme_left_behind() {
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    let Some(roaming) = user_roaming_appdata() else { return };
    let restored = winrust_common::launch::as_user(|| {
        let mut restored = false;
        for (file, name) in [("topbar-system-theme.txt", "SystemUsesLightTheme"), ("topbar-apps-theme.txt", "AppsUseLightTheme")] {
            let file = roaming.join(file);
            let Ok(text) = fs::read_to_string(&file) else { continue };
            let done = match text.trim() {
                "none" => i18n::reg::delete_value(KEY, name),
                v => v.parse().is_ok_and(|v| i18n::reg::set_dword(KEY, name, v)),
            };
            if done {
                let _ = fs::remove_file(file);
                restored = true;
            }
        }
        restored
    });
    if restored == Some(true) {
        theme_changed();
    }
}

/// Tells running programs and the taskbar to read the light/dark switches again.
fn theme_changed() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
    let what: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
    // SAFETY: `what` is NUL-terminated and outlives the call; no result is asked for
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, what.as_ptr() as isize, SMTO_ABORTIFHUNG, 200, std::ptr::null_mut());
    }
}

pub(crate) const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

// topbar.cfg next to topbar.exe (the bar re-reads it every few seconds). Missing file = OneDrive hidden.
pub(crate) fn cfg_path() -> PathBuf {
    bar_dir().join("topbar.cfg")
}

pub(crate) fn od_hidden() -> bool {
    fs::read_to_string(cfg_path()).map_or(true, |c| !c.contains("hide_onedrive=0"))
}

pub(crate) fn set_od_hidden(v: bool) -> Result<(), String> {
    fs::create_dir_all(bar_dir()).and_then(|_| fs::write(cfg_path(), format!("hide_onedrive={}\n", v as u8))).map_err(|e| e.to_string())
}

// Optional reversible HKLM policy to disable Windows Feeds (Win10 19041..21999) or Widgets (Win11 22000+).
// Recorded in topbar's change journal so uninstall deletes the policy value if it was absent beforehand.
const FEEDS_PREF_KEY: &str = r"HKLM\SOFTWARE\plugin-launcher";
const HIDE_FEEDS: &str = "HideFeedsWidgets";

pub(crate) fn topbar_journal() -> Result<Journal, String> {
    Journal::open("topbar", Vec::new)
}

/// The Run-key fallback values go through the bar's journal like every other write: whatever was there
/// before (ours from an earlier install, or another program's) is recorded, and uninstall puts it back.
fn run_del(j: &Option<Journal>, name: &str) {
    if let Some(j) = j {
        soft(&format!("run {name}"), j.del_reg(RUN_KEY, name));
    } else {
        let _ = reg_del_val(RUN_KEY, name);
    }
}

fn run_set(j: &Option<Journal>, name: &str, data: &str) -> Result<(), String> {
    if let Some(j) = j {
        j.set_reg(RUN_KEY, name, "REG_SZ", data)
    } else {
        reg_add_str(RUN_KEY, name, data)
    }
}

pub(crate) fn feeds_hidden() -> bool {
    i18n::reg::get_dword(FEEDS_PREF_KEY, HIDE_FEEDS) == Some(1)
}

fn apply_feeds_policy(j: &Journal) -> Result<(), String> {
    if let Some((key, name)) = i18n::shell_block::feeds_policy_for_build(i18n::windows_build()) {
        j.set_reg(key, name, "REG_DWORD", "0")?;
    }
    Ok(())
}

// PowerShell profile block (profile.ps1 next to this file: zoxide, grep->rg, ll->eza, cat->bat) that lives exactly as long as topbar is installed.
// Written to Windows PowerShell 5.1 and, if installed, pwsh 7 (each has its own $PROFILE).
// The profile is the signed-in user's (session.rs), also when UAC was answered with another administrator.
// $o = the profile as it is, $t = without our block, $c = the encoding to write it back with. PowerShell 5.1's Get-Content takes
// UTF-8 without a BOM for ANSI, so the file is read through .NET: UTF-8 or a BOM; anything else byte for byte as Latin-1.
pub(crate) fn ps_strip() -> String {
    format!(r"$ErrorActionPreference='Stop'; {} $c=New-Object Text.UTF8Encoding($true,$true); $o=''; if(Test-Path -LiteralPath $p){{try{{$r=New-Object IO.StreamReader($p,$c,$true); try{{$o=$r.ReadToEnd(); $c=$r.CurrentEncoding}}finally{{$r.Close()}}}}catch{{$c=[Text.Encoding]::GetEncoding(28591); $o=[IO.File]::ReadAllText($p,$c)}}}}; $t=[regex]::Replace($o,'(?s)# >>> topbar >>>.*?# <<< topbar <<<\r?\n?','');", profile_path())
}
pub(crate) const PS_BLOCK: &str = include_str!("profile.ps1");
pub(crate) const SHELLS: [&str; 2] = ["powershell", "pwsh"];

// Where scripts are not allowed (the Windows default is Restricted) a profile only prints an error in every new window, so
// there the block is not written and an earlier one is taken out. Process scope is ours, not the user's: skipped.
pub(crate) fn profile_install() -> Result<(), String> {
    let add = "New-Item -Force -ItemType Directory (Split-Path $p) | Out-Null; [IO.File]::WriteAllText($p, $t.TrimEnd() + [Environment]::NewLine + $b + [Environment]::NewLine, $c)";
    let remove = "if($t.Trim()){[IO.File]::WriteAllText($p, $t, $c)}else{Remove-Item -LiteralPath $p}";
    shells_run(&format!("{}$b=@'\n{PS_BLOCK}'@; $e=Get-ExecutionPolicy -List | Where-Object {{$_.Scope -ne 'Process' -and $_.ExecutionPolicy -ne 'Undefined'}} | Select-Object -First 1; if([string]$e.ExecutionPolicy -match '^(RemoteSigned|Unrestricted|Bypass)$'){{{add}}}elseif($o.Contains('# >>> topbar >>>')){{{remove}}}", ps_strip()))
}

pub(crate) fn profile_uninstall() -> Result<(), String> {
    // a profile without our block is left as it is; one with nothing but the block is deleted
    shells_run(&format!("{} if($t -ne $o){{if($t.Trim()){{[IO.File]::WriteAllText($p, $t, $c)}}else{{Remove-Item -LiteralPath $p}}}}", ps_strip()))
}

/// Runs `script` in every shell. Only the first (always present) can fail the call: a missing pwsh is not an error.
pub(crate) fn shells_run(script: &str) -> Result<(), String> {
    let r = run(&winrust_common::launch::system_program(SHELLS[0]), &["-NoProfile", "-Command", script]);
    let _ = run(&winrust_common::launch::system_program(SHELLS[1]), &["-NoProfile", "-Command", script]);
    r
}

pub(crate) fn bar_install() -> Result<(), String> {
    with_payload(&["topbar.exe", "rust-capture.exe", "rs-du.exe", "reshell.exe", "oxid-settings.exe"], |d| {
        fs::create_dir_all(bar_dir()).map_err(|e| e.to_string())?;
        let _ = run("taskkill", &["/f", "/im", "oxid-settings.exe"]);
        put(&d.join("oxid-settings.exe"), &bar_dir().join("oxid-settings.exe"))?;
        let dst = bar_dir().join("topbar.exe");
        let _ = run("taskkill", &["/f", "/im", "topbar.exe"]);
        let _ = run("taskkill", &["/f", "/im", "rust-capture.exe"]);
        put(&d.join("topbar.exe"), &dst)?;
        put(&d.join("rust-capture.exe"), &bar_dir().join("rust-capture.exe"))?;
        fs::create_dir_all(tm_dir()).map_err(|e| e.to_string())?;
        put(&d.join("rs-du.exe"), &tm_dir().join("rs-du.exe"))?; // topbar menu "Чистильщик диска"
        let rsh = bar_dir().join("reshell.exe"); // Win+1/2/3 desktop hotkeys, no args = hotkeys
        let _ = run("taskkill", &["/f", "/im", "reshell.exe"]);
        put(&d.join("reshell.exe"), &rsh)?;
        let j = topbar_journal().ok(); // the Run-key fallback goes through the journal too: whatever was there is put back on uninstall
        if logon_task("reshell", &rsh) {
            run_del(&j, "reshell");
        } else {
            run_set(&j, "reshell", &format!("\"{}\"", rsh.display()))?; // fallback
        }
        let _ = winrust_common::launch::program(&rsh.to_string_lossy());
        run(dst.to_str().unwrap(), &["--restore"])?; // clean state in case a killed instance left the taskbar hidden
        // The bar runs elevated (a task with the highest run level starts it at logon without a UAC prompt): that lets it close
        // elevated windows and click elevated apps' tray icons. It starts everything else through explorer, i.e. unelevated.
        // Fallback when the task cannot be made: the plain Run key and a normal-rights bar.
        if user_task("topbar", &dst, "", true, crate::task::When::Logon).is_ok() && crate::task::run("topbar").is_ok() {
            run_del(&j, "topbar");
        } else {
            WARN.lock().unwrap().push(t!("задача topbar не создана: запуск через Run, без прав администратора", "topbar task was not created: it starts via Run, without administrator rights", ar: "لم تُنشأ مهمة topbar: فهي تبدأ عبر Run، دون صلاحيات المسؤول", ja: "topbar タスクを作成できませんでした: 管理者権限なしで Run 経由で起動します", pt: "a tarefa topbar não foi criada: ela inicia pelo Run, sem direitos de administrador", zh: "topbar 计划任务未创建：它将通过 Run 启动，没有管理员权限", es: "no se creó la tarea topbar: se inicia mediante Run, sin permisos de administrador", de: "Aufgabe topbar wurde nicht erstellt: Start über Run, ohne Administratorrechte", fr: "la tâche topbar n’a pas été créée : elle démarre via Run, sans droits d’administrateur", tr: "topbar görevi oluşturulamadı: yönetici izni olmadan Çalıştır üzerinden başlayacak", tw: "未建立 topbar 排程工作：它將透過 Run 機碼啟動，且不具系統管理員權限", uk: "завдання topbar не створено: запуск через Run, без прав адміністратора", pl: "nie utworzono zadania topbar: uruchamia się przez Run, bez uprawnień administratora").into());
            run_set(&j, "topbar", &format!("\"{}\"", dst.display()))?;
            let _ = winrust_common::launch::program(&dst.to_string_lossy()); // normal user token, like rs-launcher
        }
        if feeds_hidden() {
            if let Ok(j) = topbar_journal() {
                soft("feeds-policy", apply_feeds_policy(&j));
            }
        }
        soft(t!("профиль PowerShell не записан", "PowerShell profile was not written", ar: "لم يُكتب ملف تعريف PowerShell", ja: "PowerShell プロファイルを書き込めませんでした", pt: "o perfil do PowerShell não foi gravado", zh: "PowerShell 配置文件未写入", es: "no se escribió el perfil de PowerShell", de: "Das PowerShell-Profil wurde nicht geschrieben", fr: "le profil PowerShell n’a pas été écrit", tr: "PowerShell profili yazılamadı", tw: "未寫入 PowerShell 設定檔", uk: "профіль PowerShell не записано", pl: "nie zapisano profilu PowerShell"), profile_install()); // a shell nicety, must not fail the bar install
        wer_dumps(&["topbar.exe", "rust-capture.exe", "rs-du.exe", "reshell.exe"])?;
        Ok(())
    })
}

/// The task manager's Speed page can block the Windows Start menu and widgets (boost/shell.rs), but only while the bar stands in
/// for them: without the bar there would be no Start menu at all. Only our own value goes, not another program's debugger.
fn unblock_start() {
    for exe in i18n::shell_block::SHELL_EXES {
        let key = i18n::shell_block::ifeo_key(exe);
        if i18n::reg::get_text(&key, "Debugger").is_some_and(|d| i18n::shell_block::is_noop_debugger(&d)) {
            soft(exe, reg_del_val(&key, "Debugger"));
        }
    }
}

pub(crate) fn bar_uninstall() -> Result<(), String> {
    if rx_installed() {
        return Err(t!(
            "сначала удалите замену Проводника (rust-explorer): без topbar и Explorer в системе не останется панели",
            "uninstall the Explorer replacement (rust-explorer) first: without topbar and Explorer there will be no bar",
            ar: "أزل بديل مستكشف الملفات (rust-explorer) أولًا: بدون topbar وExplorer لن يبقى أي شريط",
            ja: "先にエクスプローラーの置き換え (rust-explorer) をアンインストールしてください: topbar と Explorer の両方がないとバーがなくなります",
            pt: "desinstale primeiro a substituição do Explorer (rust-explorer): sem topbar e Explorer não haverá barra",
            zh: "请先卸载资源管理器替换组件（rust-explorer）：没有 topbar 和 Explorer 将没有任务栏",
            es: "desinstala primero el reemplazo del Explorador (rust-explorer): sin topbar ni Explorer no quedará ninguna barra",
            de: "deinstallieren Sie zuerst den Explorer-Ersatz (rust-explorer): ohne topbar und Explorer gibt es keine Leiste",
            fr: "désinstallez d’abord le remplacement de l’Explorateur (rust-explorer) : sans topbar ni Explorateur, il n’y aura plus de barre",
            tr: "önce Explorer değişimini (rust-explorer) kaldırın: topbar ve Explorer olmadan çubuk kalmaz",
            tw: "請先解除安裝檔案總管取代元件（rust-explorer）：沒有 topbar 與 Explorer 將沒有工作列",
            uk: "спочатку видаліть заміну Провідника (rust-explorer): без topbar і Explorer у системі не лишиться панелі",
            pl: "najpierw odinstaluj zamiennik Eksploratora (rust-explorer): bez topbar i Eksploratora w systemie nie będzie paska"
        ).into());
    }
    let journal = topbar_journal().ok();
    let feeds_restored = match journal.as_ref() {
        Some(j) => {
            let gr = j.give_back();
            let ok = gr.is_ok();
            soft("feeds-policy", gr);
            ok
        }
        None => true,
    };
    wer_dumps_clear(&["topbar.exe", "rust-capture.exe", "rs-du.exe", "reshell.exe"]);
    unblock_start();
    soft("run topbar", reg_del_val(RUN_KEY, "topbar"));
    soft("task topbar", crate::task::stop("topbar").and_then(|()| crate::task::delete("topbar")));
    soft("run reshell", reg_del_val(RUN_KEY, "reshell"));
    soft("task reshell", crate::task::stop("reshell").and_then(|()| crate::task::delete("reshell")));
    let _ = run("taskkill", &["/f", "/im", "reshell.exe"]);
    let _ = run("taskkill", &["/f", "/im", "rust-capture.exe"]);
    let _ = run("taskkill", &["/f", "/im", "topbar.exe"]);
    winrust_common::calm::wake_all(); // the bar was the one to wake the programs it had slowed
    // give Windows back the light/dark setting the Caelestia style changed
    let bar = bar_dir().join("topbar.exe");
    // runs with the signed-in user's token (their HKCU and %LOCALAPPDATA%), never as the account that answered UAC
    if bar.is_file() && winrust_common::launch::session_user_args(&bar, &["--caelestia-restore"]) {
        // wait for it: it deletes each backup when done, and tool_remove below kills every topbar.exe
        if let Some(roaming) = user_roaming_appdata() {
            let backups = ["topbar-system-theme.txt", "topbar-apps-theme.txt"].map(|n| roaming.join(n));
            for _ in 0..150 {
                if !backups.iter().any(|b| b.exists()) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
    restore_theme_left_behind();
    let _ = run("taskkill", &["/f", "/im", "oxid-settings.exe"]);
    soft("PowerShell profile", profile_uninstall());
    // Hook settings must not keep pointing to an exe that is about to go. Runs as the session user (their settings.json).
    let exe = bar_dir().join("topbar.exe");
    if exe.is_file() {
        let _ = winrust_common::launch::session_user_args_wait(&exe, &["--claude-hooks", "off"], std::time::Duration::from_secs(5));
    }
    let exe = bar_dir().join("topbar.exe"); // a killed bar cannot restore the taskbar itself
    let r = if exe.is_file() { run(exe.to_str().unwrap(), &["--restore"]) } else { Ok(()) };
    if !rx_dir().join("rust-explorer.exe").is_file() {
        winrust_common::settings::ensure_explorer_shell(); // with rust-explorer still there, rs-shell keeps the session
    }
    let r = r.and_then(|()| tool_remove("topbar")); // a failed restore keeps the exe, so the uninstall can be repeated
    if let Some(ref j) = journal {
        j.finish_if(feeds_restored && r.is_ok() && !bar_dir().join("topbar.exe").is_file());
    }
    cleaner_release(tm_dir().join("rtaskmgr-win32.exe").is_file());
    r
}
