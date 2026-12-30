//! topbar: layout structs, drag/slide state, shell hook helpers, and attention blink state.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(crate) const SW_CLIP_TIMER: usize = 9;


pub(crate) struct WorkFit {
    pub(crate) mon: HMONITOR,
    pub(crate) screen: RECT,
    pub(crate) old: RECT,
    pub(crate) want: RECT,
    pub(crate) refit_all: bool,
}

// ---------- data: windows, pins, tray apps, volume, wifi, battery ----------


pub(crate) use app_icon::APP_ICON_SIZES;


thread_local! {
    pub(crate) static PRIMARY_N: Cell<usize> = const { Cell::new(usize::MAX) };
}

pub(crate) const META_TTL: u64 = 4000;

// ---------- layout / hit-testing ----------

// ---------- Restart and Shut down on the bar (#173): one pill between the system group and the clock ----------

pub(crate) struct Layout {
    pub(crate) gear_x: i32,  // Style/Bar settings gear: far left normally, or right of Start when start_left is on
    pub(crate) start_x: i32, // Start (Windows) button: far left corner when start_left is on, or in the main group
    pub(crate) x0: i32,      // first slot of the main group: Search, Task View, then Start (unless start_left) and apps
    pub(crate) bw: i32,
    pub(crate) gap: i32,
    pub(crate) power: (i32, i32),
    pub(crate) apps: (i32, i32),
    pub(crate) sys: (i32, i32),
    pub(crate) lead: i32, // how many slots the row gives to search and Task View
    pub(crate) wid: (i32, i32), // the mods' widgets, between the tray icons and the system group
    pub(crate) clock: (i32, i32),
    pub(crate) showdesk_x: i32, // the corner stays at the edge even when a player sits after the clock
    pub(crate) btn_x: Vec<i32>,
    pub(crate) btn_w: Vec<i32>,
    pub(crate) edge: bool, // the row starts at the bar's start end: the first button sits next to the screen edge
}

impl Layout {
    pub(crate) fn btn_pos(&self, i: i32) -> i32 {
        if i == 0 {
            self.start_x
        } else if let Some(&x) = self.btn_x.get(i as usize) {
            x
        } else {
            self.x0 + (i + self.lead - i32::from(i18n::style::start_left())) * (self.bw + self.gap)
        }
    }

    pub(crate) fn btn_width(&self, i: i32) -> i32 {
        self.btn_w.get(i as usize).copied().unwrap_or(self.bw)
    }

    /// Where a lead button (search, Task View) starts; None when it is hidden.
    pub(crate) fn lead_pos(&self, key: i32) -> Option<i32> {
        let first = opt(Opt::StartFirst) != 0 && !i18n::style::start_left();
        lead_keys().iter().position(|&k| k == key).map(|i| self.x0 + (i as i32 + first as i32) * (self.bw + self.gap))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum DragButton { Pin(Vec<u16>), Window(isize) }
pub(crate) struct ButtonDrag { pub(crate) button: DragButton, pub(crate) new_instance: bool, pub(crate) start_x: i32, pub(crate) start_y: i32, pub(crate) moved: bool, pub(crate) grab: i32, pub(crate) cur_x: i32 } // grab: where on the button it was taken
thread_local! { pub(crate) static BUTTON_DRAG: RefCell<Option<ButtonDrag>> = const { RefCell::new(None) }; }
thread_local! { pub(crate) static TRAY_DRAG: RefCell<Option<String>> = const { RefCell::new(None) }; } // the tray icon held down

/// The key of the tray icon kept on the bar that hit `h` is, None for anything else (the chevron too).
pub(crate) fn tray_key(h: i32) -> Option<String> {
    let slot = usize::try_from(h - TAPP).ok().filter(|s| (1..100).contains(s))?;
    bar_idx().get(slot - 1).and_then(|&i| TAPPS.with_borrow(|t| t.get(i).map(|x| x.key.clone())))
}
// where each button was last drawn (x), so one that changed slot glides there instead of jumping (Windows-style reorder)
thread_local! { pub(crate) static SLIDE: RefCell<Vec<(DragButton, f32)>> = const { RefCell::new(Vec::new()) }; }

// ---------- animation ----------


thread_local! {
    pub(crate) static FS_LEFT: Cell<u64> = const { Cell::new(0) }; // when Alt+Tab last picked another window than the fullscreen one
}


pub(crate) const CHARGE_STEP_MS: u64 = 600; // charging pulse (4 steps per 2.4 s cycle)

thread_local! {
    pub(crate) static WIN_DIRTY: Cell<bool> = const { Cell::new(false) }; // a window refresh is already scheduled (timer 8)
}


// ITaskbarList3::SetOverlayIcon on the Windows task band. Keep a copy; callers own the original.
pub(crate) const SET_OVERLAY: u32 = WM_USER + 79;
// ITaskbarList3::ThumbBarAddButtons / ThumbBarUpdateButtons / ThumbBarSetImageList on the task band we named in TaskbandHWND (#1813).
pub(crate) const THUMBBAR_ADD: u32 = WM_USER + 76;
pub(crate) const THUMBBAR_UPDATE: u32 = WM_USER + 77;
pub(crate) const THUMBBAR_SET_IMAGELIST: u32 = WM_USER + 78;
// Explorer sends this to the first Shell_TrayWnd (ours) on each touchpad four-finger desktop switch. Answered or not, it must
// arrive: while UIPI dropped it at the elevated bar, the swipe switched nothing (Ctrl+Win+arrows, which skip it, still did).
pub(crate) const DESKTOP_SWIPE: u32 = WM_USER + 449;


thread_local! {
    pub(crate) static FONTS: Cell<[([HFONT; 4], u64); 4]> = const { Cell::new([([null_mut(); 4], 0); 4]) }; // the last four sets, the one in use first: the primary scale and that of a monitor with its own DPI
}

// ---------- input ----------


#[repr(C)]
pub(crate) struct ShellHookInfo {
    pub(crate) hwnd: HWND,
    /// Left, top, right, bottom. The docs say RECT, but Windows carries only these 8 bytes back: of a RECT it took the left
    /// and the top for all four numbers, an impossible button, and minimized without its animation.
    pub(crate) rc: [i16; 4],
}
const _: () = assert!(size_of::<ShellHookInfo>() == 16);

pub(crate) fn hook_rect(rc: RECT) -> [i16; 4] {
    [rc.left, rc.top, rc.right, rc.bottom].map(|v| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
}

pub(crate) const APPCOMMAND_BROWSER_SEARCH: u32 = 5;
pub(crate) const APPCOMMAND_VOLUME_MUTE: u32 = 8;
pub(crate) const APPCOMMAND_VOLUME_DOWN: u32 = 9;
pub(crate) const APPCOMMAND_VOLUME_UP: u32 = 10;
pub(crate) const APPCOMMAND_MEDIA_NEXTTRACK: u32 = 11;
pub(crate) const APPCOMMAND_MEDIA_PREVIOUSTRACK: u32 = 12;
pub(crate) const APPCOMMAND_MEDIA_STOP: u32 = 13;
pub(crate) const APPCOMMAND_MEDIA_PLAY_PAUSE: u32 = 14;
pub(crate) const APPCOMMAND_LAUNCH_MAIL: u32 = 15;
pub(crate) const APPCOMMAND_LAUNCH_APP1: u32 = 17;
pub(crate) const APPCOMMAND_LAUNCH_APP2: u32 = 18;
pub(crate) const APPCOMMAND_MEDIA_PLAY: u32 = 46;
pub(crate) const APPCOMMAND_MEDIA_PAUSE: u32 = 47;

/// HSHELL_GETMINRECT: a window is minimizing / restoring and asks where its taskbar button is: the shrink animation
/// flies there instead of to the bottom left corner of the screen.
/// `info` comes from any sender (the message is let past UIPI), so it is never dereferenced: Read/WriteProcessMemory on
/// ourselves fail instead of crashing, and nothing is written unless the struct holds a live window.
pub(crate) unsafe fn min_rect(info: usize, bar: HWND) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
    let me = windows_sys::Win32::System::Threading::GetCurrentProcess();
    let mut got: ShellHookInfo = zeroed();
    if ReadProcessMemory(me, info as *const _, &mut got as *mut _ as *mut _, size_of::<ShellHookInfo>(), null_mut()) == 0 || IsWindow(got.hwnd) == 0 {
        return false;
    }
    let (w, l) = (got.hwnd, bar_layout(bar));
    let exe = exe_of(w);
    let i = BTNS.with_borrow(|b| b.iter().position(|b| b.wins.contains(&w)).or_else(|| b.iter().position(|b| !exe.is_empty() && b.wins.first().is_some_and(|&x| exe_of(x) == exe))));
    let (x, bw) = match i {
        Some(i) => (l.btn_pos(i as i32), l.btn_width(i as i32)),
        None => ((l.x0 + l.apps.0) / 2, l.bw), // no button (yet): the middle of the bar
    };
    let rc = if let Some(rc) = i.and_then(|i| second::button_rect(w, i as i32)) {
        rc
    } else if vert() {
        let left = bar_x() + sc(4);
        let x = crate::barmon::top() + x;
        RECT { left, top: x, right: left + bar_h() - sc(8), bottom: x + bw }
    } else {
        let (top, x) = (bar_top() + sc(4), x + bar_x_w().0);
        RECT { left: x, top, right: x + bw, bottom: top + bar_h() - sc(8) }
    };
    let rc = hook_rect(rc);
    let to = info.wrapping_add(std::mem::offset_of!(ShellHookInfo, rc));
    WriteProcessMemory(me, to as *const _, &rc as *const _ as *const _, size_of_val(&rc), null_mut()) != 0
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NetRightClick {
    WifiFlyout,
    SettingsMenu,
}

pub(crate) fn net_right_click(has_wifi: bool) -> NetRightClick {
    if has_wifi { NetRightClick::WifiFlyout } else { NetRightClick::SettingsMenu }
}

/// Screen coordinate along the bar's main axis for a client-area click `(x, y)` on the primary bar.
pub(crate) fn bar_click_axis(vertical: bool, bar_x: i32, x: i32, y: i32) -> i32 {
    if vertical { y } else { bar_x + x }
}

/// Screen x of the middle of a bar element, for its tooltip and menus.
pub(crate) unsafe fn tip_cx(l: &Layout, h: i32) -> i32 {
    // along the bar: screen x for a bottom bar, screen y for a side bar
    (if vert() { crate::barmon::top() } else { bar_x_w().0 }) + match h {
        GEAR => l.gear_x + sc(GEAR_X.1 / 2),
        TRASH => l.lead_pos(h).unwrap_or(l.x0) + l.bw / 2,
        TOOLS => l.lead_pos(h).unwrap_or(l.x0) + l.bw / 2,
        SEARCH | TASKVIEW if mac_dock() => mac::lead_cx(h),
        BELL => mac::bell_x(l) + mac::bell_w() / 2,
        SEARCH | TASKVIEW => l.lead_pos(h).unwrap_or(l.x0) + l.bw / 2,
        CLOCK => (l.clock.0 + l.clock.1) / 2,
        SHOWDESK if win7() && !vert() => l.showdesk_x + sc(showdesk_w() / 2),
        SHOWDESK => l.showdesk_x + sc(3),
        POW_R | POW_S | POW_H | KEYB => l.power.0 + power_keys().iter().position(|&k| k == h).unwrap_or(0) as i32 * sc(32) + sc(16),
        CPU_METER => l.wid.0 + widgets::meter_width() / 2,
        LANG | WIFI_I | VOL_I | BAT_I => l.sys.0 + system_center(h),
        DEV_I if mac_dock() => {
            let st = mac::status().0;
            l.sys.0 + (st.dev_cut + st.w) / 2
        }
        DEV_I => l.sys.1 - sc(tray_grid::metrics().end + dev_slot() * devbat::list().len() as i32) / 2,
        t if (TAPP..TAPP + 100).contains(&t) => tray::tip_center(l.apps.0, t),
        i => l.btn_pos(i) + l.btn_width(i) / 2,
    }
}

pub(crate) unsafe fn bar_layout(hwnd: HWND) -> Layout {
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    client_layout(r)
}

/// Registers the bar as an appbar with explorer (again after explorer restarts: its list starts empty).
pub(crate) unsafe fn appbar_new(hwnd: HWND) {
    OWN_APPBAR.store(hwnd as isize, Relaxed); // before ABM_NEW: without Explorer the message loops back before BAR is stored
    if !placement::explorer_appbar::enabled() {
        let mut ab = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, uCallbackMessage: CALLBACK, ..zeroed() };
        SHAppBarMessage(ABM_NEW, &mut ab);
    }
    LAST_APPBAR.set((u32::MAX, 0, 0, 0, 0));
    taskbar::note_explorer(tray()[0]);
    watch_explorer(hwnd, EXP_TRAY.get());
}

pub(crate) const ATTENTION_CHANGED: u32 = WM_APP + 38;

pub(crate) fn attention_mode() -> attention::Mode {
    if quiet::on() { attention::Mode::Off } else { attention::Mode::from_opt(opt(Opt::Attention)) }
}

pub(crate) fn flash_phase() -> bool { attention_mode().lit(FLASH_ON.get()) }

/// Keep the bar up through both phases of a blink, only where the flashing button is shown.
pub(crate) fn attention_on_bar(mon: isize) -> bool {
    FLASH.with_borrow(|f| !f.is_empty()) && attention_mode() != attention::Mode::Off
        && BTNS.with_borrow(|buttons| buttons.iter().any(|b| b.mon == mon && !b.wins.is_empty() && flashing_in(&b.wins)))
}

pub(crate) fn blink_pending() -> bool {
    attention_mode().needs_timer(FLASH.with_borrow(|f| !f.is_empty()))
}

pub(crate) unsafe fn redraw_attention(hwnd: HWND) {
    InvalidateRect(hwnd, null(), 0);
    second::invalidate();
    let fly = TRAYFLY.get();
    if !fly.is_null() { InvalidateRect(fly, null(), 0); }
    let pv = thumbs::PVWND.get();
    if !pv.is_null() && IsWindowVisible(pv) != 0 { InvalidateRect(pv, null(), 0); }
}

pub(crate) unsafe fn sync_attention(hwnd: HWND) {
    FLASH_ON.set(true);
    if blink_pending() {
        SetTimer(hwnd, FLASH_TIMER, 500, None);
    } else {
        KillTimer(hwnd, FLASH_TIMER);
    }
    redraw_attention(hwnd);
}

/// PID of a window; 0 when it is gone.
pub(crate) unsafe fn pid_of(w: HWND) -> u32 {
    let mut pid = 0u32;
    GetWindowThreadProcessId(w, &mut pid);
    pid
}

/// Any of `wins` is (a) listed as flashing, or (b) belongs to a process that has a flashing window.
/// (b) is what makes tray-only apps like WeChat flash their button: the window that calls
/// FlashWindowEx is hidden (closed to the tray), so it is not in the bar's window list, but the
/// chat windows the app keeps open are (#129).
pub(crate) fn flashing_in(wins: &[HWND]) -> bool {
    FLASH.with_borrow(|f| {
        f.iter().any(|&w| {
            wins.contains(&w) || {
                let pw = unsafe { pid_of(w) };
                pw != 0 && wins.iter().any(|&x| unsafe { pid_of(x) } == pw)
            }
        })
    })
}

/// A tray icon (by index into TAPPS) flashes when its owning process has a flashing window.
pub(crate) fn tray_flashing(ix: usize) -> bool {
    let pid = TAPPS.with_borrow(|t| t.get(ix).map_or(0, |ti| unsafe { pid_of(ti.hwnd) }));
    pid != 0 && FLASH.with_borrow(|f| f.iter().any(|&w| unsafe { pid_of(w) } == pid))
}
