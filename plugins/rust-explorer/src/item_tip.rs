//! Full-filename and metadata hover tooltip for file-list items (mirrors Windows Explorer InfoTips).
//! Always shows the untruncated name even when thumbnail or column labels are ellipsized, and never
//! obscures the hovered label with an image popup.
#![allow(unsafe_op_in_unsafe_fn)]
use std::{cell::{Cell, RefCell}, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};
use crate::{SIZE_UNKNOWN, ST, date_text, display_label, is_home, size_text, this_pc, type_text, ui::{self, fill, font, pal, rc, sc}, w};
use winrust_common::{style::ui_face, t};

const MAX_W_DIP: i32 = 380;
const PAD_X: i32 = 10;
const PAD_Y: i32 = 6;
const LINE_GAP: i32 = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TipContent {
    pub(crate) title: String,
    pub(crate) details: String,
}

thread_local! {
    static WND: Cell<isize> = const { Cell::new(0) };
    static CONTENT: RefCell<TipContent> = const { RefCell::new(TipContent { title: String::new(), details: String::new() }) };
}

fn type_label() -> &'static str { t!("Тип", "Type", ar: "النوع", ja: "種類", pt: "Tipo", zh: "项目类型", es: "Tipo", de: "Typ", fr: "Type", tr: "Tür", tw: "項目類型", ko: "유형", uk: "Тип", pl: "Typ") }
fn size_label() -> &'static str { t!("Размер", "Size", ar: "الحجم", ja: "サイズ", pt: "Tamanho", zh: "大小", es: "Tamaño", de: "Größe", fr: "Taille", tr: "Boyut", tw: "大小", ko: "크기", uk: "Розмір", pl: "Rozmiar") }
fn modified_label() -> &'static str { t!("Дата изменения", "Date modified", ar: "تاريخ التعديل", ja: "更新日時", pt: "Data de modificação", zh: "修改日期", es: "Fecha de modificación", de: "Änderungsdatum", fr: "Date de modification", tr: "Değiştirilme tarihi", tw: "修改日期", ko: "수정한 날짜", uk: "Дата змінення", pl: "Data modyfikacji") }
fn location_label() -> &'static str { t!("Расположение", "Location", ar: "الموقع", ja: "場所", pt: "Local", zh: "位置", es: "Ubicación", de: "Speicherort", fr: "Emplacement", tr: "Konum", tw: "位置", ko: "위치", uk: "Розташування", pl: "Lokalizacja") }

pub(crate) fn format_item_tip(
    title: &str,
    kind: &str,
    size: Option<String>,
    modified: &str,
    location: Option<&str>,
) -> Option<TipContent> {
    if title.is_empty() { return None; }
    let mut lines = Vec::with_capacity(4);
    if !kind.is_empty() { lines.push(format!("{}: {kind}", type_label())); }
    if let Some(s) = size.filter(|s| !s.is_empty()) { lines.push(format!("{}: {s}", size_label())); }
    if !modified.is_empty() { lines.push(format!("{}: {modified}", modified_label())); }
    if let Some(loc) = location.filter(|l| !l.is_empty()) { lines.push(format!("{}: {loc}", location_label())); }
    Some(TipContent { title: title.to_string(), details: lines.join("\n") })
}

fn content_for_row(row: usize) -> Option<TipContent> {
    ST.with(|c| {
        let st = c.try_borrow().ok()?;
        let r = st.rows.get(row)?;
        if r.hdr { return None; }
        let drives = this_pc(&st.dir) && !ui::searching();
        if drives {
            let (title, kind, cap) = ui::drive_info(&r.name)?;
            let mut lines = Vec::new();
            if !kind.is_empty() { lines.push(format!("{}: {kind}", type_label())); }
            if let Some((free, total)) = cap {
                lines.push(format!("{}: {}", ui::free_label(), size_text(free)));
                lines.push(format!("{}: {}", size_label(), size_text(total)));
            }
            return Some(TipContent { title, details: lines.join("\n") });
        }
        let full_paths = ui::searching() || is_home(&st.dir);
        let title = display_label(&r.name, false, full_paths);
        let kind = type_text(&r.name, r.dir);
        let size = (r.size != SIZE_UNKNOWN).then(|| size_text(r.size));
        let modified = date_text(r.shown_time());
        let loc = full_paths.then(|| {
            Path::new(&r.name).parent().map(|p| p.to_string_lossy().into_owned())
        }).flatten();
        format_item_tip(&title, &kind, size, &modified, loc.as_deref())
    })
}

/// Top-left of a `w x h` tooltip near pointer `(x, y)` inside monitor work area `a`,
/// placed below-right by default so it does not cover the hovered filename line.
pub(crate) fn place_tip((x, y): (i32, i32), (w, h): (i32, i32), a: RECT, (gx, gy): (i32, i32)) -> (i32, i32) {
    let px = if x + gx + w <= a.right { x + gx } else { (x - gx - w).max(a.left) };
    let py = if y + gy + h <= a.bottom { y + gy } else { (y - gy - h).max(a.top) };
    (px.clamp(a.left, (a.right - w).max(a.left)), py.clamp(a.top, (a.bottom - h).max(a.top)))
}

unsafe fn ensure_window(list: HWND) -> HWND {
    let cur = WND.get() as HWND;
    if !cur.is_null() { return cur; }
    let inst = GetModuleHandleW(ptr::null());
    let class = w("RxItemTip");
    let wc = WNDCLASSW { lpfnWndProc: Some(tip_proc), hInstance: inst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
    RegisterClassW(&wc);
    let tw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        class.as_ptr(), ptr::null(), WS_POPUP, 0, 0, 1, 1,
        GetAncestor(list, GA_ROOT), ptr::null_mut(), inst, ptr::null(),
    );
    WND.set(tw as isize);
    tw
}

unsafe fn measure_box(dc: HDC, text: &str, f: HFONT, max_w: i32) -> (i32, i32) {
    let of = SelectObject(dc, f);
    let mut r = rc(0, 0, max_w, 0);
    let u = w(text);
    DrawTextW(dc, u.as_ptr(), -1, &mut r, DT_CALCRECT | DT_LEFT | DT_NOPREFIX | DT_WORDBREAK | DT_EDITCONTROL);
    SelectObject(dc, of);
    (r.right.min(max_w), r.bottom)
}

pub(crate) unsafe fn hide() {
    let tw = WND.get() as HWND;
    if !tw.is_null() && IsWindowVisible(tw) != 0 { ShowWindow(tw, SW_HIDE); }
}

pub(crate) unsafe fn show_for_row(list: HWND, row: usize) {
    let Some(content) = content_for_row(row) else { hide(); return; };
    let tw = ensure_window(list);
    if tw.is_null() { return; }
    let dc = GetDC(tw);
    let max_w = sc(MAX_W_DIP);
    let f_title = font(12, 600, ui_face()) as HFONT;
    let f_body = font(12, 400, ui_face()) as HFONT;
    let (tw1, th1) = measure_box(dc, &content.title, f_title, max_w);
    let (tw2, th2) = if content.details.is_empty() { (0, 0) } else { measure_box(dc, &content.details, f_body, max_w) };
    DeleteObject(f_title);
    DeleteObject(f_body);
    ReleaseDC(tw, dc);
    let bw = tw1.max(tw2) + sc(PAD_X * 2) + 2;
    let bh = th1 + (if th2 > 0 { sc(LINE_GAP) + th2 } else { 0 }) + sc(PAD_Y * 2) + 2;
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let area = if GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
        mi.rcWork
    } else {
        rc(0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
    };
    let (x, y) = place_tip((pt.x, pt.y), (bw, bh), area, (sc(14), sc(22)));
    CONTENT.replace(content);
    SetWindowRgn(tw, CreateRoundRectRgn(0, 0, bw + 1, bh + 1, sc(8), sc(8)), 1);
    SetWindowPos(tw, HWND_TOPMOST, x, y, bw, bh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    InvalidateRect(tw, ptr::null(), 1);
}

unsafe extern "system" fn tip_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m != WM_PAINT { return DefWindowProcW(h, m, wp, lp); }
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(h, &mut r);
    fill(dc, r, pal().line, sc(8));
    fill(dc, rc(1, 1, r.right - 1, r.bottom - 1), pal().bg, sc(7));
    let f_title = font(12, 600, ui_face()) as HFONT;
    let f_body = font(12, 400, ui_face()) as HFONT;
    SetBkMode(dc, TRANSPARENT as i32);
    let left = sc(PAD_X) + 1;
    let right = (r.right - sc(PAD_X) - 1).max(left);
    let top = sc(PAD_Y) + 1;
    CONTENT.with_borrow(|c| {
        let of = SelectObject(dc, f_title);
        SetTextColor(dc, pal().text);
        let mut tr = rc(left, top, right, r.bottom);
        let title_w = w(&c.title);
        let th = DrawTextW(dc, title_w.as_ptr(), -1, &mut tr, DT_LEFT | DT_NOPREFIX | DT_WORDBREAK | DT_EDITCONTROL);
        if !c.details.is_empty() {
            SelectObject(dc, f_body);
            SetTextColor(dc, pal().dim);
            let mut br = rc(left, top + th + sc(LINE_GAP), right, r.bottom);
            let body_w = w(&c.details);
            DrawTextW(dc, body_w.as_ptr(), -1, &mut br, DT_LEFT | DT_NOPREFIX | DT_WORDBREAK | DT_EDITCONTROL);
        }
        SelectObject(dc, of);
    });
    DeleteObject(f_title);
    DeleteObject(f_body);
    EndPaint(h, &ps);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_item_tip_keeps_full_untruncated_name_and_skips_empty_fields() {
        let long = "2020_06_14_02_05_IMG_0270_very_long_unbroken_filename.JPG";
        let tip = format_item_tip(long, "JPG File", Some("2.34 MB".into()), "2020-06-14 02:05", None).unwrap();
        assert_eq!(tip.title, long);
        assert!(tip.details.contains("JPG File"));
        assert!(tip.details.contains("2.34 MB"));
        assert!(tip.details.contains("2020-06-14 02:05"));
        assert_eq!(tip.details.lines().count(), 3);

        let folder = format_item_tip("ArtoriaRelease", "File folder", None, "", Some(r"D:\BackUp")).unwrap();
        assert_eq!(folder.title, "ArtoriaRelease");
        assert_eq!(folder.details.lines().count(), 2);
        assert!(folder.details.contains(r"D:\BackUp"));
        assert_eq!(format_item_tip("", "JPG File", None, "", None), None);
    }

    #[test]
    fn place_tip_keeps_popup_inside_monitor_work_area() {
        let a = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        assert_eq!(place_tip((200, 300), (300, 90), a, (14, 22)), (214, 322));
        assert_eq!(place_tip((1850, 1000), (300, 90), a, (14, 22)), (1536, 888));
        assert_eq!(place_tip((5, 5), (2200, 1200), a, (14, 22)), (0, 0));
    }
}
