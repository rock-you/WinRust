use crate::*;

pub(crate) unsafe fn open(h: HWND, reveal: bool) {
    if st(|s| s.run) {
        let Some(line) = st(|s| s.results.get(s.sel).cloned()) else { return };
        return run_selected(h, &line, reveal && GetKeyState(VK_SHIFT as i32) < 0); // Ctrl+Shift+Enter
    }
    let Some(p) = st(|s| if s.rename.is_some() { None } else { s.results.get(s.sel).cloned() }) else { return };
    AllowSetForegroundWindow(u32::MAX); // while we are still in front: what opens may come to the front (#272)
    hide(h);
    if let Some((.., act)) = quick::split(&p) {
        return quick_act(h, act);
    }
    if !reveal && let Some(name) = winrust_common::apps::usage_name(&p, winrust_common::apps::name_of) {
        // an app started from here counts like one started from Start: both rank by it
        std::thread::spawn(move || winrust_common::usage::bump(&name));
    }
    if winrust_common::apps::id_of(&p).is_some() {
        return open_path(p); // no file: nothing to show in a folder, nothing for the recent files
    }
    recent::remember(&p); // history of opened files, shown while the search box is empty
    if reveal {
        winrust_common::reveal(&p);
    } else {
        open_path(p);
    }
}

/// Opens a search result. Without Explorer as the shell its folder verb hung for 30 s and ended in "class not registered"
/// (#255): folders go to rust-explorer, the rest off the UI thread.
pub(crate) fn open_path(p: String) {
    std::thread::spawn(move || launch_row(p));
}

pub(crate) fn launch_row(mut p: String) -> bool {
    use windows_sys::Win32::{System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx}, UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW}};
    if let Some(id) = winrust_common::apps::id_of(&p) {
        if winrust_common::apps::activate(id) { return true; }
        p = winrust_common::apps::program_path(id).unwrap_or(p);
    }
    unsafe {
        if let Some(rx) = winrust_common::file_manager().filter(|_| std::path::Path::new(&p).is_dir())
            && std::process::Command::new(rx).arg(&p).spawn().is_ok()
        {
            return true;
        }
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let file = wide(&p);
        let mut ei: SHELLEXECUTEINFOW = zeroed();
        ei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        ei.fMask = SEE_MASK_NOASYNC; // this thread ends right after
        ei.lpFile = file.as_ptr();
        ei.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&mut ei) != 0
    }
}

/// Run mode: starts the selected row (the typed text unless another row was picked), from the user's folder
/// like the Windows Run box. Only what started goes into the history.
pub(crate) unsafe fn run_selected(h: HWND, line: &str, admin: bool) {
    let (file, args) = command_parts(line);
    if admin && !run::can_admin(&file) { return; }
    AllowSetForegroundWindow(u32::MAX);
    hide(h);
    if start_cmd(file, args, admin, Some(line)) {
        run::remember(line);
    }
}

pub(crate) fn command_parts(line: &str) -> (String, String) {
    run::split_cmd(&run::expand(line), |p| std::path::Path::new(p).exists())
}

/// Only interactive Run supplies a line to try as an app name if the shell cannot find the command.
pub(crate) unsafe fn start_cmd(file: String, args: String, admin: bool, line: Option<&str>) -> bool {
    use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW};
    if !admin && args.is_empty() && winrust_common::open_this_pc(&file) {
        return true;
    }
    let (file, args) = run::control_applet(file, args);
    let file = run::past_alias(&file);
    if !admin && let Some(rx) = winrust_common::replacement_file_manager() {
        use winrust_common::files::{Target, windows_explorer};
        // A bare Explorer command is still available for starting the Windows shell.
        let target = if windows_explorer(&file) && !args.is_empty() { Target::explorer_args(&args) }
            else if args.is_empty() { Target::directory(&file) }
            else { None };
        if let Some(target) = target {
            return target.launch(&rx, false);
        }
    }
    let (verb, file_w, args_w, dir_w) = (wide(if admin { "runas" } else { "open" }), wide(&file), wide(&args), wide(&std::env::var("USERPROFILE").unwrap_or_default()));
    let mut ei: SHELLEXECUTEINFOW = zeroed();
    ei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    ei.fMask = SEE_MASK_FLAG_NO_UI;
    ei.lpVerb = verb.as_ptr();
    ei.lpFile = file_w.as_ptr();
    ei.lpParameters = if args.is_empty() { null() } else { args_w.as_ptr() };
    ei.lpDirectory = dir_w.as_ptr();
    ei.nShow = SW_SHOWNORMAL;
    if ShellExecuteExW(&mut ei) != 0 {
        return true;
    }
    let error = GetLastError();
    if error != ERROR_CANCELLED && admin {
        note(&format!("{file}\n{}", std::io::Error::from_raw_os_error(error as i32)), MB_ICONERROR);
    } else if error != ERROR_CANCELLED {
        if let Some(line) = line.filter(|_| error == ERROR_FILE_NOT_FOUND) {
            let line = line.to_string();
            std::thread::spawn(move || {
                if run::app_row(&line, &winrust_common::apps::catalog()).is_some_and(launch_row) {
                    run::remember(&line);
                } else {
                    not_found(&file);
                }
            });
            return false;
        }
        not_found(&file);
    }
    false
}

pub(crate) fn not_found(file: &str) {
    note(&winrust_common::tf!("Не удалось найти «{}». Проверьте имя и попробуйте ещё раз.", "Windows cannot find '{}'. Make sure you typed the name correctly, and then try again.", ja: "Windows が '{}' を見つけられません。名前が正しいか確認して、もう一度お試しください。", pt: "O Windows não encontrou '{}'. Verifique se digitou o nome corretamente e tente novamente.", zh: "Windows 找不到“{}”。请检查名称拼写是否正确，然后重试。", es: "Windows no encuentra «{}». Asegúrate de que escribiste bien el nombre y vuelve a intentarlo.", de: "Windows kann „{}“ nicht finden. Stellen Sie sicher, dass Sie den Namen richtig eingegeben haben, und versuchen Sie es erneut.", fr: "Windows ne trouve pas « {} ». Vérifiez que le nom est correct, puis réessayez.", tr: "Windows '{}' öğesini bulamıyor. Adı doğru yazdığından emin olup tekrar dene.", tw: "Windows 找不到「{}」。請確定您輸入的名稱正確，然後再試一次。", uk: "Не вдалося знайти «{}». Перевірте ім'я та спробуйте ще раз.", file), MB_ICONERROR);
}

// What the moderator signed: file → SHA-256 of the checked copy (filled by store_catalog, read when installing).
