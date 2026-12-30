use super::*;
use winrust_common::assoc::{PV_APP, PV_EXTS, PV_PROG};

pub(crate) fn st_install() -> Result<(), String> {
    let r = tool_install("rust-settings.exe", &st_dir(), Some("WinRust Settings")).and_then(|_| tool_install("rs-wallpaper.exe", &st_dir(), None));
    // the update ended a playing video wallpaper: start it again (it exits at once when none is chosen)
    let player = st_dir().join("rs-wallpaper.exe");
    if player.is_file() {
        let _ = winrust_common::launch::executable_args(&player, &[]);
    }
    // replacing the exe ended the night-light helper (same exe), and the filter then went away for good at the next game or
    // sleep. Only while it is on: a helper started with the filter off puts neutral colours over a calibrated screen.
    let exe = st_dir().join("rust-settings.exe");
    if exe.is_file() && reg_dword(r"HKCU\Software\WinRust\NightLight", "Kelvin").is_some_and(|k| k > 0) {
        let _ = winrust_common::launch::executable_args(&exe, &["--nightlight"]);
    }
    r
}

pub(crate) fn st_uninstall() -> Result<(), String> {
    soft("Windows Terminal", i18n::terminal::disable().map_err(|e| e.to_string()));
    soft("WinRustWallpaper", reg_del_val(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "WinRustWallpaper"));
    let removed = tool_remove("rust-settings"); // also ends the night-light helper (same exe)
    // what the night-light switch left for the user: its autostart value and its setting
    soft("WinRustNightLight", reg_del_val(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "WinRustNightLight"));
    soft("NightLight", reg_del_tree(r"HKCU\Software\WinRust\NightLight"));
    i18n::adaptive_brightness::restore();
    i18n::ipv4_backup::restore();
    // right-click menu entries turned off in Settings (data "WinRust") come back; the user's own blocks stay
    let blocked = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked";
    for (id, ty, data) in i18n::reg::values(blocked) {
        if id.starts_with('{') && i18n::reg::text(ty, &data).as_deref() == Some("WinRust") {
            soft(&id, reg_del_val(blocked, &id));
        }
    }
    removed
}

pub(crate) fn ks_install() -> Result<(), String> {
    tool_install("rust-shortcuts.exe", &ks_dir(), Some("WinRust Shortcuts"))
}

pub(crate) fn ks_uninstall() -> Result<(), String> {
    tool_remove("rust-shortcuts")
}

/// rust-explorer as a plain file manager next to the Windows taskbar (#196): nothing replaced, no topbar needed.
/// The copy has its own name: installing or removing it must not end the rust-explorer that is the shell.
pub(crate) fn files_dir() -> PathBuf {
    program_files().join("winrust-files")
}

pub(crate) const FILES_EXE: &str = "rs-files.exe";

pub(crate) fn files_install() -> Result<(), String> {
    with_payload(&["rust-explorer.exe"], |d| {
        let dst = files_dir().join(FILES_EXE);
        i18n::proc::kill_exe(&dst);
        fs::create_dir_all(files_dir()).map_err(|e| e.to_string())?;
        put(&d.join("rust-explorer.exe"), &dst)?;
        soft("WinRust Explorer", shortcut(&start_lnk("WinRust Explorer"), &dst, ""));
        Ok(())
    })
}

pub(crate) fn files_uninstall() -> Result<(), String> {
    tool_remove("rust-explorer-app")
}

/// Also moves an old install out of the real WizTree's folder: the shortcut then points at the new place.
pub(crate) fn wz_install() -> Result<(), String> {
    tool_install("wiztree.exe", &wz_dir(), Some("WinRust Disk"))?;
    soft("wiztree", wz_drop_old());
    Ok(())
}

pub(crate) fn wz_uninstall() -> Result<(), String> {
    match (tool_remove("wiztree"), wz_drop_old()) {
        (Ok(()), r) | (r, Ok(())) => r,
        (Err(a), Err(b)) => Err(format!("{a}; {b}")),
    }
}

/// "Open with" entry and a Default apps entry; the default itself stays the user's choice (Windows does not allow setting it from code).
pub(crate) fn pv_install() -> Result<(), String> {
    tool_install("photoview.exe", &pv_dir(), Some("Photo viewer"))?;
    // Keep the import in the protected staging directory. A pre-existing register.reg can belong to someone else.
    with_payload(&[], |dir| {
        let f = dir.join("register.reg");
        fs::write(&f, pv_registration()).map_err(|e| format!("{}: {e}", f.display()))?;
        run("reg", &["import", &f.display().to_string()])
    })?;
    super::assoc::notify_assoc_changed();
    Ok(())
}

pub(super) fn pv_registration() -> String {
    super::assoc::pv_registration_for(&pv_dir().join("photoview.exe").display().to_string())
}

pub(crate) fn pv_uninstall() -> Result<(), String> {
    let mut errs = Vec::new();
    for e in PV_EXTS {
        if let Err(err) = reg_del_val(&format!(r"HKLM\SOFTWARE\Classes\.{e}\OpenWithProgids"), PV_PROG) {
            errs.push(err);
        }
    }
    for res in [
        reg_del_val(r"HKLM\SOFTWARE\RegisteredApplications", PV_APP),
        reg_del_tree(&format!(r"HKLM\SOFTWARE\Classes\{PV_PROG}")),
        reg_del_tree(r"HKLM\SOFTWARE\Classes\Applications\photoview.exe"),
        reg_del_tree(r"HKLM\SOFTWARE\WinRust\PhotoView"),
    ] {
        if let Err(err) = res {
            errs.push(err);
        }
    }
    // Revert any HKCU user-level associations created via PhotoView's `A` toggle
    let bak = winrust_common::config::data_dir().join("photoview-assoc-bak.json");
    if let Ok(raw) = fs::read_to_string(&bak) {
        for line in raw.lines() {
            if let Some((ext, prev)) = line.split_once('=') {
                let key = format!(r"HKCU\Software\Classes\.{ext}");
                if prev.is_empty() {
                    if !winrust_common::reg::delete_value(&key, "") {
                        soft("photoview default", Err(format!("{key}: could not reset the default")));
                    }
                } else if !winrust_common::reg::set_text(&key, "", prev) {
                    soft("photoview default", Err(format!("{key}: could not restore {prev}")));
                }
            }
        }
        let _ = winrust_common::reg::delete_tree(r"HKCU\Software\Classes\WinRust.PhotoView");
        let _ = fs::remove_file(&bak);
    }
    super::assoc::notify_assoc_changed();
    if !errs.is_empty() {
        return Err(errs.join("; "));
    }
    tool_remove("photoview")
}

/// Installing = applying: debloat.exe --apply writes an undo file first, uninstalling plays it back.
pub(crate) fn db_install() -> Result<(), String> {
    tool_install("debloat.exe", &db_dir(), None)?;
    out(&db_dir().join("debloat.exe").display().to_string(), &["--apply"]).map(|_| ())
}

pub(crate) fn db_uninstall() -> Result<(), String> {
    let exe = db_dir().join("debloat.exe");
    if exe.is_file() {
        out(&exe.display().to_string(), &["--undo"])?; // on failure the exe and the undo file stay, so it can be repeated
    }
    tool_remove("debloat")
}

/// Installing = removing: purge.exe --apply deletes the bundled apps and telemetry tasks FOR GOOD. Uninstalling only deletes
/// purge.exe itself; there is nothing to put back. OneDrive, Edge and the apps in everyday use are not part of it (`purge.exe --apply --onedrive --edge --all`).
pub(crate) fn pu_install() -> Result<(), String> {
    let update = pu_dir().join("purge.exe").is_file();
    tool_install("purge.exe", &pu_dir(), None)?;
    // an update only replaces the exe: removing apps again would take the ones the person has reinstalled since
    if !update {
        // Windows refuses some apps on some builds (#296). What is gone is gone: a rollback would only take purge.exe away
        soft("purge", out(&pu_dir().join("purge.exe").display().to_string(), &["--apply"]).map(|_| ()));
    }
    Ok(())
}

pub(crate) fn pu_uninstall() -> Result<(), String> {
    tool_remove("purge")
}
