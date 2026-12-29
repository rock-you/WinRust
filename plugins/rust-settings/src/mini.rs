//! Compact launcher for the same pages and the same top-level window as Settings.
use super::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::time::Instant;

mod corners;
mod layout;
mod paint;
mod window;
mod input;
mod motion;
use layout::*;

const EXIT: usize = PAGE_KEYS.len();
const FULL: usize = EXIT + 1;
const N: usize = FULL + 1;
const SHOW_ALL: usize = N; // context-menu command, never a focusable cell
const REOPEN: u32 = WM_APP + 0x513;
const SHORTCUT: u32 = WM_APP + 0x514;
const COPY_APP_SEARCH: usize = 0x5752_4150;
const PROP: &str = "WinRust.Settings.Mini.v2";

#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
struct Prefs { hide_all: bool, hide_button: bool, mini: bool }

impl Prefs {
    fn parse(s: &str) -> Self {
        let has = |v| s.lines().any(|l| l.trim_start_matches('\u{feff}').trim() == v);
        // Both legacy layouts now open the same list. Keep an explicit overview selection.
        Self {
            hide_all: has("hide-all"),
            hide_button: has("hide-mini-button"),
            mini: (has("list") || has("grid")) && !has("full"),
        }
    }
    fn encode(self) -> String {
        let mut s = format!("list\nhidden\n{}\n", if self.mini {"mini"} else {"full"});
        if self.hide_all { s.push_str("hide-all\n"); }
        if self.hide_button { s.push_str("hide-mini-button\n"); }
        s
    }
}

thread_local! {
    static PREF: Cell<Prefs> = Cell::new(Prefs::default());
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static BACK: Cell<bool> = const { Cell::new(false) };
    static SAVED: Cell<Option<(WINDOWPLACEMENT,RECT)>> = const { Cell::new(None) };
    static POS: Cell<Option<(i32,i32)>> = const { Cell::new(None) };
    static KEY: Cell<Option<usize>> = const { Cell::new(None) };
    static LAST: Cell<Option<(i32,i32)>> = const { Cell::new(None) };
    static PRESS: Cell<Option<usize>> = const { Cell::new(None) };
    static DISPLAY_DIRTY: Cell<bool> = const { Cell::new(false) };
    static SWITCHING: Cell<bool> = const { Cell::new(false) };
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("WinRust").join("settings-view.txt"))
}

pub(crate) fn load() -> bool {
    if let Some(s) = path().and_then(|p| std::fs::read_to_string(p).ok()) {
        PREF.set(Prefs::parse(&s));
    }
    PREF.get().mini
}

fn persist(p: Prefs) -> std::io::Result<()> {
    let file = path().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    if let Some(dir) = file.parent() { std::fs::create_dir_all(dir)?; }
    winrust_common::style::write_atomic_bytes(&file, p.encode().as_bytes())
}

fn save(p: Prefs) {
    PREF.set(p);
    let _ = persist(p);
}

pub(crate) fn button_visible() -> bool { !PREF.get().hide_button }

pub(crate) fn toggle_button() {
    let p = PREF.get();
    let next = Prefs { hide_button: !p.hide_button, ..p };
    if persist(next).is_ok() {
        PREF.set(next);
        APP.with_borrow_mut(|a| a.nav_hover = None);
    } else {
        note(t!("Не удалось сохранить вид настроек.", "Could not save the Settings view.", ar: "تعذّر حفظ طريقة عرض الإعدادات.", ja: "設定の表示を保存できませんでした。", pt: "Não foi possível salvar a exibição das Configurações.", zh: "无法保存设置视图。", es: "No se pudo guardar la vista de Configuración.", de: "Die Einstellungsansicht konnte nicht gespeichert werden.", fr: "Impossible d’enregistrer la vue des paramètres.", tr: "Ayarlar görünümü kaydedilemedi.", tw: "無法儲存設定檢視。", ko: "설정 보기를 저장하지 못했습니다.", uk: "Не вдалося зберегти вигляд налаштувань.", pl: "Nie udało się zapisać widoku Ustawień.").into());
    }
}

pub(crate) fn active() -> bool { ACTIVE.get() }
pub(crate) fn forget_back() { BACK.set(false); }
// Opening the full overview again should not enumerate every monitor mode.
// The Display page may have changed the selected monitor since the last overview.
pub(crate) fn reuse_display() -> bool { active() && !DISPLAY_DIRTY.take() }
pub(crate) fn back() -> bool { BACK.get() }
pub(crate) unsafe fn enter(hwnd: HWND) { unsafe { window::collapse(hwnd, true); } }
pub(crate) unsafe fn restore_mini(hwnd: HWND) { unsafe { window::collapse(hwnd, false); } }

pub(crate) unsafe fn startup(hwnd: HWND, show: SHOW_WINDOW_CMD) {
    unsafe { restore_mini(hwnd); }
    if show == SW_SHOWMAXIMIZED {
        if let Some((mut wp, client)) = SAVED.get() {
            wp.showCmd = SW_SHOWMAXIMIZED as u32;
            SAVED.set(Some((wp, client)));
        }
    }
}

pub(crate) unsafe fn register(hwnd: HWND) {
    unsafe { SetPropW(hwnd, wide(PROP).as_ptr(), 1isize as _); }
}

/// A second launch only focuses the window and restarts the pulse. Page links
/// carry an index, never an address in another process.
pub(crate) unsafe fn reuse(old: HWND, page: Option<usize>, app_query: Option<&str>) -> bool {
    unsafe {
        let ours = !GetPropW(old,wide(PROP).as_ptr()).is_null();
        if !ours && page.is_some() { return false; }
        if IsIconic(old) != 0 { ShowWindowAsync(old, SW_RESTORE); }
        let popup = GetLastActivePopup(old);
        winrust_common::fg::force(popup);
        if ours && popup == old && IsWindowEnabled(old)!=0 {
            if let Some(q) = app_query.filter(|q| page == Some(APPS_PAGE) && !q.is_empty()) {
                let bytes = q.as_bytes();
                if let Ok(cb) = u32::try_from(bytes.len()) {
                    let cds = windows_sys::Win32::System::DataExchange::COPYDATASTRUCT {
                        dwData: COPY_APP_SEARCH,
                        cbData: cb,
                        lpData: bytes.as_ptr() as *mut _,
                    };
                    let mut res = 0usize;
                    if SendMessageTimeoutW(old, WM_COPYDATA, 0, (&raw const cds) as LPARAM, SMTO_ABORTIFHUNG | SMTO_NORMAL, 1000, &mut res) != 0 && res != 0 {
                        return true;
                    }
                }
            }
            PostMessageW(old,REOPEN,page.map_or(0, |p| p+1),0);
        }
        true
    }
}

fn view_shortcut(own_focus: bool, ctrl: bool, other_modifiers: bool) -> bool {
    own_focus && ctrl && !other_modifiers
}

pub(crate) unsafe fn shortcut(hwnd: HWND, m: &MSG) -> bool {
    unsafe {
        if m.message != WM_KEYDOWN || m.wParam != VK_M as usize { return false; }
        // Leave child edit controls and AltGr (Ctrl+Alt) combinations alone.
        let down = |vk: u16| GetKeyState(vk as i32) < 0;
        if !view_shortcut(m.hwnd == hwnd, down(VK_CONTROL), [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].into_iter().any(down)) {
            return false;
        }
        if m.lParam & (1<<30) == 0 { PostMessageW(hwnd,SHORTCUT,0,0); }
        true
    }
}

pub(crate) unsafe fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    unsafe {
        match msg {
            REOPEN => {
                if wp > 0 && wp <= PAGE_KEYS.len() && window::can_switch(hwnd) {
                    if active() {
                        window::expand(hwnd, Some(wp-1));
                    } else if APP.with_borrow(|a| a.home || a.page != wp-1) {
                        sidebar::close_search(hwnd);
                        goto(hwnd,wp-1);
                    }
                }
                if IsIconic(hwnd)==0 && IsWindowVisible(hwnd)!=0 { motion::pulse(hwnd); }
                return Some(0);
            }
            WM_COPYDATA if lp != 0 => {
                let cds = std::ptr::read_unaligned(lp as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT);
                if cds.dwData == COPY_APP_SEARCH {
                    if !cds.lpData.is_null() && cds.cbData > 0 && cds.cbData <= 1024 && window::can_switch(hwnd) {
                        let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                        if let Some(q) = std::str::from_utf8(bytes).ok().map(normalize_app_query).filter(|s| !s.is_empty()) {
                            if active() {
                                window::expand(hwnd, Some(APPS_PAGE));
                            } else if APP.with_borrow(|a| a.home || a.page != APPS_PAGE) {
                                sidebar::close_search(hwnd);
                                goto(hwnd, APPS_PAGE);
                            } else {
                                sidebar::close_search(hwnd);
                                APP.with_borrow_mut(|a| a.apps = None);
                                if GetDlgItem(hwnd, APP_SEARCH).is_null() {
                                    open_app_search(hwnd);
                                }
                                ext::read_programs(ping);
                            }
                            apply_app_query(hwnd, &q);
                            if IsIconic(hwnd)==0 && IsWindowVisible(hwnd)!=0 { motion::pulse(hwnd); }
                            return Some(1);
                        }
                    }
                    return Some(0);
                }
            }
            SHORTCUT => {
                if active() { window::expand(hwnd,None); } else { enter(hwnd); }
                return Some(0);
            }
            WM_DESTROY => {
                paint::release();
                RemovePropW(hwnd,wide(PROP).as_ptr());
            }
            WM_WINDOWPOSCHANGING if SWITCHING.get() && lp!=0 => {
                let pos=&mut *(lp as *mut WINDOWPOS);
                pos.flags |= SWP_NOREDRAW | SWP_NOCOPYBITS;
                if pos.flags & SWP_NOSIZE==0 { pos.flags |= SWP_FRAMECHANGED; }
            }
            WM_SIZE if !SWITCHING.get() && !paint::presenting() => paint::invalidate(),
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DEVICECHANGE => {
                DISPLAY_DIRTY.set(true);
                paint::invalidate();
            }
            WM_THEMECHANGED => paint::invalidate(),
            _ if msg == winrust_common::style::msg() => paint::invalidate(),
            _ => {}
        }
        if !active() { return None; }
        if let Some(v) = input::message(hwnd,msg,wp,lp) { return Some(v); }
        match msg {
            WM_PAINT => paint::panel(hwnd),
            WM_PRINTCLIENT | WM_PRINT if wp!=0 => paint::print(wp as HDC),
            WM_SIZE if paint::presenting() => {}
            WM_ERASEBKGND => return Some(1),
            WM_NCHITTEST => return Some(input::hit_test(hwnd,lp)),
            WM_GETMINMAXINFO | WM_NCCALCSIZE | WM_NCPAINT | WM_NCACTIVATE |
            WM_NCMOUSEMOVE | WM_NCMOUSELEAVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP =>
                return Some(DefWindowProcW(hwnd,msg,wp,lp)),
            WM_NCLBUTTONDBLCLK => {}
            WM_SYSCOMMAND if matches!(wp as u32 & 0xfff0, SC_MAXIMIZE | SC_SIZE) => {}
            WM_SIZE => {
                if !SWITCHING.get() && wp as u32 != SIZE_MINIMIZED { window::round_fallback(hwnd); }
                InvalidateRect(hwnd,null(),0);
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                if !SWITCHING.get() && IsIconic(hwnd)==0 { window::resize(hwnd); }
            }
            WM_TIMER if wp==2 || wp==FILL_TIMER => {}
            WM_REFRESH => {
                // Keep asynchronous results, without rebuilding a hidden overview.
                if let Some(note) = bt::take_note() {
                    APP.with_borrow_mut(|a| a.msg=Some(note));
                    SetTimer(hwnd,MSG_TIMER,MSG_MS,None);
                }
                stale();
            }
            overview::WM_SNAP => { overview::take(false); }
            WM_NAV_KEY | WM_EDIT_KEY => {}
            WM_EXITSIZEMOVE => {
                paint::invalidate(); // also refresh the rate after moving between monitors
                InvalidateRect(hwnd,null(),0);
            }
            _ => return None,
        }
        Some(0)
    }
}

pub(crate) use motion::flash;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_preferences_and_explicit_large_mode() {
        assert!(!Prefs::parse("").mini);
        assert!(!Prefs::parse("list\nhidden\nfull\nhide-all\n").hide_button);
        for hide_all in [true,false] {
            for mini in [true,false] {
                for hide_button in [true,false] {
                    let p = Prefs { hide_all, hide_button, mini };
                    assert_eq!(Prefs::parse(&p.encode()), p);
                }
            }
        }
        assert!(Prefs::parse("list\r\nhidden\r\n").mini);
        assert!(Prefs::parse("grid\nvisible\nmini\n").mini);
        assert!(!Prefs::parse("grid\nhidden\nfull\n").mini);
    }

    #[test]
    fn ctrl_m_is_local_and_never_steals_text_input() {
        assert!(view_shortcut(true, true, false));
        assert!(!view_shortcut(false, true, false));
        assert!(!view_shortcut(true, false, false));
        assert!(!view_shortcut(true, true, true));
    }
}
