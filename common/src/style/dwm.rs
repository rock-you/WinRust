//! DWM dark title bar attribute helper with Windows 10 1809 LTSC (attribute 19) support (#4105).
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Dwm::DwmSetWindowAttribute,
    UI::WindowsAndMessaging::{
        IsWindowVisible, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowPos,
    },
};

const DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1: u32 = 19;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;

/// Returns the DWM attribute ID for immersive dark mode for the given Windows build number.
/// - Builds `< 17763`: unsupported (`None`).
/// - Builds `17763..19041` (Windows 10 1809 LTSC through 1909): attribute `19`.
/// - Builds `>= 19041` (Windows 10 2004+ and Windows 11): attribute `20`.
pub const fn dark_title_bar_attr(build: u32) -> Option<u32> {
    if build < 17763 {
        None
    } else if build < 19041 {
        Some(DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1)
    } else {
        Some(DWMWA_USE_IMMERSIVE_DARK_MODE)
    }
}

/// Applies `DWMWA_USE_IMMERSIVE_DARK_MODE` using the build-appropriate attribute ID.
/// Forces a non-client frame repaint when `hwnd` is already visible so Windows 10 1809 updates immediately.
pub fn set_dark_title_bar(hwnd: HWND, dark: bool) {
    let Some(attr) = dark_title_bar_attr(crate::windows_build()) else {
        return;
    };
    let value: i32 = i32::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, attr, (&raw const value).cast(), size_of::<i32>() as u32);
        if IsWindowVisible(hwnd) != 0 {
            let _ = SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_title_bar_attr_matches_windows_build_ranges() {
        assert_eq!(dark_title_bar_attr(0), None);
        assert_eq!(dark_title_bar_attr(17134), None);
        assert_eq!(dark_title_bar_attr(17763), Some(19));
        assert_eq!(dark_title_bar_attr(18363), Some(19));
        assert_eq!(dark_title_bar_attr(19040), Some(19));
        assert_eq!(dark_title_bar_attr(19041), Some(20));
        assert_eq!(dark_title_bar_attr(22621), Some(20));
    }
}
