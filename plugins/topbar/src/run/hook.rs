//! Low-level keyboard hook (`WH_KEYBOARD_LL`): lock keys, volume/touchpad, remote desktop, Alt+Tab, and lone Win key.

use super::*;
use super::desktops::lock_pressed;
use super::hook_match::{
    InjectedAction, chord_needs_masked_release, held_after, is_lock_key, is_win_mask_vk, match_touchpad_gesture,
    should_open_start_on_win_up, should_swallow_win_down, step_injected_gesture, volume_key,
};
use super::hook_shortcuts::handle_shortcuts;
use super::remote::{AltTabAction, alt_tab_action};
use super::synth::{
    dispatch_touchpad_gesture, mask_injected_win_release, note_suppress, queue_alt_up, queue_enter_switch, queue_mask,
    queue_release, remote_win, should_probe_win, track_alt_key, track_win_key,
};

/// Win key on its own opens our Start. Runs on its own thread so a busy bar can never stall the system keyboard.
pub(crate) unsafe extern "system" fn kb_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let k = &*(l as *const KBDLLHOOKSTRUCT);
        let down0 = w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize;
        // the settings window waits for the new screenshot hotkey
        if down0 && settings::record_key(k.vkCode) {
            WIN_ALONE.store(false, Relaxed); // Win+something: letting Win go must not open Start
            return 1;
        }
        if k.vkCode == VK_F1 as u32 {
            let modified = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|&v| GetAsyncKeyState(v as i32) < 0);
            if suppress_help(w == WM_KEYDOWN as usize, modified, HELP_ENABLED.load(Relaxed), BLOCK_F1.load(Relaxed)) {
                return 1;
            }
        }
        // Auto-repeat must not flash a second state. Each lock is independent.
        if is_lock_key(k.vkCode) {
            static CAPS: AtomicBool = AtomicBool::new(false);
            static NUM: AtomicBool = AtomicBool::new(false);
            static SCROLL: AtomicBool = AtomicBool::new(false);
            let held = match k.vkCode as u16 { VK_NUMLOCK => &NUM, VK_SCROLL => &SCROLL, _ => &CAPS };
            if lock_pressed(held, down0) { island::keys(k.vkCode as usize); }
        } else if down0 && [VK_VOLUME_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE].iter().any(|&vk| k.vkCode == vk as u32) {
            island::keys(0);
        }
        // without explorer nobody handles the volume keys, and Surface's power + volume-up arrives as an injected Win+PrtSc
        // (the injected events are skipped below, so these two are taken before that check)
        if !EXPLORER_UP.load(Relaxed) {
            // let through, a key nobody took comes back as a shell APPCOMMAND and still changes the volume (`handle_appcommand`)
            if let Some(v) = volume_key(k.vkCode, opt(Opt::NoVolKeys) != 0) {
                if down0 {
                    crate::popups::request_vol_osd();
                    PostMessageW(BAR.load(Relaxed) as HWND, VOLKEY, v, 0);
                }
                return 1;
            }
            if k.flags & LLKHF_INJECTED != 0 && crate::snip::owns_injected(opt(Opt::NoSnip) != 0, crate::snip::external_capture_running(), k.vkCode) {
                static PRINT: AtomicBool = AtomicBool::new(false);
                if lock_pressed(&PRINT, down0) {
                    let alt = GetAsyncKeyState(VK_MENU as i32) < 0;
                    PostMessageW(BAR.load(Relaxed) as HWND, SNIP, if alt { 3 } else { 1 }, k.vkCode as LPARAM);
                }
                return 1;
            }
        }
        // Precision Touchpad gestures arrive as injected Win chords (tap -> Win+Ctrl+Shift+F22, swipe down -> Win+D,
        // swipe up -> Win+Tab). Injected keys are skipped below, so handle them here and mask Win's release with 0xE8.
        if k.flags & LLKHF_INJECTED != 0 {
            static SWALLOWED: AtomicU32 = AtomicU32::new(0);
            static MASK_WIN: AtomicBool = AtomicBool::new(false);
            let g = match_touchpad_gesture(k.vkCode, held_mods(k), REMOTE_FG.load(Relaxed), EXPLORER_UP.load(Relaxed), k.dwExtraInfo == PROBE_TAG);
            match step_injected_gesture(&SWALLOWED, &MASK_WIN, k.vkCode, down0, g) {
                InjectedAction::Trigger(g) => { dispatch_touchpad_gesture(g); return 1; }
                InjectedAction::Swallow => return 1,
                InjectedAction::MaskWinRelease if mask_injected_win_release(k.vkCode) => return 1,
                InjectedAction::MaskWinRelease | InjectedAction::Pass => {}
            }
        }
        // Ignore our own SendInput capability probe so it never clears WIN_ALONE.
        if k.vkCode == 0xE8 && k.dwExtraInfo == PROBE_TAG {
            return CallNextHookEx(null_mut(), n, w, l);
        }
        // 0xE8 (Windows/WinRust) or 0xFF (PowerToys/AHK, injected) means "Win was used"
        if is_win_mask_vk(k.vkCode, down0) {
            WIN_ALONE.store(false, Relaxed);
        }
        let ((prev_win, next_win), win_swallowed) = track_win_key(k.vkCode, down0, k.flags & LLKHF_INJECTED != 0);
        if win_swallowed || track_alt_key(k.vkCode, down0, k.flags & LLKHF_INJECTED != 0) {
            return 1;
        }
        if k.flags & LLKHF_INJECTED == 0 {
            WIN_HELD.store(held_after(WIN_HELD.load(Relaxed), k.vkCode, down0), Relaxed); // also when Win was let go first
            // the release of a key swallowed at key-down (SendInput blocked) is swallowed too
            if !down0 {
                if k.vkCode == b'L' as u32 && SWALLOWED_L.swap(false, Relaxed) {
                    return 1;
                }
                let swallowed_key = SWALLOWED_KEYS.with_borrow_mut(|keys| {
                    keys.iter().position(|&vk| vk == k.vkCode).map(|i| keys.swap_remove(i)).is_some()
                });
                if swallowed_key {
                    return 1;
                }
            }
            let win_bit = match k.vkCode as u16 { VK_LWIN => 1, VK_RWIN => 2, _ => 0 };
            // Ctrl may already be held on either tap of Ctrl+Win (e.g. Wispr Flow).
            // Decide on the first down, before either modifier can be released.
            let new_win = down0 && win_bit != 0 && prev_win != next_win;
            let modified_win = new_win && !start_key::solo(prev_win, held_mods(k));
            if new_win {
                start_key::press();
            } else if down0 && win_bit == 0 && sc::is_modifier_vk(k.vkCode) {
                start_key::cancel_pending();
            }
            // Let remote desktop / VM clients handle Win, Win+<key>, and Alt+Tab themselves (#771). A lone Win the client does
            // not take opens our Start instead of Windows' own.
            if REMOTE_FG.load(Relaxed) && !SWITCHING.load(Relaxed) {
                // A press swallowed locally can end here. Leaving its bit set would swallow later keys, even Scroll Lock.
                if !down0 && win_bit != 0 {
                    SWALLOWED_WIN.fetch_and(!win_bit, Relaxed);
                }
                let r = CallNextHookEx(null_mut(), n, w, l);
                let (alone, start) = remote_win(r != 0, win_bit != 0, down0, next_win == prev_win, WIN_ALONE.load(Relaxed));
                WIN_ALONE.store(alone && !modified_win, Relaxed);
                if start && queue_release(k.vkCode as u16, true) {
                    note_suppress(true);
                    start_key::release();
                    return 1;
                }
                return r;
            }
            // The clipboard panel is WS_EX_NOACTIVATE: it never owns the focus, so its navigation keys and the letters of its search
            // must be routed here instead of arriving as WM_KEYDOWN. Eat them so the window behind it
            // (Start's search box, an input field) does not act on the same press.
            if down0
                && crate::hist::is_open()
                && GetAsyncKeyState(VK_LWIN as i32) >= 0
                && GetAsyncKeyState(VK_RWIN as i32) >= 0
                && crate::hist::hook_key(k.vkCode as u16, k.scanCode as u16)
            {
                return 1;
            }
            if down0
                && crate::emoji::is_open()
                && GetAsyncKeyState(VK_LWIN as i32) >= 0
                && GetAsyncKeyState(VK_RWIN as i32) >= 0
                && WIN_DOWN.load(Relaxed) == 0
            {
                let lalt = GetAsyncKeyState(VK_LMENU as i32) < 0;
                let ralt = GetAsyncKeyState(VK_RMENU as i32) < 0;
                let ctrl = GetAsyncKeyState(VK_CONTROL as i32) < 0;
                let altgr = ctrl && ralt && !lalt;
                let alt_only = (lalt || ralt || k.flags & LLKHF_ALTDOWN != 0) && !altgr;
                let eff_ctrl = ctrl && !altgr;
                if !alt_only && crate::emoji::wants_key(k.vkCode as u16, eff_ctrl) {
                    let shift = GetAsyncKeyState(VK_SHIFT as i32) < 0;
                    if crate::emoji::forward_key(k.vkCode as u16, k.scanCode as u16, eff_ctrl, shift, altgr) {
                        SWALLOWED_KEYS.with_borrow_mut(|keys| {
                            if !keys.contains(&k.vkCode) { keys.push(k.vkCode); }
                        });
                        return 1;
                    }
                }
            }
            if handle_shortcuts(k, down0) {
                return 1;
            }
            let down = w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize;
            let bar = BAR.load(Relaxed) as HWND;
            // Alt+Tab: our own switcher. Without explorer Windows only flips to the next window blindly, and a fullscreen
            // game often takes the focus straight back. When the switcher is not yet open, let downstream hooks (e.g.
            // VNC/VDI keyboard grabbers) consume Alt+Tab first so our 30s hook reinstall cannot steal it back (#4480).
            if k.vkCode == VK_TAB as u32 && k.flags & LLKHF_ALTDOWN != 0 && GetAsyncKeyState(VK_CONTROL as i32) >= 0 {
                let switching = SWITCHING.load(Relaxed);
                let downstream = (!switching).then(|| CallNextHookEx(null_mut(), n, w, l));
                return match alt_tab_action(switching, down, downstream) {
                    AltTabAction::PassDownstream(r) => r,
                    AltTabAction::StepSwitcher => {
                        SWITCHING.store(true, Relaxed);
                        PostMessageW(bar, ALT_TAB, (GetAsyncKeyState(VK_SHIFT as i32) < 0) as usize, 0);
                        1
                    }
                    AltTabAction::Swallow => 1,
                };
            }
            if SWITCHING.load(Relaxed) {
                let vk = k.vkCode as u16;
                if vk == VK_ESCAPE && down {
                    SWITCHING.store(false, Relaxed);
                    PostMessageW(bar, ALT_UP, 1, 0);
                    return 1;
                }
                // the switcher owns these keys while open (they must not reach the app behind it, #92)
                if matches!(vk, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_DELETE | VK_RETURN) {
                    if down {
                        match vk {
                            VK_LEFT | VK_RIGHT => { PostMessageW(bar, ALT_TAB, (vk == VK_LEFT) as WPARAM, 0); }
                            VK_UP | VK_DOWN => { PostMessageW(bar, ALT_TAB, (vk == VK_UP) as WPARAM, 1); }
                            VK_DELETE => { PostMessageW(bar, ALT_UP, 2, 0); }
                            _ => {
                                // Enter: mask Alt before switching so SendInput runs before an elevated target takes focus (#2952)
                                SWITCHING.store(false, Relaxed);
                                queue_enter_switch(bar);
                            }
                        }
                    }
                    return 1;
                }
                if matches!(k.vkCode as u16, VK_LMENU | VK_RMENU | VK_MENU) && !down {
                    SWITCHING.store(false, Relaxed);
                    // Swallow the real Alt release only when kb-synth queues [0xE8, Alt-up] before ALT_UP (#2952).
                    if queue_alt_up(k.vkCode as u16, bar) { return 1; }
                }
            }
            if down && k.vkCode == VK_ESCAPE as u32 && held_mods(k) == 0 {
                let fly = crate::fly::active_hwnd();
                if !fly.is_null() && GetForegroundWindow() != fly && PostMessageW(fly, WM_KEYDOWN, VK_ESCAPE as usize, 0) != 0 { SWALLOWED_KEYS.with_borrow_mut(|keys| if !keys.contains(&k.vkCode) { keys.push(k.vkCode); }); return 1; }
            }
            if win_bit != 0 {
                if down {
                    let already_down = prev_win & win_bit != 0;
                    if !already_down {
                        // Clear any stale bit left behind by Win+L switching straight to the Secure Desktop.
                        SWALLOWED_WIN.fetch_and(!win_bit, Relaxed);
                        WIN_ALONE.store(!modified_win, Relaxed);
                        CHORD_NEEDS_E8.store(false, Relaxed);
                        WIN_SESSION.fetch_add(1, Relaxed);
                    }
                    if SWALLOWED_WIN.load(Relaxed) & win_bit != 0 {
                        return 1;
                    }
                    // a protected game blocks SendInput: then no 0xE8 can keep the stock Start shut, so Win is swallowed
                    // while Explorer is running, unless Windows already holds this Win key stuck down (#3152, #3941)
                    let explorer_up = EXPLORER_UP.load(Relaxed);
                    if should_probe_win(FULLSCREEN.load(Relaxed), SENDINPUT_BLOCKED.load(Relaxed), already_down, explorer_up) {
                        let blocked = SENDINPUT_BLOCKED.load(Relaxed);
                        if should_swallow_win_down(blocked, GetAsyncKeyState(k.vkCode as i32) < 0, explorer_up) {
                            SWALLOWED_WIN.fetch_or(win_bit, Relaxed);
                            return 1;
                        }
                        if !blocked {
                            queue_mask(PROBE_TAG);
                        }
                    }
                } else if SWALLOWED_WIN.fetch_and(!win_bit, Relaxed) & win_bit != 0 {
                    if WIN_ALONE.swap(false, Relaxed) {
                        note_suppress(false);
                        start_key::release();
                    }
                    CHORD_NEEDS_E8.store(false, Relaxed);
                    return 1;
                } else if WIN_ALONE.swap(false, Relaxed) {
                    // A lone Win *release* is what opens Windows' own Start. An E8 sent from here used to be queued behind
                    // the release already being dispatched, so the shell sometimes saw no other key in time and opened its
                    // Start on top of ours. Swallow the real release and hand the shell an E8 and then a synthetic Win-up:
                    // it sees a key between down and up (so no Start), and the synthetic up still clears the Win key for
                    // everything else (our own hook skips it: injected). A Win+key chord never reaches here: the key down
                    // clears WIN_ALONE before the release.
                    let explorer_up = EXPLORER_UP.load(Relaxed);
                    let queued = queue_release(k.vkCode as u16, true);
                    if should_open_start_on_win_up(queued, explorer_up) {
                        note_suppress(queued);
                        start_key::release();
                        if queued {
                            return 1; // swallow real release only when kb-synth queued [0xE8, Win-up]
                        }
                    } else {
                        note_suppress(false);
                    }
                } else if chord_needs_masked_release(
                    CHORD_NEEDS_E8.swap(false, Relaxed),
                    WIN_SESSION.load(Relaxed),
                    WIN_MASKED_SESSION.load(Relaxed),
                ) {
                    // If a chord's 0xE8 has not landed yet (or failed while a protected window had focus), mask atomically.
                    if queue_release(k.vkCode as u16, true) {
                        return 1;
                    }
                    note_suppress(false);
                }
            } else if down {
                WIN_ALONE.store(false, Relaxed); // Win+something else: a shortcut, not a Start press
                // Win can come up first. Keep swallowing repeats until the matching key-up.
                if SWALLOWED_KEYS.with_borrow(|keys| keys.contains(&k.vkCode)) {
                    return 1;
                }
                // lock keys are exempt: eaten here, Scroll/Caps/Num Lock never toggles (#2936)
                if SWALLOWED_WIN.load(Relaxed) != 0 && !sc::is_modifier_vk(k.vkCode) && !is_lock_key(k.vkCode) {
                    SWALLOWED_KEYS.with_borrow_mut(|keys| keys.push(k.vkCode));
                    return 1; // prevent unhandled Win+key (e.g. Win+Tab, Win+G) from leaking a bare key into the game
                }
            }
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

/// The modifiers held as the key `k` comes, as `sc::MOD_*` bits (Alt also from the key's own flag, set before Alt's state is).
pub(super) unsafe fn held_mods(k: &KBDLLHOOKSTRUCT) -> u32 {
    let held = |vk: u16| GetAsyncKeyState(vk as i32) < 0;
    (if held(VK_MENU) || k.flags & LLKHF_ALTDOWN != 0 { sc::MOD_ALT } else { 0 }) | (if held(VK_CONTROL) { sc::MOD_CONTROL } else { 0 }) | (if held(VK_SHIFT) { sc::MOD_SHIFT } else { 0 }) | (if held(VK_LWIN) || held(VK_RWIN) || WIN_DOWN.load(Relaxed) != 0 { sc::MOD_WIN } else { 0 })
}

/// Serializes tests that mutate the hook's process-wide atomics.
#[cfg(test)]
pub(crate) static HOOK_GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());
