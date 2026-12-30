//! Elevation asked for from the bar. The bar runs elevated, so its own `runas` shows no UAC prompt, and a program planted
//! behind a user-writable shortcut would get admin rights silently. A copy of the bar with the desktop user's token asks
//! instead: Windows then always shows the prompt.

use super::*;

const FLAG: &str = "--runas";

/// Runs `file` with its command line `args` as administrator, after the UAC prompt.
pub(crate) unsafe fn runas(file: &str, args: &str) {
    AllowSetForegroundWindow(u32::MAX); // else the prompt only flashes behind other windows
    // no fallback to the bar's own `runas`: nothing starting is better than starting without a prompt
    if let Ok(me) = std::env::current_exe() {
        winrust_common::launch::executable_cmdline(&me, &command_line(file, args));
    }
}

fn command_line(file: &str, args: &str) -> String {
    use winrust_common::launch::quoted_arg;
    format!("{FLAG} {} {}", quoted_arg(file), quoted_arg(args))
}

fn parse(mut argv: impl Iterator<Item = std::ffi::OsString>) -> Option<(String, String)> {
    if argv.next()? != FLAG { return None; }
    let file = argv.next()?.into_string().ok()?;
    Some((file, argv.next().unwrap_or_default().into_string().ok()?))
}

/// The copy's side (`topbar --runas <file> <args>`): false when this process was not started for it.
pub(crate) fn run_child() -> bool {
    let Some((file, args)) = parse(std::env::args_os().skip(1)) else { return false };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if file.starts_with("shell:") {
            // a Store app has no file to run: its shell item's own verb
            fly::Launcher::invoke_packaged(&file);
        } else {
            let (file, args) = (wide(&file), wide(&args));
            ShellExecuteW(null_mut(), wide("runas").as_ptr(), file.as_ptr(), args.as_ptr(), null(), SW_SHOWNORMAL);
        }
    }
    true
}

#[test]
fn the_copy_reads_back_what_the_bar_asked_for() {
    // the same quoting rules as std's parser: spaces, quotes and trailing backslashes survive
    let argv = |v: &[&str]| parse(v.iter().map(std::ffi::OsString::from));
    assert_eq!(argv(&["--runas", r"C:\a b\x.exe", "-w new"]), Some((r"C:\a b\x.exe".into(), "-w new".into())));
    assert_eq!(argv(&["--runas", "x.exe"]), Some(("x.exe".into(), String::new())));
    assert_eq!(argv(&["--shot", "x.exe"]), None);
    assert_eq!(command_line("x.exe", r#"-p "a b""#), r#"--runas "x.exe" "-p \"a b\"""#);
}
