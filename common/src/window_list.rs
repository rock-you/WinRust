//! Which top-level windows belong in the shell's window lists (topbar buttons, Alt+Tab, Win+D), as a pure rule.
//! The enumeration callbacks in `desktop.rs` and in topbar read the Win32 values and ask here.

/// `WS_EX_TOOLWINDOW`: floating tool window, omitted from shell lists unless it asks for a button.
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;

/// `WS_EX_APPWINDOW`: the window asks for a taskbar button even when it has an owner.
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;

/// `WS_EX_NOACTIVATE`: paired with `WS_EX_TOOLWINDOW`, marks a non-activatable overlay even with `WS_EX_APPWINDOW`.
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

/// `WS_SYSMENU | WS_MINIMIZEBOX`: a frame the user can minimize, i.e. an app's main window.
const APP_FRAME: u32 = 0x0008_0000 | 0x0002_0000;

/// A window is listed when it has a title, and also when it has none but asks for a taskbar button or has an app's
/// frame (a system menu and a minimize box), as Windows' own taskbar lists it.
///
/// `title` is `GetWindowTextLengthW(h) > 0`, `style` is `GWL_STYLE`. GPUI and other apps that draw their own titlebar
/// leave `lpWindowName` empty while creating a normal `WS_EX_APPWINDOW` window; requiring a title there dropped a
/// running app from the taskbar, from Alt+Tab and from Win+D, so it looked as if it had crashed (#564). wxWidgets apps
/// (Anycubic Slicer Next) do the same without `WS_EX_APPWINDOW`: minimized, they had no button to come back from.
pub fn listed(title: bool, ex: u32, style: u32) -> bool {
    title || ex & WS_EX_APPWINDOW != 0 || style & APP_FRAME == APP_FRAME
}

/// An owned window gets no button unless it asks for one, as on Windows' taskbar. VB6 and Delphi programs own their main
/// window by a hidden one (XYplorer, #996).
pub fn owner_allows(owned: bool, ex: u32) -> bool {
    !owned || ex & WS_EX_APPWINDOW != 0
}

/// Facts read from one owner window in a `GW_OWNER` chain.
#[derive(Clone, Copy, Default)]
pub struct OwnerFacts {
    pub visible: bool,
    pub iconic: bool,
    pub cloaked: bool,
    pub skipped: bool,
    pub helper: bool,
    pub ex: u32,
    pub width: i32,
    pub height: i32,
}

/// Whether one owner window is a hidden or zero-sized application proxy rather than a real visible window or a
/// taskbar-suppressing owner.
///
/// Frameworks such as Lazarus/LCL (e.g. Cheat Engine, class `"Window"`), Delphi/C++Builder VCL (`"TApplication"`),
/// and VB6 (`"ThunderRT6Main"`) own their main form by a hidden or `<= 1px` non-iconic application window without
/// setting `WS_EX_APPWINDOW` on the form. Because the proxy itself is hidden or dropped as too small, rejecting the
/// owned form drops the entire app from the taskbar and Alt+Tab (#3663).
///
/// Returns `false` when the owner is a real visible/minimized window (so dialogs stay off the bar), a tool window or
/// non-activatable tool overlay (`!app_style(ex)`, e.g. WPF `ShowInTaskbar="False"`), cloaked, explicitly removed via
/// `ITaskbarList::DeleteTab` (`skipped`), or a known shell/tray helper.
pub fn is_proxy_owner(o: &OwnerFacts) -> bool {
    if o.cloaked || o.skipped || o.helper || !app_style(o.ex) {
        return false;
    }
    if o.visible && (o.iconic || (o.width > 1 && o.height > 1)) {
        return false;
    }
    true
}

/// Whether every window in a non-empty `GW_OWNER` chain is a hidden or zero-sized proxy owner, so the owned
/// top-level window itself may stand for the app.
pub fn proxy_owner_chain(owners: &[OwnerFacts]) -> bool {
    !owners.is_empty() && owners.iter().all(is_proxy_owner)
}

/// Extended styles of a window that belongs in shell lists (taskbar, Alt+Tab, Win+D): not a tool window unless it asks
/// for a button (`WS_EX_APPWINDOW`), and never a tool window that cannot be activated (a full-screen overlay of a tray app).
pub fn app_style(ex: u32) -> bool {
    let overlay = ex & WS_EX_TOOLWINDOW != 0 && ex & WS_EX_NOACTIVATE != 0;
    (ex & WS_EX_TOOLWINDOW == 0 || ex & WS_EX_APPWINDOW != 0) && !overlay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owned_window_needs_to_ask_for_a_button() {
        assert!(owner_allows(false, 0));
        assert!(owner_allows(true, WS_EX_APPWINDOW));
        assert!(!owner_allows(true, 0)); // dialogs
    }

    #[test]
    fn app_style_honors_appwindow_and_excludes_tool_overlays() {
        assert!(app_style(0));
        assert!(app_style(WS_EX_APPWINDOW));
        assert!(app_style(WS_EX_TOOLWINDOW | WS_EX_APPWINDOW));
        assert!(!app_style(WS_EX_TOOLWINDOW));
        assert!(!app_style(WS_EX_TOOLWINDOW | WS_EX_APPWINDOW | WS_EX_NOACTIVATE));
        assert!(app_style(WS_EX_NOACTIVATE));
    }

    #[test]
    fn titled_window_is_listed() {
        assert!(listed(true, 0, 0));
        assert!(listed(true, WS_EX_APPWINDOW, 0));
    }

    #[test]
    fn untitled_appwindow_is_listed() {
        // prime-agent-app: visible, unowned, WS_EX_APPWINDOW, lpWindowName = ""
        assert!(listed(false, WS_EX_APPWINDOW, 0));
    }

    #[test]
    fn untitled_app_frame_is_listed() {
        // Anycubic Slicer Next (wxWidgets): WS_POPUP | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX, no title
        assert!(listed(false, 0x0000_0100, 0x860f_0000));
    }

    #[test]
    fn untitled_plain_window_is_not_listed() {
        // hidden helpers and splash windows have no title and no taskbar button
        assert!(!listed(false, 0, 0));
        assert!(!listed(false, 0x0000_0080, 0)); // WS_EX_TOOLWINDOW
        assert!(!listed(false, 0, 0x8000_0000)); // a WS_POPUP splash
        assert!(!listed(false, 0, 0x0008_0000)); // a system menu alone: a dialog-like helper, not an app frame
    }

    #[test]
    fn proxy_owner_allows_hidden_or_zero_size_non_tool_owners() {
        // Lazarus LCL AppHandle ("Window"): visible 0x0, no WS_EX_APPWINDOW (e.g. Cheat Engine, #3663)
        let lazarus_zero = OwnerFacts { visible: true, width: 0, height: 0, ..Default::default() };
        assert!(is_proxy_owner(&lazarus_zero));
        // Delphi/C++Builder VCL TApplication: visible 0x40 with WS_EX_APPWINDOW
        let vcl_proxy = OwnerFacts { visible: true, ex: WS_EX_APPWINDOW, width: 0, height: 40, ..Default::default() };
        assert!(is_proxy_owner(&vcl_proxy));
        // Hidden non-tool owner (VB6 ThunderRT6Main, hidden LCL/VCL AppHandle)
        let hidden_owner = OwnerFacts { visible: false, ..Default::default() };
        assert!(is_proxy_owner(&hidden_owner));
        assert!(proxy_owner_chain(&[hidden_owner, lazarus_zero]));
        assert!(!proxy_owner_chain(&[]));
    }

    #[test]
    fn proxy_owner_rejects_real_visible_and_suppressing_owners() {
        // Real visible main window owning a dialog
        let main_win = OwnerFacts { visible: true, width: 920, height: 927, ..Default::default() };
        assert!(!is_proxy_owner(&main_win));
        // Minimized/iconic owner still represents the app itself
        let iconic_owner = OwnerFacts { visible: true, iconic: true, width: 160, height: 40, ..Default::default() };
        assert!(!is_proxy_owner(&iconic_owner));
        // Hidden WS_EX_TOOLWINDOW owner (e.g. WPF ShowInTaskbar="False") suppresses taskbar presence
        let hidden_tool = OwnerFacts { visible: false, ex: WS_EX_TOOLWINDOW, ..Default::default() };
        assert!(!is_proxy_owner(&hidden_tool));
        // Cloaked, DeleteTab'd, or helper owners do not promote owned windows
        assert!(!is_proxy_owner(&OwnerFacts { cloaked: true, ..Default::default() }));
        assert!(!is_proxy_owner(&OwnerFacts { skipped: true, ..Default::default() }));
        assert!(!is_proxy_owner(&OwnerFacts { helper: true, ..Default::default() }));
        // A chain with a real visible ancestor is not a proxy chain (e.g. dialog -> MainForm -> AppHandle)
        let app_handle = OwnerFacts { visible: true, width: 0, height: 0, ..Default::default() };
        assert!(!proxy_owner_chain(&[main_win, app_handle]));
    }
}
