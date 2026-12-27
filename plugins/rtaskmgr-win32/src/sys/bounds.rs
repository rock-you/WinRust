//! Where a window is and where to put one, in logical pixels, without nwg's `position()`, `size()`, `set_position()` and
//! `set_size()`: in native-windows-gui 1.0.13 each of them takes the screen DC to read the DPI and never releases it, so every
//! call costs a GDI object, and Windows gives a process 10,000 of them.
use winapi::shared::windef::{HWND, RECT};
use winapi::um::{winbase::MulDiv, winuser::*};

fn dpi(scale: f64) -> i32 {
    (scale * f64::from(USER_DEFAULT_SCREEN_DPI)).round() as i32
}

/// Rounded in whole numbers, as nwg does: a saved position means the same as before.
fn logical(v: i32, scale: f64) -> i32 {
    unsafe { MulDiv(v, USER_DEFAULT_SCREEN_DPI, dpi(scale)) }
}

fn physical(v: i32, scale: f64) -> i32 {
    unsafe { MulDiv(v, dpi(scale), USER_DEFAULT_SCREEN_DPI) }
}

/// The corner of a top-level window on the screen and the size of its client area.
pub fn bounds(h: HWND, scale: f64) -> ((i32, i32), (u32, u32)) {
    unsafe {
        let (mut outer, mut client): (RECT, RECT) = std::mem::zeroed();
        GetWindowRect(h, &mut outer);
        GetClientRect(h, &mut client);
        let l = |v| logical(v, scale);
        ((l(outer.left), l(outer.top)), (l(client.right) as u32, l(client.bottom) as u32))
    }
}

/// Puts a control at this corner of its parent, with this size.
pub fn place(h: HWND, scale: f64, corner: (i32, i32), size: (i32, i32)) {
    let p = |v| physical(v, scale);
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOCOPYBITS;
    unsafe { SetWindowPos(h, std::ptr::null_mut(), p(corner.0), p(corner.1), p(size.0), p(size.1), flags) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_windows_gui as nwg;
    use std::ptr::{null, null_mut};
    use winapi::{shared::ntdef::HANDLE, um::processthreadsapi::GetCurrentProcess};

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetGuiResources(process: HANDLE, kind: u32) -> u32;
    }

    /// An edit box in a message-only window: never on screen.
    fn with_edit(test: impl FnOnce(HWND, HWND)) {
        let class = |s: &str| super::super::wide(s);
        unsafe {
            let parent = CreateWindowExW(0, class("STATIC").as_ptr(), null(), 0, 0, 0, 300, 100, HWND_MESSAGE, null_mut(), null_mut(), null_mut());
            let edit = CreateWindowExW(0, class("EDIT").as_ptr(), null(), WS_CHILD, 0, 0, 0, 0, parent, null_mut(), null_mut(), null_mut());
            assert!(!parent.is_null() && !edit.is_null());
            test(parent, edit);
            DestroyWindow(parent);
        }
    }

    #[test]
    fn reading_and_placing_leave_no_gdi_objects_behind() {
        // in a child: the count is of the whole process, and other tests draw at the same time
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "sys::bounds::tests::gdi_objects_child"])
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "run by reading_and_placing_leave_no_gdi_objects_behind"]
    fn gdi_objects_child() {
        with_edit(|parent, edit| {
            let objects = || unsafe { GetGuiResources(GetCurrentProcess(), 0 /* GR_GDIOBJECTS */) };
            let round = |i| {
                place(edit, 1.0, (10, 7), (200 + i % 2, 20));
                bounds(parent, 1.0);
            };
            round(0); // what Windows makes once
            let before = objects();
            (1..=100).for_each(round);
            let after = objects();
            assert!(after < before + 10, "{before} -> {after}");
        });
    }

    #[test]
    fn a_control_lands_where_nwg_puts_it() {
        with_edit(|_, edit| {
            let rect = || unsafe {
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(edit, &mut r);
                (r.left, r.top, r.right, r.bottom)
            };
            let scale = nwg::scale_factor();
            let mut theirs = nwg::TextInput::default();
            theirs.handle = nwg::ControlHandle::Hwnd(edit);
            theirs.set_position(13, 7);
            theirs.set_size(241, 21);
            let nwgs = rect();
            place(edit, scale, (0, 0), (1, 1));
            place(edit, scale, (13, 7), (241, 21));
            assert_eq!(rect(), nwgs);
            assert_eq!(bounds(edit, scale).1, theirs.size());
        });
    }

    #[test]
    fn halves_round_away_from_zero_at_every_scale() {
        for (scale, logic, phys) in [(1.25, 10, 13), (1.25, -10, -13), (1.5, 7, 11), (1.5, -211, -317), (1.75, 6, 11), (98.0 / 96.0, 24, 25)] {
            assert_eq!(physical(logic, scale), phys, "{logic} at {scale}");
        }
        for (scale, phys, logic) in [(1.25, 1101, 881), (1.25, -211, -169), (1.5, 1333, 889), (1.5, -7, -5), (2.0, 3, 2), (2.0, -3, -2)] {
            assert_eq!(logical(phys, scale), logic, "{phys} at {scale}");
        }
    }
}
