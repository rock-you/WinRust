//! Switching a startup entry on or off, in the background. What belongs to all users (HKLM, scheduled tasks, services) takes
//! administrator rights: Windows then asks for them, and an elevated copy of this program makes that one change.
use super::{Item, list, set_enabled};
use crate::sys;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering::SeqCst},
};

/// `--startup-set on|off <key>`: what the elevated copy is started with.
pub const FLAG: &str = "--startup-set";
/// ERROR_CANCELLED: the UAC prompt was answered with "No".
pub const DECLINED: u32 = 1223;
const ACCESS_DENIED: u32 = 5;

pub struct Switched {
    pub name: String,
    pub on: bool,
    pub result: Result<(), u32>,
}

static BUSY: AtomicBool = AtomicBool::new(false);
static DONE: Mutex<Vec<Switched>> = Mutex::new(vec![]);

pub fn take_done() -> Vec<Switched> {
    std::mem::take(&mut *DONE.lock().unwrap())
}

/// Makes the change on a thread of its own (a UAC prompt can stay open for minutes), then calls `done`. One at a time:
/// asked again meanwhile, nothing happens. `owner`: the window the prompt belongs to.
pub fn switch(it: Item, on: bool, owner: usize, done: impl FnOnce() + Send + 'static) {
    if BUSY.swap(true, SeqCst) {
        return;
    }
    let started = std::thread::Builder::new().spawn(move || {
        let result = set_enabled(&it, on).or_else(|e| {
            if asks(&it, e, sys::is_admin()) { elevated(&it, on, owner) } else { Err(e) }
        });
        DONE.lock().unwrap().push(Switched { name: it.name, on, result });
        BUSY.store(false, SeqCst);
        done();
    });
    if started.is_err() {
        BUSY.store(false, SeqCst);
    }
}

/// Only a missing right is worth a prompt, and only while this process does not have it already.
fn asks(it: &Item, error: u32, admin: bool) -> bool {
    error == ACCESS_DENIED && it.needs_admin() && !admin
}

fn elevated(it: &Item, on: bool, owner: usize) -> Result<(), u32> {
    let args = [FLAG, if on { "on" } else { "off" }, &it.key()].map(winrust_common::launch::quoted_arg).join(" ");
    match sys::run_as_admin(owner, &args)? {
        0 => Ok(()),
        e => Err(e),
    }
}

/// The elevated copy: 0 or a Win32 error as its exit code. Its arguments come from a process without rights, so only an
/// entry the Startup page itself lists is touched, never a task or a service of Windows.
pub fn run_cli(args: &[String]) -> u32 {
    let [on, key] = args else { return 87 }; // ERROR_INVALID_PARAMETER
    let on = match on.as_str() {
        "on" => true,
        "off" => false,
        _ => return 87,
    };
    match list().into_iter().find(|i| i.needs_admin() && i.key() == *key) {
        Some(it) => set_enabled(&it, on).err().unwrap_or(0),
        None => 2, // ERROR_FILE_NOT_FOUND
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startup::{APP, SERVICE, TASK};

    fn item(source: usize) -> Item {
        Item { name: "x".into(), command: String::new(), source, enabled: true }
    }

    #[test]
    fn asks_only_for_a_missing_right() {
        for machine in [1, 2, 4, TASK, SERVICE] {
            assert!(asks(&item(machine), ACCESS_DENIED, false), "{machine}");
            assert!(!asks(&item(machine), ACCESS_DENIED, true), "an administrator gains nothing from a prompt");
            assert!(!asks(&item(machine), 2, false), "nor does another error");
        }
        for own in [0, 3, APP] {
            assert!(!asks(&item(own), ACCESS_DENIED, false), "{own}: the user's own entry");
        }
    }

    #[test]
    fn the_elevated_copy_refuses_what_the_page_does_not_list() {
        let run = |a: &[&str]| run_cli(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!((run(&[]), run(&["off"]), run(&["maybe", "1|x"])), (87, 87, 87));
        assert_eq!(run(&["off", "1|no such entry of WinRust's tests"]), 2);
        assert_eq!(run(&["off", r"5|\Microsoft\Windows\Defrag\ScheduledDefrag"]), 2, "a task of Windows");
        assert_eq!(run(&["off", "6|EventLog"]), 2, "a service of Windows");
    }
}
