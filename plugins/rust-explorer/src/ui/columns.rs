#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::path::Path;

/// Splits `total` px across three columns in proportion to `base`; the parts sum to `total` exactly.
pub(crate) fn share(base: [i32; 3], total: i32) -> [i32; 3] {
    let sum: i32 = base.iter().sum();
    if sum <= 0 || total <= 0 { return [0; 3]; }
    let mut out = base.map(|b| b * total / sum);
    let mut left = total - out.iter().sum::<i32>();
    for k in 0..3 {
        if left <= 0 { break; }
        out[k] += 1;
        left -= 1;
    }
    out
}

/// Column widths for a list `avail` px wide (`want` is never below `min`): Name keeps at least `min_name` while the
/// list has that much room and takes what the other three leave; the other three keep their current widths while
/// there is room, else shrink together toward their minimums (the header and widest value they must show), and
/// below that share what room is left. Rounding is settled so the four widths always sum to `avail`: the list
/// never gets a horizontal scrollbar.
pub(crate) fn column_widths(avail: i32, want: [i32; 3], min: [i32; 3], min_name: i32) -> [i32; 4] {
    let avail = avail.max(0);
    let sum: i32 = want.iter().sum();
    let (name, room) = if avail - sum >= min_name {
        (avail - sum, sum)
    } else if avail >= min_name {
        (min_name, avail - min_name)
    } else {
        (avail, 0)
    };
    let floor: i32 = min.iter().sum();
    let rest = if room >= sum {
        want
    } else if room >= floor {
        let spare = sum - floor;
        let take = room - floor;
        let mut r = [0i32; 3];
        for k in 0..3 {
            r[k] = min[k] + ((want[k] - min[k]) * take + spare / 2) / spare;
        }
        // rounding can leave the three a pixel over (or under) their room: move that pixel to a column with room
        let mut diff = room - r.iter().sum::<i32>();
        while diff != 0 {
            let step = diff.signum();
            let Some(k) = (0..3).find(|&k| if step > 0 { r[k] < want[k] } else { r[k] > min[k] }) else { break };
            r[k] += step;
            diff -= step;
        }
        r
    } else {
        share(min, room)
    };
    [name, rest[0], rest[1], rest[2]]
}

/// Name column takes what the other three leave, so the list never needs a horizontal scrollbar (Recycle Bin).
pub unsafe fn fit_columns(list: HWND) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    let rest: i32 = (1..4).map(|k| SendMessageW(list, LVM_GETCOLUMNWIDTH, k, 0) as i32).sum();
    SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, (cr.right - rest).max(sc(200)) as isize);
}

/// The list's client width already excludes the scrollbar. Leave the margin between it and the last divider.
pub(crate) fn columns_right(client_width: i32) -> i32 { (client_width - sc(LIST_MARGIN)).max(0) }

/// Fits the browser list's columns to its width: Name takes what the other three leave; the other three never get
/// narrower than the header and widest value they must show, and the user can make them wider by dragging.
pub unsafe fn fit_browser_columns(list: HWND) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    if cr.right > 0 { fit_browser_columns_w(list, cr.right); }
}

pub(crate) unsafe fn fit_browser_columns_w(list: HWND, client_width: i32) {
    if client_width <= 0 { return; } // not sized yet: the columns wait for the first WM_SIZE
    let (mut want, mut min) = (COL_W.with(|c| c.get()), COL_MIN.with(|c| c.get()));
    if want == [0; 3] {
        want = [1, 2, 3].map(|k| SendMessageW(list, LVM_GETCOLUMNWIDTH, k, 0) as i32);
        min = want;
    }
    let widths = column_widths(columns_right(client_width), want, min, sc(200));
    let cur: [i32; 4] = [0, 1, 2, 3].map(|k| SendMessageW(list, LVM_GETCOLUMNWIDTH, k, 0) as i32);
    if widths == cur { return; }
    // all changed widths at once, then one complete repaint: a drag or a folder-size arrival never paints a column
    // beside an old layout or leaves an old divider line behind (that looked like ghosting on fast moves)
    SendMessageW(list, WM_SETREDRAW, 0, 0);
    for k in 0..4 {
        if widths[k] != cur[k] { SendMessageW(list, LVM_SETCOLUMNWIDTH, k, widths[k] as isize); }
    }
    SendMessageW(list, WM_SETREDRAW, 1, 0);
    let hdr = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
    if !hdr.is_null() { InvalidateRect(hdr, ptr::null(), 0); }
    InvalidateRect(list, ptr::null(), 0);
}

/// Column widths after the user drags the divider right of column `k` to `target` px. A column never goes below
/// its minimum; a growing column takes the room from the columns to its right, which stop at their minimums (the
/// divider stops there); a shrinking column gives the freed room to the column right of the divider. The four
/// widths keep summing to the list width. None = nothing changes.
pub(crate) fn resized(cur: [i32; 4], mins: [i32; 4], k: usize, target: i32) -> Option<[i32; 4]> {
    if k >= 3 { return None; }
    let old = cur[k];
    let new = target.max(mins[k]);
    if new == old { return None; }
    let mut next = cur;
    if new > old {
        let (mut need, mut taken) = (new - old, 0);
        for j in k + 1..4 {
            let t = need.min(next[j] - mins[j]);
            next[j] -= t;
            need -= t;
            taken += t;
        }
        if taken == 0 { return None; } // everything to the right is at its minimum
        next[k] += taken;
    } else {
        next[k] = new;
        next[k + 1] += old - new;
    }
    Some(next)
}

/// The list is wide enough for every column minimum, so the user can resize the columns.
pub(crate) unsafe fn columns_resizable(list: HWND) -> bool {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    let min = COL_MIN.with(|c| c.get());
    min != [0; 3] && columns_right(cr.right) >= sc(200) + min.iter().sum::<i32>()
}

/// Applies a divider drag on the list: column `k` goes to `target` px within the limits (see `resized`).
pub unsafe fn resize_column(list: HWND, k: usize, target: i32) {
    if k > 2 || !columns_resizable(list) { return; }
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    let min_name = sc(200);
    let (want, min) = (COL_W.with(|c| c.get()), COL_MIN.with(|c| c.get()));
    let cur = column_widths(columns_right(cr.right), want, min, min_name);
    let mins = [min_name, min[0], min[1], min[2]];
    if let Some(next) = resized(cur, mins, k, target) {
        COL_W.set([next[1], next[2], next[3]]);
        fit_browser_columns(list);
    }
}

/// Measures the header and the widest value of the Date modified, Type and Size columns: those widths are each
/// column's minimum, so a column never shrinks below the text it shows. With `keep` the widths the user dragged
/// stay (a sort, or a reload of the same folder); without it they fit the content again (another folder, another
/// style). Call after a load, a search, a sort, or a style / DPI change.
pub unsafe fn measure_columns(list: HWND, keep: bool) {
    let hdr = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
    if hdr.is_null() { return; }
    let dc = GetDC(list);
    let (f_reg, f_bold) = (list_fonts().1 as HFONT, font(13, 600, ui_face()) as HFONT); // the detail font is cached
    let search = searching();
    let drives = ST.with_borrow(|st| this_pc(&st.dir)) && !search;
    let sorted = if drives { 4 } else { SORT_COL.load(Relaxed).min(3) }; // This PC draws no sort arrow
    let mut min = [0i32; 3];
    for (k, m) in min.iter_mut().enumerate() {
        let i = k + 1;
        let mut buf = [0u16; 128];
        let mut it: HDITEMW = std::mem::zeroed();
        it.mask = HDI_TEXT;
        it.pszText = buf.as_mut_ptr();
        it.cchTextMax = 128;
        SendMessageW(hdr, HDM_GETITEMW, i, &mut it as *mut _ as isize);
        let mut label = wstr(buf.as_ptr());
        if sorted == i { label.push_str(if SORT_ASC.load(Relaxed) { "  \u{2191}" } else { "  \u{2193}" }); }
        let old = SelectObject(dc, if sorted == i { f_bold } else { f_reg } as HGDIOBJ);
        *m = label_width(dc, &label) + sc(22);
        SelectObject(dc, old);
    }
    let old = SelectObject(dc, f_reg as HGDIOBJ);
    let mut fit = |k: usize, s: &str, pad: i32| {
        let width = label_width(dc, s) + sc(pad);
        min[k] = min[k].max(width.min(sc(280)));
    };
    let days = days_now(); // one "today" for every row measured
    ST.with_borrow(|st| {
        for r in st.rows.iter().filter(|r| !r.hdr).take(2000) {
            if drives {
                fit(0, &drive_text(&r.name, 1), 18);
                fit(1, &drive_text(&r.name, 2), 18);
                fit(2, &drive_text(&r.name, 3), 24);
            } else {
                fit(0, &friendly_date_in(date_text(r.time), &days), 18);
                let kind = if search && Path::new(&r.name).is_absolute() {
                    Path::new(&r.name).parent().map_or(String::new(), |p| p.to_string_lossy().into_owned())
                } else { type_text(&r.name, r.dir) };
                fit(1, &kind, 18);
                if r.size != SIZE_UNKNOWN { fit(2, &size_text(r.size), 24); }
            }
        }
    });
    SelectObject(dc, old);
    ReleaseDC(list, dc);
    DeleteObject(f_bold as HGDIOBJ);
    let prev = COL_W.with(|c| c.get());
    COL_MIN.set(min);
    COL_W.set(if keep { [prev[0].max(min[0]), prev[1].max(min[1]), prev[2].max(min[2])] } else { min });
    fit_browser_columns(list);
}

/// A folder size arrived from the background walk: widen the Size column (and its minimum) when the new value
/// needs more room than any value before it, so folder sizes are never cut off.
pub unsafe fn folder_size_fits(list: HWND, size: u64) {
    if list.is_null() || COL_MIN.with(|c| c.get()) == [0; 3] { return; }
    let dc = GetDC(list);
    let f = list_fonts().1 as HFONT; // the cached detail font: one of these arrives per folder
    let old = SelectObject(dc, f as HGDIOBJ);
    let width = (label_width(dc, &size_text(size)) + sc(24)).min(sc(280));
    SelectObject(dc, old);
    ReleaseDC(list, dc);
    let mut min = COL_MIN.with(|c| c.get());
    if width <= min[2] { return; }
    min[2] = width;
    let mut want = COL_W.with(|c| c.get());
    want[2] = want[2].max(width);
    COL_MIN.set(min);
    COL_W.set(want);
    fit_browser_columns(list);
}

/// This PC shows free and total space where a folder shows date and size.
pub fn drive_columns(list: HWND, drives: bool) {
    let date = t!("Дата изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期", es: "Fecha de modificación", de: "Änderungsdatum", fr: "Date de modification", tr: "Değiştirilme tarihi", tw: "修改日期", uk: "Дата змінення");
    let free = t!("Свободно", "Free space", ja: "空き領域", pt: "Espaço livre", zh: "可用空间", es: "Espacio libre", tw: "可用空間", uk: "Вільно");
    let size = t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小", es: "Tamaño", de: "Größe", fr: "Taille", tr: "Boyut", tw: "大小", ko: "크기", uk: "Розмір");
    let cap = t!("Ёмкость", "Capacity", ja: "容量", pt: "Capacidade", zh: "容量", es: "Capacidad", tw: "容量", uk: "Місткість");
    for (i, txt) in [(1, if drives { free } else if recent() { opened_label() } else { date }), (3, if drives { cap } else { size })] {
        let mut text = w(txt);
        let col = LVCOLUMNW { mask: LVCF_TEXT, pszText: text.as_mut_ptr(), ..Default::default() };
        put(list, LVM_SETCOLUMNW, i, &col as *const _ as isize);
    }
}
