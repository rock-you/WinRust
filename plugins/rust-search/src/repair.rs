//! Add one missing index from the installed search service. Never replace or re-enable a task.
use crate::{coverage, install};
use std::path::Path;
use windows::{
    Win32::System::{
        TaskScheduler::{IExecAction, ITaskFolder, TASK_CREATE, TASK_LOGON_SERVICE_ACCOUNT, TASK_LOGON_TYPE},
        Variant::VARIANT,
    },
    core::{BSTR, HRESULT, Interface},
};
use windows_sys::Win32::{Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_NOT_FOUND}, Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT};

fn error(code: u32) -> String {
    windows::core::Error::from(HRESULT::from_win32(code)).to_string()
}

fn trusted_host(installed: &Path, current: &Path, elevated: bool, plain: impl Fn(&Path) -> bool) -> bool {
    elevated && installed.as_os_str().eq_ignore_ascii_case(current.as_os_str()) && installed.ancestors().all(plain)
}

fn system_action(user: &str, logon: TASK_LOGON_TYPE, count: i32) -> bool {
    count == 1 && logon == TASK_LOGON_SERVICE_ACCOUNT
        && ["S-1-5-18", "SYSTEM", r"NT AUTHORITY\SYSTEM"].iter().any(|u| user.eq_ignore_ascii_case(u))
}

// Read structured properties: text in a task description must not count as a matching action.
fn sibling(folder: &ITaskFolder, name: &str) -> windows::core::Result<Option<(String, String)>> {
    unsafe {
        let definition = folder.GetTask(&BSTR::from(name))?.Definition()?;
        let principal = definition.Principal()?;
        let actions = definition.Actions()?;
        let (mut user, mut logon, mut count) = (BSTR::new(), TASK_LOGON_TYPE::default(), 0);
        principal.UserId(&mut user)?;
        principal.LogonType(&mut logon)?;
        actions.Count(&mut count)?;
        if !system_action(&user.to_string(), logon, count) {
            return Ok(None);
        }
        let action: IExecAction = actions.get_Item(1)?.cast()?;
        let (mut path, mut args) = (BSTR::new(), BSTR::new());
        action.Path(&mut path)?;
        action.Arguments(&mut args)?;
        Ok(Some((path.to_string(), args.to_string())))
    }
}

fn task_xml(exe: &str, drive: char, sid: &str) -> String {
    let path = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    // Same boot trigger, battery policy and retries as install::task_script.
    format!(concat!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">"#,
        "<Triggers><BootTrigger/></Triggers>",
        r#"<Principals><Principal id="Author"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>"#,
        "<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
        "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
        "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority>",
        "<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure></Settings>",
        r#"<Actions Context="Author"><Exec><Command>{}</Command><Arguments>-d {} --serve --allow {}</Arguments></Exec></Actions></Task>"#,
    ), path, drive, sid)
}

fn add_one(drive: char, sid: &str, exe: &str, lookup: impl Fn(&str) -> Option<(String, String)>,
    missing: impl FnOnce() -> Vec<char>, create: impl FnOnce(&str, &str, i32) -> Result<(), String>) -> Result<(), String> {
    // Local/domain and Microsoft Entra users, not a service or well-known group.
    let account = sid.strip_prefix("S-1-5-21-").or_else(|| sid.strip_prefix("S-1-12-1-"));
    if !drive.is_ascii_uppercase() || !winrust_common::reg::valid_sid(sid)
        || !account.is_some_and(|a| a.split('-').count() == 4 && a.split('-').all(|n| n.parse::<u32>().is_ok())) {
        return Err(error(ERROR_INVALID_PARAMETER));
    }
    // A different administrator may have answered UAC. Only grant the original installer's pipe access.
    if !('A'..='Z').any(|d| d != drive && lookup(&format!("{}-{d}", install::TASK))
        .is_some_and(|(path, args)| path.eq_ignore_ascii_case(exe) && args == format!("-d {d} --serve --allow {sid}"))) {
        return Err(error(ERROR_ACCESS_DENIED));
    }
    if !missing().contains(&drive) {
        return Err(error(ERROR_NOT_FOUND));
    }
    create(&format!("{}-{drive}", install::TASK), &task_xml(exe, drive, sid), TASK_CREATE.0)
}

pub(crate) fn add(drive: char, sid: &str) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;

    let installed = install::install_dir().join("rs.exe");
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    if !trusted_host(&installed, &current, winrust_common::proc::elevated(), |p| {
        p.symlink_metadata().is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    }) {
        return Err(error(ERROR_ACCESS_DENIED));
    }
    let exe = installed.to_str().ok_or_else(|| error(ERROR_INVALID_PARAMETER))?;
    let _com = coverage::com().map_err(|e| e.to_string())?;
    let folder = coverage::root().map_err(|e| e.to_string())?;
    add_one(drive, sid, exe, |name| sibling(&folder, name).ok().flatten(), || coverage::missing().drives, |name, xml, flags| {
        let v = VARIANT::default();
        unsafe {
            let task = folder.RegisterTask(&BSTR::from(name), &BSTR::from(xml), flags, &v, &v, TASK_LOGON_SERVICE_ACCOUNT, &v)
                .map_err(|e| e.to_string())?;
            // On a start error leave the boot task intact: deleting by name could remove a concurrent replacement.
            task.Run(&v).map(|_| ()).map_err(|e| e.to_string())
        }
    })
}

#[cfg(test)]
mod tests;
