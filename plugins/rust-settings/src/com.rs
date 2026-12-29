//! rust-settings: COM and WinRT on worker threads.
//!
//! When the last apartment of a process ends, COM unloads its DLLs. `windows` keeps every agile WinRT factory in a static for
//! good, and a thread without an apartment of its own works in the MTA of the others: both then call into an unloaded DLL. An
//! apartment ends with `RoUninitialize`, and also when a thread that called `CoInitializeEx` exits. So workers do not make
//! one: they use the MTA held here until the process ends.
use std::sync::OnceLock;
use windows::Win32::System::Com::CoIncrementMTAUsage;

/// Call it on a worker thread before COM or WinRT, instead of `CoInitializeEx` / `RoInitialize`. On a thread that is
/// already in an apartment (the window's) it changes nothing. false = there is no COM.
pub fn hold_mta() -> bool {
    static HELD: OnceLock<bool> = OnceLock::new();
    *HELD.get_or_init(|| unsafe { CoIncrementMTAUsage() }.is_ok()) // the cookie is dropped on purpose: never given back
}

#[cfg(test)]
#[test]
fn a_cached_factory_outlives_the_thread_that_made_it() {
    use windows::{Data::Json::JsonObject, Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx}};
    for _ in 0..3 {
        std::thread::spawn(|| {
            assert!(hold_mta());
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).unwrap() }; // its apartment ends with the thread
            JsonObject::Parse(&"{}".into()).unwrap();
        })
        .join()
        .unwrap();
    }
}
