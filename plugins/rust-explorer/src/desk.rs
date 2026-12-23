//! The desktop's own logic: icons stay where the user puts them (positions saved per name), dropping one onto a folder
//! icon moves it into the folder, and a host window for Wallpaper Engine (it draws behind the icons).
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::{cell::Cell, collections::{HashMap, HashSet}};
use windows_sys::Win32::{Foundation::SYSTEMTIME, Graphics::Gdi::{BeginPaint, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, HDC, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, RoundRect, ScreenToClient, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, TextOutW, TRANSPARENT, DT_CENTER, DT_END_ELLIPSIS, DT_SINGLELINE, DT_TOP, DT_VCENTER}, System::SystemInformation::GetLocalTime};

pub const SPAWN_WORKERW: u32 = 0x052C; // what wallpaper apps send to "Progman" to get a window behind the icons

thread_local! {
    static DRAG_FROM: Cell<Option<(i32, i32)>> = const { Cell::new(None) }; // our own icon drag: where it started (list coords)
    static DROP_AT: Cell<Option<(i32, i32)>> = const { Cell::new(None) }; // ...and where it was dropped (screen coords)
    static WORKERW: Cell<isize> = const { Cell::new(0) };
}

/// The live-wallpaper window follows the desktop's size (monitors added, removed or resized).
pub unsafe fn size_workerw(cw: i32, ch: i32) {
    let ww = WORKERW.get() as HWND;
    if !ww.is_null() && IsWindow(ww) != 0 {
        MoveWindow(ww, 0, 0, cw, ch, 1);
    }
}

pub fn pos_file() -> PathBuf {
    PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\desktop-icons.txt")
}

/// The list's own flow places fresh items from its top-left — the virtual screen's corner, which is on the secondary
/// monitor when one sits left of the primary — so a first fill lands there, and at the screen's edges the labels get
/// cut. The shell fills the list asynchronously (after this window's own relayout), so once it is fully loaded, put
/// every icon on its saved cell (primary area first) — exactly the saved arrangement, so dragging is never fought.
pub fn snap_when_filled(list: HWND) {
    static SNAPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SNAPPED.load(std::sync::atomic::Ordering::Relaxed) { return; }
    let n = names().len();
    if n == 0 || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != n { return; }
    SNAPPED.store(true, std::sync::atomic::Ordering::Relaxed);
    relayout(list);
}

/// Saved icon positions: name -> (x, y), from the top left of the primary monitor's icon area.
fn saved() -> HashMap<String, (i32, i32)> {
    fs::read_to_string(pos_file()).unwrap_or_default().lines().filter_map(|l| {
        let mut p = l.splitn(3, '\t');
        Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.to_string()))
    }).map(|(x, y, n): (i32, i32, String)| (n, (x, y))).collect()
}

fn names() -> Vec<String> { ST.with_borrow(|st| st.p().rows.iter().map(|r| r.name.clone()).collect()) }

/// The primary monitor's icon area starts at the list's own client origin: place_desk_list anchors the
/// narrowed list exactly there, so every position is already a list pixel. (This used to add the virtual
/// screen's corner back in — right while the list stopped spanning it — which double-offset the whole
/// grid: saved cells meant for the secondary rendered on the primary's right edge, over the calendar card.)
fn origin() -> (i32, i32) { (0, 0) }

fn pos(list: HWND, i: usize) -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    put(list, LVM_GETITEMPOSITION, i, &mut p as *mut _ as isize);
    let o = origin();
    (p.x - o.0, p.y - o.1)
}

fn set_pos(list: HWND, i: usize, (x, y): (i32, i32)) {
    let o = origin();
    let p = POINT { x: x + o.0, y: y + o.1 };
    put(list, LVM_SETITEMPOSITION32, i, &p as *const _ as isize);
}

/// Writes every icon's position (after a move or a fresh layout).
pub fn save(list: HWND) {
    let lines: String = names().iter().enumerate().map(|(i, n)| { let (x, y) = pos(list, i); format!("{x}\t{y}\t{n}\n") }).collect();
    let f = pos_file();
    let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
    let _ = fs::write(f, lines);
}

/// The work area of the monitor at `m`; both in desktop window coordinates, (vx, vy) = the virtual screen's corner.
fn work_area(m: RECT, (vx, vy): (i32, i32)) -> RECT {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
    let screen = RECT { left: m.left + vx, top: m.top + vy, right: m.right + vx, bottom: m.bottom + vy };
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(MonitorFromRect(&screen, MONITOR_DEFAULTTONEAREST), &mut mi) } == 0 { return m; }
    let r = mi.rcWork;
    RECT { left: r.left - vx, top: r.top - vy, right: r.right - vx, bottom: r.bottom - vy }
}

/// The icon grid: cell size, and the cells that lie wholly on a monitor, in the order new icons take them.
struct Grid { cx: i32, cy: i32, cells: Vec<(i32, i32)> }

impl Grid {
    fn of(list: HWND) -> Grid {
        let s = put(list, LVM_GETITEMSPACING, 0, 0) as u32;
        let (cx, cy) = (((s & 0xFFFF) as i32).max(1), ((s >> 16) as i32).max(1));
        let (vx, vy, ..) = virt();
        let o = origin();
        let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        // the primary monitor first, without the bar's strips; of the others their work area (topbar has a bar there too)
        let (l, r) = desk_sides();
        let mut areas = vec![(0, 0, sw - l - r, sh - desk_top() - desk_bottom())];
        areas.extend(super::wall::monitors(vx, vy).iter().filter(|m| (m.left, m.top) != (-vx, -vy)).map(|m| {
            let w = work_area(*m, (vx, vy));
            (w.left - o.0, w.top - o.1, w.right - o.0, w.bottom - o.1)
        }));
        Grid::new(cx, cy, &areas)
    }
    /// `areas`: (left, top, right, bottom), the primary one first.
    fn new(cx: i32, cy: i32, areas: &[(i32, i32, i32, i32)]) -> Grid {
        let mut cells = vec![];
        for &(l, t, r, b) in areas {
            for c in (l + cx - 1).div_euclid(cx)..r.div_euclid(cx) {
                cells.extend(((t + cy - 1).div_euclid(cy)..b.div_euclid(cy)).map(|row| (c, row)));
            }
        }
        Grid { cx, cy, cells }
    }
    fn nearest(&self, (x, y): (i32, i32)) -> (i32, i32) { ((x + self.cx / 2).div_euclid(self.cx), (y + self.cy / 2).div_euclid(self.cy)) }
    /// Nearest cell to a position; None if it is on no monitor (one was unplugged or got smaller).
    fn cell(&self, p: (i32, i32)) -> Option<(i32, i32)> {
        Some(self.nearest(p)).filter(|c| self.cells.contains(c))
    }
    fn at(&self, (c, r): (i32, i32)) -> (i32, i32) { (c * self.cx, r * self.cy) }
    /// Free cell nearest to `want`; with no wish the first free one going down the columns, like Windows.
    fn free(&self, taken: &HashSet<(i32, i32)>, want: Option<(i32, i32)>) -> (i32, i32) {
        let mut all = self.cells.iter().copied().filter(|c| !taken.contains(c));
        match want {
            Some((wc, wr)) => all.min_by_key(|&(c, r)| (c - wc).pow(2) + (r - wr).pow(2)),
            None => all.next(),
        }
        .unwrap_or((0, 0))
    }
}

/// Fills the (non-virtual) desktop list with `n` rows and puts every icon on its saved cell, new ones on free cells.
pub fn fill(list: HWND, n: usize) {
    for i in 0..n {
        let mut it: LVITEMW = unsafe { std::mem::zeroed() };
        it.mask = LVIF_TEXT | LVIF_IMAGE;
        it.iItem = i as i32;
        it.pszText = usize::MAX as *mut u16; // LPSTR_TEXTCALLBACKW: text and icon come from LVN_GETDISPINFO
        it.iImage = -1; // I_IMAGECALLBACK
        put(list, LVM_INSERTITEMW, 0, &it as *const _ as isize);
    }
    relayout(list);
    unsafe { desk_alpha::request_render(list) };
}

/// The grid cells under the built-in calendar card: its spot is reserved, icons sit beside it, not under it.
/// The card is drawn in desktop-window client px, the grid in list px — the list's own rect bridges them.
fn card_cells(list: HWND, g: &Grid) -> HashSet<(i32, i32)> {
    let rct = calendar_rect();
    let mut wr: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(list, &mut wr) };
    let (vx, vy, ..) = virt(); // desktop-client = screen - (vx, vy); list px = screen - the list's corner
    let (dx, dy) = (rct.left + vx - wr.left, rct.top + vy - wr.top);
    g.cells.iter().copied().filter(|&(c, r)| {
        let (x, y) = g.at((c, r));
        x < dx + rct.right - rct.left && x + g.cx > dx && y < dy + rct.bottom - rct.top && y + g.cy > dy
    }).collect()
}

pub fn relayout(list: HWND) {
    let names = names();
    // not filled yet: saving now would wipe the saved positions
    if names.is_empty() || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != names.len() { return; }
    let (g, old) = (Grid::of(list), saved());
    let mut taken = card_cells(list, &g); // icons whose saved cell is under the card move beside it
    let mut later: Vec<(usize, Option<(i32, i32)>)> = vec![];
    for (i, name) in names.iter().enumerate() {
        let want = old.get(name).map(|&p| g.nearest(p));
        match old.get(name).and_then(|&p| g.cell(p)).filter(|c| !taken.contains(c)) {
            Some(c) => { taken.insert(c); set_pos(list, i, g.at(c)); }
            None => later.push((i, want)), // a displaced icon takes the free cell nearest where it was
        }
    }
    // a screen not settled yet (boot) must not overwrite the saved layout (#288)
    let only_new = !later.is_empty() && later.iter().all(|&(i, _)| !old.contains_key(&names[i]));
    for (i, want) in later {
        // want may itself be a card cell: free() then gives the free cell nearest where the icon lived
        let c = g.free(&taken, want);
        taken.insert(c);
        set_pos(list, i, g.at(c));
    }
    if only_new { save(list); }
    unsafe { desk_alpha::request_render(list) };
}

// ---------- moving icons ----------

/// Our own drag of desktop icons starts (`from` in list coordinates).
pub fn drag_start(from: (i32, i32)) { DRAG_FROM.set(Some(from)); DROP_AT.set(None); }
/// Moves icons that OLE cannot drag: waits for the button, then places them.
pub fn drag_icon(h: HWND, list: HWND) {
    let first = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
    let sys_idx = ST.with_borrow_mut(|st| {
        let dir = st.p().dir.clone();
        let r = st.pm().rows.get_mut(usize::try_from(first).ok()?)?;
        if r.icon < 0 { r.icon = icon_of(&dir.join(&r.name), r.dir); }
        Some(r.icon)
    }).unwrap_or(-1);
    unsafe {
        SetCapture(h as _);
        let mut m: MSG = std::mem::zeroed();
        while std::ptr::eq(GetCapture(), h) && GetMessageW(&mut m, 0 as _, 0, 0) > 0 {
            if m.message == WM_LBUTTONUP { break; }
            if m.message == WM_MOUSEMOVE && sys_idx >= 0 {
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt); ScreenToClient(list, &mut pt);
                desk_alpha::set_drag_ghost(list, Some((sys_idx, pt.x, pt.y)));
            }
            DispatchMessageW(&m);
        }
        ReleaseCapture();
        desk_alpha::set_drag_ghost(list, None);
    }
    drag_end(h, list);
}
pub fn dragging() -> bool { DRAG_FROM.get().is_some() }
/// Called by the drop target: the drag ended on the desktop itself at screen point `at`.
pub fn dropped_here(at: (i32, i32)) { DROP_AT.set(Some(at)); }

/// After the drag: on a folder icon (not one of the dragged) the selection moves into that folder; anywhere else the
/// icons move by the drag distance, snapped to the grid, each to the nearest free cell. true = handled here.
pub fn drag_end(h: HWND, list: HWND) -> bool {
    let Some(from) = DRAG_FROM.take() else { return false };
    // normally our drop target recorded where it ended; over a live wallpaper OLE never reaches it (the wallpaper window of
    // another process is under the pointer), so then: the pointer is over our desktop window = the drop was on the desktop
    let at = DROP_AT.take().or_else(|| unsafe {
        let mut c = POINT { x: 0, y: 0 };
        GetCursorPos(&mut c);
        (GetAncestor(WindowFromPoint(c), GA_ROOT) == h).then_some((c.x, c.y))
    });
    let Some(at) = at else { return false };
    let mut pt = POINT { x: at.0, y: at.1 };
    unsafe { ScreenToClient(list, &mut pt) };
    let (_, dir, paths) = selected();
    let mut sel = vec![];
    let mut i = -1isize;
    loop {
        i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
        if i < 0 { break; }
        sel.push(i as usize);
    }
    // onto a folder icon
    let mut ht: LVHITTESTINFO = unsafe { std::mem::zeroed() };
    ht.pt = pt;
    let tgt = put(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize);
    if tgt >= 0 && !sel.contains(&(tgt as usize)) {
        let target = ST.with_borrow(|st| st.p().rows.get(tgt as usize).filter(|r| r.dir || r.name == BIN).map(|r| st.p().dir.join(&r.name)));
        if let Some(t) = target.filter(|_| !paths.is_empty()) {
            let op = if is_bin(&t) { sh::Op::Delete } else { sh::Op::Move }; // onto the Recycle Bin icon: into the bin
            let _ = sh::fileop(h as _, op, &paths, &t);
            let _ = dir;
            unsafe { PostMessageW(h, WM_APP, 0, 0) }; // reload: the moved icons are gone from here
            return true;
        }
    }
    let g = Grid::of(list);
    let n = put(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize;
    let mut taken: HashSet<(i32, i32)> = card_cells(list, &g); // a drop on the card slides to the nearest free cell
    taken.extend((0..n).filter(|i| !sel.contains(i)).filter_map(|i| g.cell(pos(list, i))));
    let (dx, dy) = (pt.x - from.0, pt.y - from.1);
    for &i in &sel {
        let (x, y) = pos(list, i);
        // taken, or off every monitor: the nearest free cell
        let c = g.cell((x + dx, y + dy)).filter(|c| !taken.contains(c)).unwrap_or_else(|| g.free(&taken, Some(g.nearest((x + dx, y + dy)))));
        taken.insert(c);
        set_pos(list, i, g.at(c));
    }
    save(list);
    unsafe { desk_alpha::request_render(list) };
    true
}

// ---------- Wallpaper Engine (and other live wallpapers) ----------
//
// They look for the "Progman" window (our desktop's class), send it 0x052C and place their window into the
// "WorkerW" child behind the icons. While WorkerW holds a live wallpaper the icon list switches to a 32-bit
// premultiplied ARGB layered surface (UpdateLayeredWindowIndirect) so icons, shadowed labels, and marquee
// selection composite cleanly without color-key halos or click-through breakage.

pub unsafe fn spawn_workerw(h: HWND) {
    if WORKERW.get() != 0 && IsWindow(WORKERW.get() as HWND) != 0 { SetTimer(h, 9, 150, None); return; }
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(h, &mut r);
    let ww = CreateWindowExW(0, w("WorkerW").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, r.right, r.bottom, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
    SetWindowPos(ww, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); // under the icon list
    WORKERW.set(ww as isize);
    SetTimer(h, 9, 150, None);
}

/// A web wallpaper can consume right clicks when hiding the desktop list exposes WorkerW.
/// Use our otherwise empty DefView as a nearly transparent hit surface, like the live icon list.
/// Only cover wallpaper monitors, leaving smaller interactive widgets and uncovered screens alone.
unsafe fn wallpaper_input(h: HWND, list: HWND, screens: &[RECT], widgets: &[RECT]) {
    use windows_sys::Win32::Graphics::Gdi::{SetWindowRgn};
    let view = FindWindowExW(h, ptr::null_mut(), w("SHELLDLL_DefView").as_ptr(), ptr::null());
    if view.is_null() { return; }
    if screens.is_empty() || GetWindowLongW(list, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
        if IsWindowVisible(view) != 0 { ShowWindow(view, SW_HIDE); }
        return;
    }
    let region = wallpaper_region(screens, widgets);
    if region.is_null() { return; }
    let mut rc = RECT::default();
    GetClientRect(h, &mut rc);
    if SetWindowRgn(view, region, 0) == 0 { DeleteObject(region); return; }
    if SetLayeredWindowAttributes(view, 0, 1, LWA_ALPHA) != 0 {
        SetWindowPos(view, HWND_TOP, 0, 0, rc.right, rc.bottom, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

unsafe fn wallpaper_region(screens: &[RECT], widgets: &[RECT]) -> windows_sys::Win32::Graphics::Gdi::HRGN {
    use windows_sys::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, CreateRectRgnIndirect, DeleteObject, RGN_DIFF, RGN_OR};
    let region = CreateRectRgn(0, 0, 0, 0);
    if region.is_null() { return ptr::null_mut(); }
    for (rects, op) in [(screens, RGN_OR), (widgets, RGN_DIFF)] {
        for r in rects {
            let part = CreateRectRgnIndirect(r);
            if part.is_null() { DeleteObject(region); return ptr::null_mut(); }
            let ok = CombineRgn(region, region, part, op);
            DeleteObject(part);
            if ok == 0 { DeleteObject(region); return ptr::null_mut(); }
        }
    }
    region
}

unsafe fn web_wallpaper(child: HWND) -> bool {
    // Wallpaper Engine's native DX11 scene already forwards context menus. Its Chromium child consumes them.
    let mut class = [0u16; 64];
    let len = GetClassNameW(child, class.as_mut_ptr(), class.len() as i32) as usize;
    class[..len].iter().copied().eq("WPEDesktopCEFWindow".encode_utf16())
}

/// Checks for visible children inside WorkerW and updates live-alpha mode + non-fullscreen widget cutouts.
pub unsafe fn check_live(h: HWND, list: HWND) {
    let ww = WORKERW.get() as HWND;
    let (mut live, mut cutouts, mut screens) = (false, vec![], vec![]);
    if !ww.is_null() && IsWindow(ww) != 0 {
        let (vx, vy, ..) = virt();
        let mons = super::wall::monitors(vx, vy);
        let mut child = GetWindow(ww, GW_CHILD);
        while !child.is_null() {
            if IsWindowVisible(child) != 0 {
                live = true;
                let mut wr: RECT = std::mem::zeroed();
                if GetWindowRect(child, &mut wr) != 0 && wr.right > wr.left && wr.bottom > wr.top {
                    let (mut tl, mut br) = (POINT { x: wr.left, y: wr.top }, POINT { x: wr.right, y: wr.bottom });
                    ScreenToClient(h, &mut tl); ScreenToClient(h, &mut br);
                    let cr = RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y };
                    if !mons.iter().any(|&m| desk_alpha::covers_monitor(cr, m)) { cutouts.push(cr); }
                    else if web_wallpaper(child) { screens.push(cr); }
                }
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    wallpaper_input(h, list, &screens, &cutouts);
    desk_alpha::set_live(h, list, live, cutouts);
}

/// The desktop's static picture background. false = none to paint.
/// The calendar card is NOT drawn here: it lives in its own layered window above the icons (see sync_card) —
/// a paint on this window's surface is not presented while the icon list covers the desktop.
pub unsafe fn erase(dc: HDC, _h: HWND) -> bool {
    let (bmp, cw, ch) = WALL.get();
    if bmp != 0 { wall::paint(dc, bmp, cw, ch); true } else { false }
}

/// Route context-menu keys on the desktop's native list without intercepting the rename editor.
pub unsafe fn context_key(msg: &MSG) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_APPS, VK_F10, VK_SHIFT};
    let down = matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN);
    if !down && !matches!(msg.message, WM_KEYUP | WM_SYSKEYUP) { return false; }
    let vk = msg.wParam as u16;
    if vk != VK_APPS && !(vk == VK_F10 && GetKeyState(VK_SHIFT as i32) < 0) { return false; }

    let list = ST.with_borrow(|st| st.p().list);
    let desktop = GetParent(list);
    if msg.hwnd != list && msg.hwnd != desktop { return false; }
    if down && msg.lParam & (1 << 30) == 0 {
        SendMessageW(desktop, WM_CONTEXTMENU, msg.hwnd as usize, -1);
    }
    true
}

/// The built-in calendar card (with lunar dates): its rect in window-client px (the primary's top-right).
pub fn calendar_rect() -> RECT {
    let (vx, vy, ..) = super::virt();
    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    let (y, m) = (st.wYear as i32, st.wMonth as i32);
    let first = winrust_common::lunar::weekday(y, m, 1) as i32; // 0 = Monday
    let dim = match m {
        2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    let rows = ((first + dim) + 6) / 7;
    let cell_w = ui::sc(62);
    let cell_h = ui::sc(60);
    let pad = ui::sc(16);
    let head = ui::sc(62);
    let wd = ui::sc(28);
    let w = cell_w * 7 + pad * 2;
    let h = head + wd + rows * cell_h + pad;
    let left = -vx + sw - ui::sc(20) - w;
    let top = -vy + desk_top() + ui::sc(20);
    RECT { left, top, right: left + w, bottom: top + h }
}

/// Where the card's translucency setting lives, and what it is: 10..100 %, 85 by default.
pub fn calendar_opacity_file() -> PathBuf { icons_marker().with_file_name("calendar-opacity.txt") }
pub fn calendar_opacity() -> u32 {
    fs::read_to_string(calendar_opacity_file()).ok().and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|v| (10..=100).contains(v)).unwrap_or(85)
}

/// Draws the built-in calendar card into `dc`, a window whose client is `w`×`h`: the month grid, lunar
/// dates under every day, festivals and solar terms. Everything is opaque — the translucency over the
/// wallpaper comes from the card window's layered alpha (see sync_card), never from a blend here: a
/// parent-surface AlphaBlend is not presented while the icon list covers the desktop.
pub unsafe fn draw_calendar_card(dc: HDC, w: i32, h: i32) {
    let pal = winrust_common::style::pal();
    let r = RECT { left: 0, top: 0, right: w, bottom: h };
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    let (ty, tm, td) = (st.wYear as i32, st.wMonth as i32, st.wDay as i32);
    let (text_c, dim_c, acc_c) = (pal.text, pal.dim, pal.accent);
    // the card surface: the style's background; the window's rounded region cuts the corners
    let bg = CreateSolidBrush(pal.bg);
    let ob = SelectObject(dc, bg as _);
    FillRect(dc, &r, bg);
    SelectObject(dc, ob);
    DeleteObject(bg as _);
    // the rounded border
    let pen = CreatePen(PS_SOLID, 1, pal.line);
    let op = SelectObject(dc, pen as _);
    let obr = SelectObject(dc, GetStockObject(NULL_BRUSH));
    RoundRect(dc, r.left, r.top, r.right, r.bottom, ui::sc(20), ui::sc(20));
    SelectObject(dc, obr);
    SelectObject(dc, op);
    DeleteObject(pen as _);
    SetBkMode(dc, TRANSPARENT as i32);
    let (f_head, f_wd, f_day, f_lu) = (ui::font(15, 600, ui::ui_face()), ui::font(11, 600, ui::ui_face()), ui::font(14, 600, ui::ui_face()), ui::font(10, 400, ui::ui_face()));
    let pad = ui::sc(16);
    let cell_w = ui::sc(62);
    let cell_h = ui::sc(60);
    let head = ui::sc(62);
    let wd = ui::sc(28);
    // the header: the month, and the lunar year + zodiac of today
    let Some(l_today) = winrust_common::lunar::from_ymd(ty, tm, td) else { return };
    SelectObject(dc, f_head as _);
    SetTextColor(dc, text_c);
    let title = format!("{}年{}月", ty, tm);
    let tt: Vec<u16> = title.encode_utf16().chain([0]).collect();
    TextOutW(dc, r.left + pad, r.top + ui::sc(10), tt.as_ptr(), (tt.len() - 1) as i32);
    let gz = format!("{}年 · {}", winrust_common::lunar::year_ganzhi(l_today.year), winrust_common::lunar::year_zodiac(l_today.year));
    let gz: Vec<u16> = gz.encode_utf16().chain([0]).collect();
    TextOutW(dc, r.right - pad - ui::sc(150), r.top + ui::sc(14), gz.as_ptr(), (gz.len() - 1) as i32);
    // the weekday initials, Monday first like the grid
    SelectObject(dc, f_wd as _);
    SetTextColor(dc, dim_c);
    let first = winrust_common::lunar::weekday(ty, tm, 1) as i32;
    let dim = match tm {
        2 => if (ty % 4 == 0 && ty % 100 != 0) || ty % 400 == 0 { 29 } else { 28 },
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    let rows = ((first + dim) + 6) / 7;
    for (i, d) in ["一", "二", "三", "四", "五", "六", "日"].iter().enumerate() {
        let dd: Vec<u16> = d.encode_utf16().chain([0]).collect();
        TextOutW(dc, r.left + pad + i as i32 * cell_w, r.top + head - ui::sc(4), dd.as_ptr(), (dd.len() - 1) as i32);
    }
    // the day cells: the solar number with the lunar line (festival / term / lunar day) under it
    let grid_y = r.top + head + wd;
    for i in 0..rows * 7 {
        let (col, row) = (i % 7, i / 7);
        let d = i - first + 1;
        let (cx0, cy0) = (r.left + pad + col * cell_w, grid_y + row * cell_h);
        if d < 1 || d > dim { continue; }
        let cell = RECT { left: cx0, top: cy0, right: cx0 + cell_w, bottom: cy0 + cell_h };
        let today = d == td; // the grid always shows the current month: the cell date is today when the day matches
        if today {
            let b = CreateSolidBrush(acc_c);
            let ob = SelectObject(dc, b as _);
            RoundRect(dc, cell.left, cell.top, cell.right, cell.bottom, ui::sc(12), ui::sc(12));
            SelectObject(dc, ob);
            DeleteObject(b as _);
        }
        let (line, special) = winrust_common::lunar::day_label(ty, tm, d);
        let mut up: Vec<u16> = d.to_string().encode_utf16().chain([0]).collect();
        let mut lo: Vec<u16> = line.encode_utf16().chain([0]).collect();
        SelectObject(dc, f_day as _);
        SetTextColor(dc, if today { pal.bg } else { text_c });
        let mut up_r = RECT { left: cell.left, top: cell.top + ui::sc(4), right: cell.right, bottom: cell.top + ui::sc(32) };
        DrawTextW(dc, up.as_mut_ptr().cast(), (up.len() as i32) - 1, &mut up_r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        SelectObject(dc, f_lu as _);
        SetTextColor(dc, if today { pal.bg } else if special { acc_c } else { dim_c });
        let mut lo_r = RECT { left: cell.left, top: cell.top + ui::sc(32), right: cell.right, bottom: cell.bottom - ui::sc(3) };
        DrawTextW(dc, lo.as_mut_ptr().cast(), (lo.len() as i32) - 1, &mut lo_r, DT_CENTER | DT_TOP | DT_SINGLELINE | DT_END_ELLIPSIS);
    }
}

// ---------- the card's own window ----------
//
// Painting the card on the desktop window itself does not work: while the icon list (a child covering
// the whole desktop) is visible, the parent surface's updates are not presented — icons and labels are
// child content and show, the card underneath never does. So the card is a layered child window of its
// own, above the list: a window of its own always composites, the wallpaper shows through its layered
// alpha (calendar-opacity.txt, %; SetLayeredWindowAttributes, no repaint needed), and clicks pass
// through it to the desktop below (WS_EX_TRANSPARENT).

thread_local! { static CARD: Cell<isize> = const { Cell::new(0) }; }

pub unsafe extern "system" fn card_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // the panic net, same contract as `proc`: a TLS re-entry logs via the hook and keeps the desktop alive
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { card_body(h, m, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(h, m, wp, lp) })
}

unsafe fn card_body(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            let dc = unsafe { BeginPaint(h, &mut ps) };
            let mut r: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetClientRect(h, &mut r) };
            unsafe { draw_calendar_card(dc, r.right - r.left, r.bottom - r.top) };
            unsafe { EndPaint(h, &ps) };
            0
        }
        _ => unsafe { DefWindowProcW(h, m, wp, lp) },
    }
}

/// Creates the card window when missing, then keeps its rect, its z-order above the icon list and its
/// layered alpha in step with the settings. Cheap enough for the 2 s desk timer.
pub unsafe fn sync_card(h: HWND) {
    let rct = calendar_rect();
    let (cw, ch) = (rct.right - rct.left, rct.bottom - rct.top);
    let card = if CARD.get() != 0 && unsafe { IsWindow(CARD.get() as HWND) } != 0 {
        CARD.get() as HWND
    } else {
        let cls = w("rs-card");
        let c = unsafe { CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, cls.as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, rct.left, rct.top, cw, ch, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null()) };
        if c.is_null() { return; }
        CARD.set(c as isize);
        let rgn = unsafe { CreateRoundRectRgn(0, 0, cw + 1, ch + 1, ui::sc(20), ui::sc(20)) };
        unsafe { SetWindowRgn(c, rgn, 0) };
        c
    };
    let list = ST.with_borrow(|st| st.p().list);
    unsafe { SetWindowPos(card, list, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) }; // above the icons, under the apps
    let (vx, vy, ..) = virt(); // the desktop window's client px -> screen px
    let mut wr: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(card, &mut wr) };
    let (sx, sy) = (rct.left + vx, rct.top + vy);
    if wr.left != sx || wr.top != sy || wr.right - wr.left != cw || wr.bottom - wr.top != ch {
        // SetWindowPos on a child takes the parent's client px (what rct already is); feeding it the screen px
        // double-converts the corner and parks the card one virtual screen away, where this very check keeps it
        unsafe { SetWindowPos(card, std::ptr::null_mut(), rct.left, rct.top, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE) };
        let rgn = unsafe { CreateRoundRectRgn(0, 0, cw + 1, ch + 1, ui::sc(20), ui::sc(20)) };
        unsafe { SetWindowRgn(card, rgn, 1) };
    }
    let alpha = (calendar_opacity() * 255 / 100) as u8;
    let mut ca = 0u8;
    let mut fl = 0u32;
    unsafe { GetLayeredWindowAttributes(card, std::ptr::null_mut(), &mut ca, &mut fl) };
    if fl & LWA_ALPHA == 0 || ca != alpha {
        unsafe { SetLayeredWindowAttributes(card, 0, alpha, LWA_ALPHA) };
    }
}

/// The desktop's own context menu. An empty click is not an item click even if a previous selection remains.
pub unsafe fn context_menu(h: HWND, list: HWND, lp: LPARAM) {
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    let (row, at) = if lp == -1 {
        let mut row = -1;
        if IsWindowVisible(list) != 0 {
            row = put(list, LVM_GETNEXTITEM, usize::MAX, (LVNI_FOCUSED | LVNI_SELECTED) as isize);
            if row < 0 { row = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize); }
        }
        let mut rc = RECT { left: LVIR_LABEL as i32, ..Default::default() };
        let mut at = POINT { x: ui::sc(12), y: desk_top() };
        if row >= 0 && put(list, LVM_GETITEMRECT, row as usize, &mut rc as *mut _ as isize) != 0 {
            at = POINT { x: rc.left, y: rc.bottom };
            ClientToScreen(list, &mut at);
        } else {
            ClientToScreen(h, &mut at);
        }
        (row, at)
    } else {
        let at = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
        let mut hit = LVHITTESTINFO { pt: at, ..Default::default() };
        ScreenToClient(list, &mut hit.pt);
        let row = if IsWindowVisible(list) != 0 {
            let index = put(list, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
            if hit.flags & (LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON) != 0 { index } else { -1 }
        } else { -1 };
        (row, at)
    };
    if row < 0 {
        bg_menu(h, Some(at));
    } else if ST.with_borrow(|st| st.p().rows.get(row as usize).is_some_and(|r| r.name == BIN)) {
        let _ = sh::show(h, &[BIN.into()], &[], Some(at));
    } else {
        if put(list, LVM_GETITEMSTATE, row as usize, LVIS_SELECTED as isize) == 0 {
            let mut item = LVITEMW { stateMask: LVIS_SELECTED | LVIS_FOCUSED, ..Default::default() };
            put(list, LVM_SETITEMSTATE, usize::MAX, &item as *const _ as isize);
            item.state = LVIS_SELECTED | LVIS_FOCUSED;
            put(list, LVM_SETITEMSTATE, row as usize, &item as *const _ as isize);
        }
        let (_, dir, paths) = selected();
        if !paths.is_empty() { item_menu(h, &dir, &paths, Some(at)); }
    }
}

/// WorkerW without a wallpaper in it shows the picture wallpaper, like the desktop behind it.
pub unsafe extern "system" fn workerw_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { workerw_body(h, m, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(h, m, wp, lp) })
}

unsafe fn workerw_body(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_ERASEBKGND {
        let (bmp, cw, ch) = WALL.get();
        if bmp != 0 { wall::paint(wp as _, bmp, cw, ch); } else { let mut r: RECT = std::mem::zeroed(); GetClientRect(h, &mut r); FillRect(wp as _, &r, windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(1) as _); }
        return 1;
    }
    DefWindowProcW(h, m, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::Grid;
    use std::collections::HashSet;

    #[test]
    fn grid_cells() {
        let g = Grid::new(100, 90, &[(0, 0, 500, 360)]);
        assert_eq!(g.cell((0, 0)), Some((0, 0)));
        assert_eq!(g.cell((149, 44)), Some((1, 0))); // rounds to the nearest cell
        assert_eq!(g.cell((900, 0)), None); // off the grid
        let mut taken: HashSet<_> = [(0, 0), (0, 1)].into();
        assert_eq!(g.free(&taken, None), (0, 2)); // down the first column first
        taken.insert((2, 2));
        assert_eq!(g.free(&taken, Some((2, 2))), (1, 2)); // nearest free to the wish (ties: lowest)
    }

    #[test]
    fn grid_spans_monitors() {
        // primary 200x180, one monitor left of it that does not start on a cell edge
        let g = Grid::new(100, 90, &[(0, 0, 200, 180), (-250, 0, -10, 90)]);
        assert_eq!(g.cell((-200, 0)), Some((-2, 0)));
        assert_eq!(g.cell((-300, 0)), None); // that cell would stick out of the left monitor
        assert_eq!(g.cell((200, 0)), None); // right of the primary there is nothing
        let mut taken = HashSet::new();
        for want in [(0, 0), (0, 1), (1, 0), (1, 1), (-2, 0)] {
            assert_eq!(g.free(&taken, None), want); // the primary fills first
            taken.insert(want);
        }
    }
}
