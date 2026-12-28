use super::*;

const EXE: &str = r"C:\Program Files\rs-search\rs.exe";
const SID: &str = "S-1-5-21-1-2-3-1001";

fn sibling(name: &str) -> Option<(String, String)> {
    (name == "rs-search-C").then(|| (EXE.into(), format!("-d C --serve --allow {SID}")))
}

#[test]
fn creates_only_the_selected_drive_with_the_installed_pipe_owner() {
    let mut created = false;
    add_one('X', SID, EXE, sibling, || vec!['D', 'X'], |name, xml, flags| {
        created = true;
        assert_eq!(name, "rs-search-X");
        assert_eq!(flags, TASK_CREATE.0);
        assert!(xml.contains(&format!("<Command>{EXE}</Command><Arguments>-d X --serve --allow {SID}</Arguments>")));
        for setting in ["<BootTrigger/>", "<UserId>S-1-5-18</UserId>", "<RunLevel>HighestAvailable</RunLevel>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>", "<Priority>4</Priority>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>", "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
            "<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>"] {
            assert!(xml.contains(setting), "{setting}");
        }
        Ok(())
    }).unwrap();
    assert!(created);
}

#[test]
fn rejects_untrusted_host_before_registration() {
    let installed = Path::new(EXE);
    assert!(trusted_host(installed, installed, true, |_| true));
    assert!(!trusted_host(installed, installed, false, |_| true));
    assert!(!trusted_host(installed, Path::new(r"C:\Downloads\rs.exe"), true, |_| true));
    for link in [installed, installed.parent().unwrap(), installed.parent().unwrap().parent().unwrap()] {
        assert!(!trusted_host(installed, installed, true, |path| path != link));
    }
}

#[test]
fn only_one_system_exec_action_can_witness_the_pipe_owner() {
    for user in ["S-1-5-18", "SYSTEM", r"NT AUTHORITY\SYSTEM"] {
        assert!(system_action(user, TASK_LOGON_SERVICE_ACCOUNT, 1));
    }
    assert!(!system_action(SID, TASK_LOGON_SERVICE_ACCOUNT, 1));
    assert!(!system_action("SYSTEM", Default::default(), 1));
    assert!(!system_action("SYSTEM", TASK_LOGON_SERVICE_ACCOUNT, 2));
}

#[test]
fn untrusted_arguments_and_stale_drive_hints_never_create_tasks() {
    for (drive, sid) in [('x', SID), ('?', SID), ('X', "S-1-5-18"), ('X', "S-1-5-21-1-2-3-4 --serve"), ('X', "")] {
        assert!(add_one(drive, sid, EXE, |_| panic!(), || panic!(), |_, _, _| panic!()).is_err());
    }
    let other = "S-1-5-21-1-2-3-1002";
    assert!(add_one('X', other, EXE, sibling, || vec!['X'], |_, _, _| panic!()).is_err());
    assert!(add_one('X', SID, EXE, sibling, || vec!['D'], |_, _, _| panic!()).is_err());
    for (exe, args) in [(r"C:\Temp\rs.exe", format!("-d C --serve --allow {SID}")),
        (EXE, format!("-d D --serve --allow {SID}")), (EXE, format!("-d C --serve --allow {SID} --other"))] {
        let bad = |name: &str| (name == "rs-search-C").then(|| (exe.into(), args.clone()));
        assert!(add_one('X', SID, EXE, bad, || vec!['X'], |_, _, _| panic!()).is_err());
    }
}

#[test]
fn registration_race_or_start_failure_is_reported_without_retrying() {
    for error in ["already created", "start failed"] {
        let result = add_one('X', SID, EXE, sibling, || vec!['X'], |_, _, flags| {
            assert_eq!(flags, TASK_CREATE.0);
            Err(error.into())
        });
        assert_eq!(result.unwrap_err(), error);
    }
}
