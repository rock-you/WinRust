//! Serves COM calls made to this thread while it waits for the shell menu: a copied file's `IDataObject` lives here.

fn current_thread_ole_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::{System::Threading::GetCurrentThreadId, UI::WindowsAndMessaging::*};
    let tid = unsafe { GetCurrentThreadId() };
    let cls = crate::w("OleMainThreadWndClass");
    for parent in [HWND_MESSAGE, std::ptr::null_mut()] {
        let mut cur = std::ptr::null_mut();
        loop {
            cur = unsafe { FindWindowExW(parent, cur, cls.as_ptr(), std::ptr::null()) };
            if cur.is_null() {
                break;
            }
            if unsafe { GetWindowThreadProcessId(cur, std::ptr::null_mut()) } == tid {
                return cur;
            }
        }
    }
    std::ptr::null_mut()
}

pub(super) unsafe fn pump_ole_messages(ole_hwnd: &mut windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        if ole_hwnd.is_null() || IsWindow(*ole_hwnd) == 0 {
            *ole_hwnd = current_thread_ole_window();
        }
        if !ole_hwnd.is_null() {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, *ole_hwnd, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
    }
}
