use crate::*;
use winrust_common::shortcuts::{Action, Table};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NavKey {
    Up,
    Down,
    Menu,
}

impl NavKey {
    pub(crate) fn dir(self) -> isize {
        match self {
            NavKey::Up => -1,
            NavKey::Down => 1,
            NavKey::Menu => 0,
        }
    }
}

/// Up/Down and the context-menu key: the configurable actions on top of the standard arrow keys.
/// `std_keys` is false for `WM_SYSKEYDOWN`, where only remapped Alt chords should fire.
pub(crate) fn nav_key(vk: u32, mods: u32, t: &Table, std_keys: bool) -> Option<NavKey> {
    if t[Action::SearchMenu as usize].matches(mods, vk) { return Some(NavKey::Menu); }
    if t[Action::SearchUp as usize].matches(mods, vk) { return Some(NavKey::Up); }
    if t[Action::SearchDown as usize].matches(mods, vk) { return Some(NavKey::Down); }
    if !std_keys { return None; }
    match vk as u16 {
        VK_UP => Some(NavKey::Up),
        VK_DOWN => Some(NavKey::Down),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::shortcuts::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, NONE, Shortcut, defaults, parse_table};

    #[test]
    fn default_nav_keys() {
        let t = defaults();
        assert_eq!(nav_key(0x4B, MOD_CONTROL, &t, true), Some(NavKey::Up)); // Ctrl+K
        assert_eq!(nav_key(0x4A, MOD_CONTROL, &t, true), Some(NavKey::Down)); // Ctrl+J
        assert_eq!(nav_key(VK_RETURN as u32, MOD_SHIFT, &t, true), Some(NavKey::Menu)); // Shift+Enter
        assert_eq!(nav_key(VK_UP as u32, 0, &t, true), Some(NavKey::Up));
        assert_eq!(nav_key(VK_DOWN as u32, 0, &t, true), Some(NavKey::Down));
        assert_eq!(nav_key(VK_RETURN as u32, 0, &t, true), None, "Enter keeps opening the row");
        assert_eq!(nav_key(VK_RETURN as u32, MOD_CONTROL, &t, true), None, "Ctrl+Enter keeps showing in folder");
        assert_eq!(nav_key(VK_RETURN as u32, MOD_CONTROL | MOD_SHIFT, &t, true), None, "Ctrl+Shift+Enter keeps running as admin");
    }

    #[test]
    fn remaps_and_disabling() {
        let mut t = defaults();
        t[Action::SearchUp as usize] = Shortcut::new(MOD_ALT, 0x57); // Alt+W
        t[Action::SearchDown as usize] = NONE;
        t[Action::SearchMenu as usize] = Shortcut::new(0, 0x7B); // F12
        assert_eq!(nav_key(0x57, MOD_ALT, &t, false), Some(NavKey::Up), "Alt chords fire on WM_SYSKEYDOWN");
        assert_eq!(nav_key(0x4B, MOD_CONTROL, &t, true), None, "the old default stops matching");
        assert_eq!(nav_key(0x4A, MOD_CONTROL, &t, true), None, "none disables the action");
        assert_eq!(nav_key(VK_DOWN as u32, 0, &t, true), Some(NavKey::Down), "arrows always work");
        assert_eq!(nav_key(VK_RETURN as u32, MOD_SHIFT, &t, true), None);
        assert_eq!(nav_key(0x7B, 0, &t, true), Some(NavKey::Menu));
        assert_eq!(parse_table("search.up = Alt+W\n")[Action::SearchUp as usize], Shortcut::new(MOD_ALT, 0x57));
    }

    #[test]
    fn syskeydown_only_matches_configured_actions() {
        let t = defaults();
        assert_eq!(nav_key(VK_UP as u32, MOD_ALT, &t, false), None);
        assert_eq!(nav_key(VK_DOWN as u32, 0, &t, false), None);
    }
}
