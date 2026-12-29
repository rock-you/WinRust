//! OLE effects for file lists and tabs. Only return operations offered by the source.
use std::path::{Path, PathBuf};

const COPY: u32 = 1;
const MOVE: u32 = 2;
const SHIFT: u32 = 4;
const CTRL: u32 = 8;
const ALT: u32 = 32;
const LINK: u32 = 4;

/// The effect a shortcut drag asks for: Alt, or Explorer's Ctrl+Shift (#1017, #4152). `choose` refuses
/// both as file transfers; this honours them when the source offers links.
pub(super) fn shortcut(keys: u32, allowed: u32) -> u32 {
    if keys & ALT != 0 || keys & (CTRL | SHIFT) == CTRL | SHIFT { LINK & allowed } else { 0 }
}

/// What releasing the desktop's own icon drag does, from the modifiers held and what is under the pointer:
/// a folder icon, the desktop itself (an empty place, a dragged icon, a plain file icon), or another icon
/// (the Recycle Bin, a program) where the default actions stay. A shortcut request (Alt, or Ctrl+Shift)
/// wins over a plain Ctrl copy, as in `shortcut`/`choose`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DesktopDrag { Default, CopyToFolder, ShortcutToFolder, CopyToDesktop, ShortcutToDesktop }

pub(super) fn desktop_drag(ctrl: bool, alt: bool, shift: bool, over_folder: bool, over_desktop: bool) -> DesktopDrag {
    if alt || ctrl && shift {
        if over_folder { DesktopDrag::ShortcutToFolder } else if over_desktop { DesktopDrag::ShortcutToDesktop } else { DesktopDrag::Default }
    } else if ctrl {
        if over_folder { DesktopDrag::CopyToFolder } else if over_desktop { DesktopDrag::CopyToDesktop } else { DesktopDrag::Default }
    } else {
        DesktopDrag::Default
    }
}

/// Only a plain drag rearranges the icons: a copy/shortcut plan must never turn into a rearrangement,
/// insertion gap or not (#4152) — neither on release nor in the drag preview.
pub(super) fn rearranges_icons(plan: DesktopDrag) -> bool { plan == DesktopDrag::Default }

pub(super) fn choose(keys: u32, allowed: u32, paths: &[PathBuf], to: &Path) -> u32 {
    if paths.is_empty() || keys & ALT != 0 || keys & (CTRL | SHIFT) == CTRL | SHIFT {
        return 0; // a shortcut request must never turn into a file transfer
    }
    let same = paths.iter().all(|p| p.components().next() == to.components().next());
    let effect = if keys & CTRL != 0 {
        COPY
    } else if keys & SHIFT != 0 || (same && allowed & MOVE != 0) {
        MOVE
    } else {
        COPY
    };
    let chosen = allowed & effect;
    if chosen != 0 || keys & (CTRL | SHIFT) != 0 {
        chosen
    } else {
        allowed & (COPY | MOVE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn drive(keys: u32, mask: u32, to: &str) -> u32 {
        choose(keys, mask, &[PathBuf::from(r"C:\src\a.txt")], Path::new(to))
    }
    #[test]
    fn shift_moves_between_drives_and_ctrl_copies_locally() {
        assert_eq!(drive(0, 3, r"C:\out"), MOVE);
        assert_eq!(drive(CTRL, 3, r"C:\out"), COPY);
        assert_eq!(drive(0, 3, r"D:\out"), COPY);
        assert_eq!(drive(SHIFT, 3, r"D:\out"), MOVE);
    }
    #[test]
    fn mixed_drives_default_to_copy_in_either_order() {
        let mut files = [PathBuf::from(r"C:\a"), PathBuf::from(r"D:\b")];
        for _ in 0..2 {
            assert_eq!(choose(0, 3, &files, Path::new(r"C:\out")), COPY);
            files.reverse();
        }
    }
    #[test]
    fn explicit_choices_are_never_silently_substituted() {
        assert_eq!(drive(0, COPY, r"C:\out"), COPY);
        assert_eq!(drive(0, MOVE, r"D:\out"), MOVE);
        assert_eq!(drive(CTRL, MOVE, r"C:\out"), 0);
        assert_eq!(drive(SHIFT, COPY, r"D:\out"), 0);
        assert_eq!(drive(CTRL | SHIFT, 7, r"C:\out"), 0);
        assert_eq!(drive(ALT, 7, r"C:\out"), 0);
        assert_eq!(choose(0, 3, &[], Path::new(r"C:\out")), 0);
    }
    #[test]
    fn alt_and_ctrl_shift_ask_for_a_shortcut_only_when_the_source_offers_links() {
        assert_eq!(shortcut(ALT, 7), LINK);
        assert_eq!(shortcut(ALT, COPY | MOVE), 0);
        assert_eq!(shortcut(CTRL | SHIFT, 7), LINK); // Explorer's shortcut drag, like Alt (#4152)
        assert_eq!(shortcut(CTRL | SHIFT, COPY | MOVE), 0);
        assert_eq!(shortcut(0, 7), 0);
        assert_eq!(shortcut(CTRL, 7), 0);
        assert_eq!(shortcut(SHIFT, 7), 0);
    }
    #[test]
    fn ctrl_copies_and_alt_links_on_the_desktop_too() {
        use super::DesktopDrag::*;
        assert_eq!(desktop_drag(true, false, false, false, true), CopyToDesktop); // Ctrl to an empty place copies (#4152)
        assert_eq!(desktop_drag(false, true, false, false, true), ShortcutToDesktop);
        assert_eq!(desktop_drag(true, false, false, true, false), CopyToFolder);
        assert_eq!(desktop_drag(false, true, false, true, false), ShortcutToFolder);
        assert_eq!(desktop_drag(true, true, false, true, false), ShortcutToFolder); // Alt wins over Ctrl, like the OLE effects
        assert_eq!(desktop_drag(true, true, false, false, true), ShortcutToDesktop);
        assert_eq!(desktop_drag(true, false, true, false, true), ShortcutToDesktop); // Ctrl+Shift links, never copies (#4152)
        assert_eq!(desktop_drag(true, false, true, true, false), ShortcutToFolder);
        assert_eq!(desktop_drag(true, true, true, false, true), ShortcutToDesktop);
        assert_eq!(desktop_drag(false, false, true, false, true), Default); // Shift alone: a plain drag
        assert_eq!(desktop_drag(false, false, false, true, false), Default);
        assert_eq!(desktop_drag(false, false, false, false, true), Default);
        assert_eq!(desktop_drag(true, false, false, false, false), Default); // over the Recycle Bin or a program: today's actions
        assert_eq!(desktop_drag(false, true, false, false, false), Default);
        assert_eq!(desktop_drag(true, false, true, false, false), Default);
    }
    #[test]
    fn only_a_plain_drag_rearranges_the_icons() {
        use super::DesktopDrag::*;
        assert!(rearranges_icons(Default));
        for plan in [CopyToFolder, ShortcutToFolder, CopyToDesktop, ShortcutToDesktop] {
            assert!(!rearranges_icons(plan), "{plan:?}"); // no insertion gap, no move preview (#4152)
        }
        // every modifier combination that copies or links is a non-default plan
        for ctrl in [false, true] { for alt in [false, true] { for shift in [false, true] {
            for over in [(true, false), (false, true)] {
                let plan = desktop_drag(ctrl, alt, shift, over.0, over.1);
                assert_eq!(rearranges_icons(plan), plan == Default, "ctrl={ctrl} alt={alt} shift={shift} over={over:?}");
            }
        } } }
    }
    #[test]
    fn effect_is_always_a_subset_of_the_offer() {
        for mask in 0..8 {
            for keys in 0..64 {
                for dir in [r"C:\out", r"D:\out"] {
                    let e = drive(keys, mask, dir);
                    assert_eq!(e & !mask, 0);
                    assert!(matches!(e, 0 | COPY | MOVE));
                }
            }
        }
    }
}
