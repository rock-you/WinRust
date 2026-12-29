//! Pair each successful OLE registration with the lifetime of that exact HWND.
use super::{DropT_Impl, E_FAIL, HWND, IDropTarget, RegisterDragDrop, Result, RevokeDragDrop};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    UI::{Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass}, WindowsAndMessaging::WM_DESTROY},
};

pub(in crate::sh) fn register(hwnd: HWND, target: &IDropTarget) -> Result<()> {
    unsafe {
        RegisterDragDrop(hwnd, target)?;
        if SetWindowSubclass(hwnd.0, Some(revoke), 1, 0) == 0 {
            let _ = RevokeDragDrop(hwnd);
            return Err(E_FAIL.into());
        }
    }
    Ok(())
}

unsafe extern "system" fn revoke(
    h: windows_sys::Win32::Foundation::HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_DESTROY {
            RemoveWindowSubclass(h, Some(revoke), id);
            let _ = RevokeDragDrop(HWND(h));
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

impl DropT_Impl {
    /// Release the cached input on every terminal path, including rejected drops.
    /// No RefCell borrow may span a call back into the external data object.
    pub(super) fn finish_input(&self) {
        let data = self.data.take();
        let original = self.orig_desc.take();
        if self.desc_set.replace(false) && let Some(data) = data {
            super::super::drop_util::set_drop_description(&data, false, original.as_deref());
        }
    }
}
