//! Look for missing per-volume index tasks off the UI thread. No pipe connection or scan.
use crate::common::{DRIVE_FIXED, drive_letters, pipe_name, volume_fs};
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::System::TaskScheduler::{ITaskFolder, ITaskService, TaskScheduler};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, HRESULT, Result};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError},
    Storage::FileSystem::{GetDriveTypeW, GetVolumeNameForVolumeMountPointW, QueryDosDeviceW},
    System::Pipes::WaitNamedPipeW,
};
use winrust_common::search::{Exclude, exclude_file, parse_excludes};
use winrust_common::style::read_or_missing;

/// Balance both S_OK and S_FALSE on this thread. An existing STA is also usable.
pub(crate) fn com() -> Result<impl Drop> {
    struct Apartment(bool, std::marker::PhantomData<*const ()>);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr != RPC_E_CHANGED_MODE {
        hr.ok()?;
    }
    Ok(Apartment(hr.is_ok(), std::marker::PhantomData))
}

/// The caller keeps the COM guard alive until the task interfaces have been released.
pub(crate) fn root() -> Result<ITaskFolder> {
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let v = VARIANT::default();
        service.Connect(&v, &v, &v, &v)?;
        service.GetFolder(&BSTR::from("\\"))
    }
}

fn direct_device(target: &str) -> bool {
    target.strip_prefix(r"\Device\").is_some_and(|name| !name.is_empty() && !name.contains('\\'))
}

fn supported(d: char) -> bool {
    // A SUBST alias also reports DRIVE_FIXED and its host's file system. Reject aliases
    // and redirector paths before doing any volume I/O, then require a real mount point.
    let name = [d as u16, b':' as u16, 0];
    let mut target = [0u16; 512];
    if unsafe { QueryDosDeviceW(name.as_ptr(), target.as_mut_ptr(), target.len() as u32) } == 0 {
        return false;
    }
    let len = target.iter().position(|&c| c == 0).unwrap_or(target.len());
    if !direct_device(&String::from_utf16_lossy(&target[..len])) {
        return false;
    }
    let path = [d as u16, b':' as u16, b'\\' as u16, 0];
    let mut guid = [0u16; 64];
    unsafe {
        GetDriveTypeW(path.as_ptr()) == DRIVE_FIXED
            && GetVolumeNameForVolumeMountPointW(path.as_ptr(), guid.as_mut_ptr(), guid.len() as u32) != 0
            && matches!(volume_fs(d), Ok(Some(_)))
    }
}

fn pipe_status(d: char) -> u32 {
    let name: Vec<_> = pipe_name(d).encode_utf16().chain([0]).collect();
    unsafe {
        if WaitNamedPipeW(name.as_ptr(), 1) != 0 { ERROR_SUCCESS } else { GetLastError() }
    }
}

pub(crate) fn missing() -> Report {
    let Some(rules) = exclude_file().and_then(|p| exclusions(&p)) else { return Report::default() };
    let Ok(_com) = com() else { return Report::default() };
    let Ok(folder) = root() else { return Report::default() };
    let task = |d| unsafe { folder.GetTask(&BSTR::from(format!("rs-search-{d}"))) }.map(|_| ());
    missing_from(drive_letters(), &rules, task, pipe_status, supported)
}

fn exclusions(path: &std::path::Path) -> Option<Vec<Exclude>> {
    // Only an absent file means no exclusions. Never propose registration on a read error.
    read_or_missing(path).ok().map(|s| parse_excludes(&s))
}

#[derive(Default)]
pub(crate) struct Report {
    pub drives: Vec<char>,
    pub needs_install: bool,
}

fn missing_from(drives: Vec<char>, rules: &[Exclude], task: impl Fn(char) -> Result<()>, pipe: impl Fn(char) -> u32, supported: impl Fn(char) -> bool) -> Report {
    // In particular, a normal user can get E_ACCESSDENIED for a registered SYSTEM task.
    // Don't wake mounted disks unless both the task and the service are known absent.
    let mut report = Report::default();
    let mut installed = false;
    for d in drives {
        match task(d) {
            Ok(()) => installed = true,
            Err(e) if e.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND) => {
                if !rules.iter().any(|r| r.hides_drive(d)) && pipe(d) == ERROR_FILE_NOT_FOUND && supported(d) {
                    report.drives.push(d);
                }
            }
            Err(e) if e.code() == windows::Win32::Foundation::E_ACCESSDENIED => installed = true,
            Err(_) => {}
        }
    }
    // With no existing task the elevated helper cannot verify who should have access to the pipe.
    report.needs_install = !installed && !report.drives.is_empty();
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Error;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PATH_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_SEM_TIMEOUT};

    #[test]
    fn unreadable_exclusions_are_not_an_empty_list() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(exclusions(&dir.join("no-such-exclusions.txt")), Some(vec![]));
        assert_eq!(exclusions(dir), None);
    }

    #[test]
    #[ignore = "reads local Task Scheduler and volume state"]
    fn windows_checks_do_not_offer_repairs_for_live_services() {
        let _com = com().unwrap();
        let folder = root().unwrap();
        let offered = missing().drives;
        let mounted = drive_letters();
        // Exercise real absent tasks and pipes without unmounting any volume.
        let free = ('A'..='Z').filter(|d| !mounted.contains(d)).collect();
        let task = |d| unsafe { folder.GetTask(&BSTR::from(format!("rs-search-{d}"))) }.map(|_| ());
        let absent = missing_from(free, &[], task, pipe_status, |_| true).drives;
        assert!(absent.iter().all(|&d| !supported(d) && !offered.contains(&d)));
        let volumes: Vec<_> = mounted.into_iter().filter(|&d| supported(d)).collect();
        let mut active = 0;
        assert!(!volumes.is_empty());
        for &d in &volumes {
            if pipe_status(d) != ERROR_FILE_NOT_FOUND {
                active += 1;
                assert!(!offered.contains(&d));
            }
            if offered.contains(&d) {
                assert!(task(d).is_err_and(|e| e.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND)));
            }
        }
        eprintln!("local volumes: {}, service pipes: {active}, absent pairs: {}, offered: {}", volumes.len(), absent.len(), offered.len());
    }

    #[test]
    fn aliases_and_remote_redirectors_are_not_direct_volumes() {
        assert!(direct_device(r"\Device\HarddiskVolume3"));
        for target in ["", r"\??\C:\Data", r"\Device\Mup\server\share", r"\Device\LanmanRedirector\;Z:\server\share"] {
            assert!(!direct_device(target));
        }
    }

    #[test]
    fn offers_only_the_missing_volume_even_when_other_drives_are_indexed() {
        let rules = parse_excludes("d:\\build\ne:\\");
        let task = |d| match d {
            'A' => Ok(()), // includes a disabled task or one still loading its index
            'B' => Err(Error::from(HRESULT::from_win32(ERROR_ACCESS_DENIED))),
            'C' => Err(Error::from(HRESULT::from_win32(ERROR_PATH_NOT_FOUND))),
            _ => Err(Error::from(HRESULT::from_win32(ERROR_FILE_NOT_FOUND))),
        };
        let pipe = |d| match d {
            'A'..='C' => panic!("registered or inaccessible tasks need no pipe probe"),
            'E' => panic!("excluded drives should not be probed"),
            'F' => ERROR_SUCCESS,
            'G' => ERROR_PIPE_BUSY,
            'H' => ERROR_SEM_TIMEOUT,
            'I' => ERROR_ACCESS_DENIED,
            _ => ERROR_FILE_NOT_FOUND,
        };
        let drives = missing_from(('A'..='J').collect(), &rules, task, pipe, |d| d != 'J');
        assert_eq!(drives.drives, ['D']);
        assert!(!drives.needs_install);
    }

    #[test]
    fn without_an_existing_task_show_installation_guidance_instead_of_requesting_uac() {
        let absent = |_| Err(Error::from(HRESULT::from_win32(ERROR_FILE_NOT_FOUND)));
        let report = missing_from(vec!['C', 'D'], &[], absent, |_| ERROR_FILE_NOT_FOUND, |_| true);
        assert_eq!(report.drives, ['C', 'D']);
        assert!(report.needs_install);
    }
}
