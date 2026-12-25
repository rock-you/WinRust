#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use super::WM_MOUSELEAVE;
use windows_sys::Win32::{UI::Input::KeyboardAndMouse::{TRACKMOUSEEVENT, TME_LEAVE, TrackMouseEvent}};

/// The list row under the pointer (-1: none), kept by the list's subclass.
pub fn row_hot() -> isize { ROWHOT.get() }

/// Repaints one row (hover moved on or off it).
pub(crate) unsafe fn redraw_row(list: HWND, i: isize) {
    if i < 0 { return; }
    let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
    if SendMessageW(list, LVM_GETITEMRECT, i as usize, &mut r as *mut _ as isize) != 0 {
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(list, &mut cr);
        InvalidateRect(list, &rc(0, r.top, cr.right, r.bottom), 0);
    }
}

/// Column header, drawn by hand: bar colour, white / dim title, a sort arrow on the sorted column. The header reports its
/// custom draw to its parent, the list, so the hook sits on the list.
pub(crate) unsafe extern "system" fn list_sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if m == WM_PAINT && viewmode::small() { crate::listing::small_columns(h); } // a new size reset them some messages ago
    if matches!(m, LVM_SETITEMCOUNT | WM_NCHITTEST) && ST.with(|c| c.try_borrow().is_ok_and(|s| s.main_list == h || s.glist == h)) {
        if m == LVM_SETITEMCOUNT && marquee_active(h) { finish_margin_drag(h, true, None); }
        let result = DefSubclassProc(h, m, wp, lp);
        if m == LVM_SETITEMCOUNT {
            crate::listing::small_columns(h); // a new row count resets them
            if SendMessageW(h, LVM_GETVIEW, 0, 0) == LV_VIEW_DETAILS as isize { fit_browser_columns(h); } // the new row count may have added or removed the scrollbar
        } else if result == HTCLIENT as isize {
            // Margins do not belong to a row: they pass through to the window, which starts the margin drag or opens
            // the folder menu. The grouped icon view keeps the right margin only.
            let mut pt = POINT { x: lp as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            ScreenToClient(h, &mut pt);
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(h, &mut cr);
            if custom_rows(h) {
                if !point_on_row(h, cr, pt) { return HTTRANSPARENT as isize; }
            } else if grid_view(h) {
                if !point_on_grid(h, cr, pt) { return HTTRANSPARENT as isize; }
            } else if pt.x >= columns_right(cr.right) { return HTTRANSPARENT as isize; }
        }
        return result;
    }
    if (m == WM_MOUSEMOVE || m == WM_LBUTTONUP || m == WM_CAPTURECHANGED) && marquee_active(h) {
        let pt = POINT { x: lp as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
        match m {
            WM_MOUSEMOVE => { move_margin_drag(h, pt); }
            WM_LBUTTONUP => { finish_margin_drag(h, true, Some(pt)); }
            _ => { finish_margin_drag(h, false, None); }
        }
        return 0;
    }
    if m == WM_ERASEBKGND && NAV_DRAG.get().is_some() {
        return 1; // LVS_EX_DOUBLEBUFFER paints the full background; skipping erase eliminates resize flicker
    }
    if m == WM_STYLECHANGING && wp == GWL_STYLE as usize && NAV_DRAG.get().is_some() {
        (*(lp as *mut STYLESTRUCT)).styleNew &= !WS_HSCROLL;
    }
    if m == WM_CTLCOLOREDIT {
        let dc = wp as HDC;
        SetTextColor(dc, pal().text);
        SetBkColor(dc, pill());
        if BRUSH.get() == 0 { BRUSH.set(CreateSolidBrush(pill()) as isize); }
        return BRUSH.get();
    }
    if m == WM_LBUTTONDOWN || m == WM_LBUTTONDBLCLK || m == WM_LBUTTONUP {
        // grouped icon view: a date heading (chevron, name or the rest of its band) folds its group on one click
        let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
        if ST.with(|c| c.try_borrow().is_ok_and(|st| st.grouped_icons && st.glist == h)) {
            if let Some(b) = heading_at(h, x, y) {
                if m == WM_LBUTTONDOWN { SetFocus(h); toggle_icon_group(h, b); }
                return 0; // the second press of a double click must not fold it back
            }
        }
        // touch double-taps in margins/gaps can still reach SysListView32; ignore if outside every card (#1292)
        if m == WM_LBUTTONDBLCLK {
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(h, &mut cr);
            let pt = POINT { x, y };
            let grouped = ST.with(|c| c.try_borrow().is_ok_and(|st| st.grouped_icons && st.glist == h));
            let miss = if custom_rows(h) {
                !point_on_row(h, cr, pt)
            } else if grid_view(h) {
                !point_on_grid(h, cr, pt)
            } else if grouped {
                let mut ht: LVHITTESTINFO = std::mem::zeroed();
                ht.pt = pt;
                SendMessageW(h, LVM_HITTEST, 0, &mut ht as *mut _ as isize) < 0
            } else {
                false
            };
            if miss { return 0; }
        }
    }
    if m == WM_MOUSEMOVE {
        // hover row for list_draw
        let mut ht: LVHITTESTINFO = std::mem::zeroed();
        let (mx, my) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
        let pt = POINT { x: mx, y: my };
        ht.pt = pt;
        let mut i = SendMessageW(h, LVM_HITTEST, 0, &mut ht as *mut _ as isize);
        if custom_rows(h) {
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(h, &mut cr);
            if !point_on_row(h, cr, pt) { i = -1; } // the space around the cards is margin, not a row
        }
        let old = ROWHOT.replace(i);
        let mut moved = old != i;
        if moved {
            redraw_row(h, old);
            redraw_row(h, i);
        }
        // date heading under the pointer in the grouped icon view (same soft highlight as the details headings)
        let hb = if ST.with(|c| c.try_borrow().is_ok_and(|st| st.grouped_icons && st.glist == h)) { heading_at(h, mx, my).map_or(-1, |b| b as isize) } else { -1 };
        if HDRHOT.replace(hb) != hb {
            moved = true;
            InvalidateRect(h, ptr::null(), 0);
        }
        if moved {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
        }
    } else if m == WM_MOUSELEAVE {
        redraw_row(h, ROWHOT.replace(-1));
        if HDRHOT.replace(-1) != -1 { InvalidateRect(h, ptr::null(), 0); }
    } else if m == WM_SETFOCUS || m == WM_KILLFOCUS {
        InvalidateRect(h, ptr::null(), 0); // the selection is accent-coloured only while the list has the focus
    }
    if m == WM_NOTIFY {
        let nm = &*(lp as *const NMCUSTOMDRAW);
        let hdr = SendMessageW(h, LVM_GETHEADER, 0, 0) as HWND;
        if nm.hdr.hwndFrom == hdr && nm.hdr.code == NM_CUSTOMDRAW {
            return match nm.dwDrawStage {
                CDDS_PREPAINT => {
                    let b = CreateSolidBrush(pal().bg); // the bar behind the columns too
                    FillRect(nm.hdc, &nm.rc, b);
                    DeleteObject(b);
                    CDRF_NOTIFYITEMDRAW as isize
                }
                CDDS_ITEMPREPAINT => {
                    let (dc, r, i) = (nm.hdc, nm.rc, nm.dwItemSpec);
                    let b = CreateSolidBrush(pal().bg);
                    FillRect(dc, &r, b);
                    DeleteObject(b);
                    fill(dc, rc(r.right - 1, r.top + sc(8), r.right, r.bottom - sc(8)), pal().line, 0);
                    let mut buf = [0u16; 128];
                    let mut it: HDITEMW = std::mem::zeroed();
                    it.mask = HDI_TEXT;
                    it.pszText = buf.as_mut_ptr();
                    it.cchTextMax = 128;
                    SendMessageW(hdr, HDM_GETITEMW, i, &mut it as *mut _ as isize);
                    let drives = ST.with(|s| s.try_borrow().is_ok_and(|s| this_pc(&s.dir))) && !searching();
                    let sorted = !drives && SORT_COL.load(Relaxed) == i;
                    let arrow = if !sorted { "" } else if SORT_ASC.load(Relaxed) { "  \u{2191}" } else { "  \u{2193}" };
                    let f = font(13, if sorted { 600 } else { 400 }, ui_face()) as HFONT;
                    let of = SelectObject(dc, f);
                    SetBkMode(dc, TRANSPARENT as i32);
                    text(dc, &format!("{}{arrow}", wstr(buf.as_ptr())), rc(r.left + sc(10), r.top, r.right - sc(12), r.bottom), if sorted { pal().text } else { pal().dim }, DT_LEFT);
                    SelectObject(dc, of);
                    DeleteObject(f);
                    CDRF_SKIPDEFAULT as isize
                }
                _ => 0,
            };
        }
    }
    DefSubclassProc(h, m, wp, lp)
}
