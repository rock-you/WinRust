use super::{nwg, wide};
use std::ptr::{null, null_mut};
use winapi::{shared::windef::HWND, um::winuser::*};

pub(crate) fn new_search_edit(parent: HWND, cue: &str) -> nwg::TextInput {
    // NWG's builder forces WS_BORDER and paints part of the non-client area itself.
    // The header already draws the frame, so create the edit without a border from the start.
    let hwnd = unsafe {
        CreateWindowExW(0, wide("EDIT").as_ptr(), null(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
            0, 0, 0, 0, parent, null_mut(), null_mut(), null_mut())
    };
    assert!(!hwnd.is_null(), "could not create search edit: {}", std::io::Error::last_os_error());

    let mut edit = nwg::TextInput::default();
    edit.handle = nwg::ControlHandle::Hwnd(hwnd);
    edit.set_font(nwg::Font::global_default().as_ref());
    edit.set_placeholder_text(Some(cue));
    edit
}

#[cfg(test)]
mod tests {
    use super::*;
    use winapi::shared::windef::RECT;

    #[test]
    fn search_edit_has_no_frame_and_keeps_native_editing() {
        unsafe {
            let parent = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), 0,
                0, 0, 300, 100, HWND_MESSAGE, null_mut(), null_mut(), null_mut());
            assert!(!parent.is_null());
            let edit = new_search_edit(parent, "Search");
            let hwnd = edit.handle.hwnd().unwrap();
            edit.set_size(240, 20);

            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            assert_eq!(style & WS_BORDER, 0);
            let edit_styles = WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL;
            assert_eq!(style & edit_styles, edit_styles);
            assert_eq!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_CLIENTEDGE | WS_EX_STATICEDGE), 0);

            let mut client: RECT = std::mem::zeroed();
            let mut window: RECT = std::mem::zeroed();
            assert_ne!(GetClientRect(hwnd, &mut client), 0);
            assert_ne!(GetWindowRect(hwnd, &mut window), 0);
            assert_eq!((client.right, client.bottom), (window.right - window.left, window.bottom - window.top));

            edit.set_text("old");
            SendMessageW(hwnd, u32::from(EM_SETSEL), 0, -1);
            SendMessageW(hwnd, u32::from(EM_REPLACESEL), 1, wide("日本語").as_ptr() as isize);
            assert_eq!(edit.text(), "日本語");
            assert_ne!(SendMessageW(hwnd, WM_UNDO, 0, 0), 0);
            assert_eq!(edit.text(), "old");

            drop(edit);
            DestroyWindow(parent);
        }
    }
}
