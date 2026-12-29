//! The bar's part of the wallpaper colours: the frame's colour, and telling `system_theme` when Windows should follow.

use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW};

/// The frame takes the bar's background, as 0xRRGGBB.
pub fn saved_background() -> Option<u32> {
    let c = winrust_common::style::pal().bg;
    Some(((c & 0xFF) << 16) | (c & 0xFF00) | (c >> 16))
}

/// Switches Windows when the colours changed, whichever program made them.
pub unsafe fn follow_wallpaper() {
    let Some(scheme) = winrust_common::style::scheme::refresh() else { return };
    if crate::system_theme::follow(&scheme.stamp, scheme.light) {
        PostMessageW(HWND_BROADCAST, winrust_common::style::msg(), 0, 0);
    }
}
