#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::path::Path;
use windows_sys::Win32::{UI::Input::KeyboardAndMouse::{GetFocus}};
use winrust_common::{lang, Lang, t, tf};

/// Today's and yesterday's local date texts, the days `friendly_date_in` names. Made once for a batch of rows, so a
/// batch converts each row's time once instead of three times.
pub(crate) struct Days { pub(crate) today: String, pub(crate) yest: String }

pub(crate) fn days_now() -> Days {
    let mut now: windows_sys::Win32::Foundation::FILETIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut now) };
    let now = (now.dwHighDateTime as u64) << 32 | now.dwLowDateTime as u64;
    Days { today: date_text(now), yest: date_text(now.saturating_sub(864_000_000_000)) } // 24 h in 100 ns ticks
}

/// "Today, 09:48" / "Yesterday, 21:50" for recent files, the plain date otherwise.
pub(crate) fn friendly_date(ft: u64) -> String {
    let format = crate::date_format::current();
    if !format.relative() { return date_text(ft); }
    thread_local!(static DAYS: RefCell<Option<(std::time::Instant, Days, crate::date_format::Format)>> = const { RefCell::new(None) });
    DAYS.with_borrow_mut(|d| {
        if d.as_ref().is_none_or(|(at, _, f)| *f != format || at.elapsed().as_secs() >= 1) {
            *d = Some((std::time::Instant::now(), days_now(), format));
        }
        friendly_date_in(date_text(ft), &d.as_ref().unwrap().1)
    })
}

/// `friendly_date` of the date text `s` (from `date_text`) against `days`.
pub(crate) fn friendly_date_in(s: String, days: &Days) -> String {
    if !crate::date_format::current().relative() { return s; }
    let (today, yest) = (&days.today, &days.yest);
    match s.get(..10) {
        Some(d) if s.len() >= 16 && today.get(..10) == Some(d) => tf!("Сегодня, {}", "Today, {}", ar: "اليوم، {}", ja: "今日 {}", pt: "Hoje, {}", zh: "今天 {}", es: "Hoy, {}", de: "Heute, {}", fr: "Aujourd’hui, {}", tr: "Bugün, {}", tw: "今天 {}", uk: "Сьогодні, {}", pl: "Dzisiaj, {}", &s[11..]),
        Some(d) if s.len() >= 16 && yest.get(..10) == Some(d) => tf!("Вчера, {}", "Yesterday, {}", ar: "أمس، {}", ja: "昨日 {}", pt: "Ontem, {}", zh: "昨天 {}", es: "Ayer, {}", de: "Gestern, {}", fr: "Hier, {}", tr: "Dün, {}", tw: "昨天 {}", uk: "Учора, {}", pl: "Wczoraj, {}", &s[11..]),
        _ => s,
    }
}

/// "3 items" with the right plural: the status line counts rows and the selection.
pub(crate) fn items_text(k: usize) -> String {
    match lang!() {
        Lang::Ru => match (k % 10, k % 100) {
            (1, x) if x != 11 => format!("{k} объект"),
            (2..=4, x) if !(12..=14).contains(&x) => format!("{k} объекта"),
            _ => format!("{k} объектов"),
        },
        Lang::Uk => match (k % 10, k % 100) {
            (1, x) if x != 11 => format!("{k} об'єкт"),
            (2..=4, x) if !(12..=14).contains(&x) => format!("{k} об'єкти"),
            _ => format!("{k} об'єктів"),
        },
        Lang::Ja => format!("{k} 個の項目"),
        Lang::Pt => format!("{k} ite{}", if k == 1 { "m" } else { "ns" }),
        Lang::Zh => format!("{k} 个项目"),
        Lang::ZhTw => format!("{k} 個項目"),
        Lang::Tr => format!("{k} öğe"),
        Lang::Ko => format!("{k}개 항목"),
        Lang::Fr => format!("{k} élément{}", if k == 1 { "" } else { "s" }),
        Lang::De => format!("{k} Element{}", if k == 1 { "" } else { "e" }),
        Lang::Es => format!("{k} elemento{}", if k == 1 { "" } else { "s" }),
        Lang::Pl => match (k, k % 10, k % 100) {
            (1, _, _) => format!("{k} element"),
            (_, 2..=4, x) if !(12..=14).contains(&x) => format!("{k} elementy"),
            _ => format!("{k} elementów"),
        },
        Lang::Ar => match (k, k % 100) {
            (1, _) => format!("{k} عنصر"),
            (2, _) => format!("{k} عنصران"),
            (_, 3..=10) => format!("{k} عناصر"),
            (_, 11..=99) => format!("{k} عنصرًا"),
            _ => format!("{k} عنصر"),
        },
        Lang::En | Lang::Cs => format!("{k} item{}", if k == 1 { "" } else { "s" }),
    }
}

/// Top of the empty area below the last details row, or `None` when rows fill the view.
pub(crate) fn empty_below_top(hdr_h: i32, last_bottom: Option<i32>, client_bottom: i32) -> Option<i32> {
    let top = last_bottom.unwrap_or(hdr_h).max(hdr_h);
    (top < client_bottom).then_some(top)
}

/// Paints over comctl32's themed `LVP_COLUMNDETAIL` divider lines below the last row in Details view.
pub(crate) unsafe fn clear_below_rows(list: HWND, dc: HDC, cr: RECT, count: isize) {
    let hdr = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
    let mut hr: RECT = std::mem::zeroed();
    let hdr_h = if !hdr.is_null() && GetWindowRect(hdr, &mut hr) != 0 { hr.bottom - hr.top } else { 0 };
    let last_bottom = if count > 0 {
        let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
        if SendMessageW(list, LVM_GETITEMRECT, (count - 1) as usize, &mut r as *mut _ as isize) != 0 { Some(r.bottom) } else { Some(cr.bottom) }
    } else {
        None
    };
    if let Some(top) = empty_below_top(hdr_h, last_bottom, cr.bottom) {
        fill_rect_solid(dc, &rc(0, top, cr.right, cr.bottom), listbg());
    }
}

/// The name a details row shows for `name`: of a search hit, which is an absolute path, only the file name.
pub(crate) fn row_title(name: &str, drives: bool) -> String {
    if drives { return drive_text(name, 0); }
    let p = Path::new(name);
    let file = if p.is_absolute() { p.file_name().map(|n| n.to_string_lossy()) } else { None };
    crate::shown_name(file.as_deref().unwrap_or(name), false)
}

/// Width of the usage bar in This PC's "Free space" column.
pub(crate) const USAGE_W: i32 = 110;

/// The colour of a row or tile card: the selection (stronger while the list has the focus), a soft one under the pointer.
pub(crate) fn card_bg(sel: bool, hot: bool, focus: bool) -> u32 {
    match (sel, focus) {
        (true, true) => mix(listbg(), pal().accent, if hot { 0.26 } else { 0.20 }),
        (true, false) => mix(listbg(), pal().text, 0.10),
        _ if hot => mix(listbg(), pal().text, 0.055),
        _ => listbg(),
    }
}

/// The details rows, painted by hand (NM_CUSTOMDRAW of the list): a rounded accent pill with a marker for the selection,
/// a soft one under the pointer, the name bright and the rest dimmed. The thumbnail view keeps the list's own drawing.
pub unsafe fn list_draw(lp: LPARAM) -> LRESULT {
    let cd = &*(lp as *const NMLVCUSTOMDRAW);
    let list = cd.nmcd.hdr.hwndFrom;
    if overlays::in_layout(list) { return CDRF_DODEFAULT as isize; }
    let (drives, thumbs, grouped_icons) = ST.with(|c| c.try_borrow().map_or((false, true, false), |s| (this_pc(&s.dir) && !searching(), s.thumbs, s.grouped_icons && s.glist == list)));
    if grouped_icons { return grouped_icons_draw(lp); } // the system list's date headings, repainted like the details ones
    if thumbs && drives { return drive_tiles::draw(cd); }
    if thumbs { return overlays::icon_list_draw(cd); }
    let dc = cd.nmcd.hdc;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    thread_local! {
        static LIST_METRICS: Cell<(isize, [i32; 5], isize, i32, i32)> = const { Cell::new((0, [0; 5], 0, 0, 0)) };
    }
    let fetch_metrics = || {
        let cw = [
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 0, 0) as i32,
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 1, 0) as i32,
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 2, 0) as i32,
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 3, 0) as i32,
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 4, 0) as i32,
        ];
        let himl = SendMessageW(list, LVM_GETIMAGELIST, LVSIL_SMALL as usize, 0);
        let (mut iw, mut ih) = (0, 0);
        ImageList_GetIconSize(himl as _, &mut iw, &mut ih);
        (list as isize, cw, himl, iw, ih)
    };
    let get_metrics = || {
        let m = LIST_METRICS.get();
        if m.0 == list as isize { m } else { fetch_metrics() }
    };
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => {
            if !overlays::non_empty_rect(cd.nmcd.rc) || cd.dwItemType == overlays::LVCDI_GROUP { return CDRF_DODEFAULT as isize; }
            LIST_METRICS.set(fetch_metrics());
            overlays::begin_paint_frame(list, dc);
            (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize
        }
        CDDS_POSTPAINT => {
            if !overlays::non_empty_rect(cd.nmcd.rc) || cd.dwItemType == overlays::LVCDI_GROUP { return CDRF_DODEFAULT as isize; }
            let items = overlays::take_painted_items(list, dc);
            let Some(_guard) = overlays::try_enter_overlay_paint() else { return CDRF_DODEFAULT as isize };
            let hdr = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
            let mut hr: RECT = std::mem::zeroed();
            let mut top = 0;
            if !hdr.is_null() { GetClientRect(hdr, &mut hr); top = hr.bottom; }
            let n = SendMessageW(list, LVM_GETITEMCOUNT, 0, 0);
            clear_below_rows(list, dc, cr, n);
            // The Explorer list theme draws column lines in the body, but the rows painted above cover them. Draw the
            // dividers over the whole body so they pass over the rows too, aligned with the header separators.
            let cw = get_metrics().1;
            let mut x = 0;
            for w in cw {
                x += w;
                if x > 1 && x < cr.right { fill(dc, rc(x - 1, top, x, cr.bottom), pal().line, 0); }
            }
            if n == 0 {
                // an empty folder says so instead of showing a blank list
                let (f_big, f_txt) = (kept_font(40, 400, winrust_common::style::icon_face()) as HFONT, kept_font(14, 400, ui_face()) as HFONT);
                SetBkMode(dc, TRANSPARENT as i32);
                let mid = cr.bottom / 3;
                let of = SelectObject(dc, f_big);
                text(dc, "\u{E8B7}", rc(0, mid - sc(40), cr.right, mid + sc(10)), mix(listbg(), pal().dim, 0.5), DT_CENTER);
                SelectObject(dc, f_txt);
                let msg = if crate::listing::loading() {
                    t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "正在加载…", cs: "Načítání…", es: "Cargando…", de: "Wird geladen…", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…", uk: "Завантаження…", ar: "جارٍ التحميل…", pl: "Ładowanie…")
                } else if SEARCHING.with_borrow(|s| s.is_some()) {
                    if crate::finding::search_live() {
                        t!("Поиск…", "Searching…", ar: "جارٍ البحث…", ja: "検索中…", pt: "Procurando…", zh: "正在搜索…", es: "Buscando…", de: "Suche…", fr: "Recherche en cours…", tr: "Aranıyor…", tw: "搜尋中…", ko: "검색 중…", uk: "Пошук…", pl: "Wyszukiwanie…")
                    } else {
                        t!("Ничего не найдено", "Nothing found", ar: "لم يتم العثور على شيء", ja: "何も見つかりません", pt: "Nada encontrado", zh: "未找到任何内容", es: "No se encontró nada", de: "Nichts gefunden", fr: "Aucun résultat", tr: "Bir şey bulunamadı", tw: "找不到任何項目", ko: "검색 결과가 없습니다", uk: "Нічого не знайдено", pl: "Nic nie znaleziono")
                    }
                } else if ST.with(|c| c.try_borrow().is_ok_and(|s| crate::is_network(&s.dir))) {
                    t!("Компьютеры не найдены. Возможно, сетевое обнаружение выключено", "No computers found. Network discovery may be turned off", ar: "لم يتم العثور على أجهزة كمبيوتر. قد يكون اكتشاف الشبكة متوقفًا", ja: "コンピューターが見つかりません。ネットワーク探索が無効になっている可能性があります", pt: "Nenhum computador encontrado. A descoberta de rede pode estar desativada", zh: "未找到计算机。网络发现可能已关闭", cs: "Nebyly nalezeny žádné počítače. Zjišťování sítě může být vypnuté", es: "No se encontraron equipos. Es posible que la detección de redes esté desactivada", de: "Keine Computer gefunden. Die Netzwerkerkennung ist möglicherweise ausgeschaltet", fr: "Aucun ordinateur trouvé. La découverte de réseau est peut-être désactivée", tr: "Bilgisayar bulunamadı. Ağ bulma kapalı olabilir", tw: "找不到電腦。網路探索可能已關閉", ko: "컴퓨터를 찾을 수 없습니다. 네트워크 검색이 꺼져 있을 수 있습니다", uk: "Комп'ютери не знайдено. Можливо, мережеве виявлення вимкнено", pl: "Nie znaleziono komputerów. Odnajdowanie sieci może być wyłączone")
                } else {
                    t!("Эта папка пуста", "This folder is empty", ar: "هذا المجلد فارغ", ja: "このフォルダーは空です", pt: "Esta pasta está vazia", zh: "此文件夹为空", es: "Esta carpeta está vacía", de: "Dieser Ordner ist leer", fr: "Ce dossier est vide", tr: "Bu klasör boş", tw: "此資料夾是空的", ko: "이 폴더는 비어 있습니다", uk: "Ця тека порожня", pl: "Ten folder jest pusty")
                };
                text(dc, msg, rc(0, mid + sc(14), cr.right, mid + sc(40)), pal().dim, DT_CENTER);
                SelectObject(dc, of);
            }
            let clip = overlays::clip_rect(dc, cr);
            #[cfg(test)]
            overlays::record_test_overlay_pass(items.len());
            overlays::draw_link_arrows_for(list, dc, cr, clip, true, &items);
            if let Some(mr) = marquee_rect_for(list) {
                draw_marquee(dc, rc(0, top, cr.right, cr.bottom), mr); // the drag box sits above the margins and the rows
            }
            CDRF_DODEFAULT as isize
        }
        CDDS_ITEMPREPAINT => {
            let i = cd.nmcd.dwItemSpec;
            overlays::record_painted_item(list, dc, i);
            let row = ST.with(|c| {
                let st = c.try_borrow().ok()?;
                let r = st.rows.get(i)?;
                let fetch = (r.icon < 0 && !r.hdr).then(|| (st.dir.clone(), r.name.clone(), r.dir));
                Some((r.name.clone(), r.dir, r.shown_time(), r.size, r.avail, r.icon, r.hdr, fetch))
            });
            let Some((name, is_dir, time, size, avail, mut icon, hdr, fetch)) = row else { return CDRF_DODEFAULT as isize };
            if let Some((dir, fname, fdir)) = fetch {
                icon = icon_soon(GetParent(list), &dir, i, &fname, fdir);
            }
            let clip = if hdr || !clipcue::any() { clipcue::NONE } else { clipcue::state(&ST.with_borrow(|st| crate::exact::row_path(&st.dir, &name))) };
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
            SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize);
            let right = fitted::rows_right(list, cr.right);
            let base = listbg();
            let row_bg = zebra::stripe_bg(base, winrust_common::style::style().light(), zebra::on(), i, hdr);
            let row_r = rc(0, r.top, cr.right, r.bottom);
            fill_rect_solid(dc, &row_r, row_bg);
            if hdr {
                // a group heading: a chevron (folded / unfolded) and its name in the accent colour, never highlighted
                let folded = ST.with_borrow(|st| st.collapsed.contains(&name[1..]));
                draw_group_heading(dc, rc(r.left, r.top, right, r.bottom), &name[1..], folded, ROWHOT.get() == i as isize);
                return CDRF_SKIPDEFAULT as isize;
            }
            let sel = SendMessageW(list, LVM_GETITEMSTATE, i, (LVIS_SELECTED | LVIS_DROPHILITED) as isize) as u32 & (LVIS_SELECTED | LVIS_DROPHILITED) != 0; // or a drag is over it
            let hot = ROWHOT.get() == i as isize;
            let focus = GetFocus() == list;
            let spacing = compact::cur();
            let pill = rc(sc(CARD_X), r.top + sc(spacing.card_top), right - sc(CARD_X), r.bottom - sc(spacing.card_bottom));
            let bg = card_bg(sel, hot, focus);
            let card = if bg != base { bg } else { row_bg };
            if clip == clipcue::COPY {
                // a copied file waiting to be pasted: a thin accent outline round the row
                fill(dc, pill, mix(base, pal().accent, 0.55), sc(10));
                fill(dc, rc(pill.left + 1, pill.top + 1, pill.right - 1, pill.bottom - 1), card, sc(10) - 2);
            } else if bg != base { fill(dc, pill, bg, sc(10)); }
            if sel { fill(dc, rc(pill.left, pill.top + sc(8), pill.left + sc(3), pill.bottom - sc(8)), if focus { pal().accent } else { pal().dim }, sc(3)); }
            if checks::on() && !drives && (sel || hot) { checks::draw(dc, checks::row_box(r.left, pill), sel); }
            // columns from the header widths cached in CDDS_PREPAINT (left of the row = minus the horizontal scroll)
            let (_, cw, himl, iw, ih) = get_metrics();
            let x = [r.left, r.left + cw[0], r.left + cw[0] + cw[1], r.left + cw[0] + cw[1] + cw[2], r.left + cw[0] + cw[1] + cw[2] + cw[3]];
            let seen = |r: RECT| RectVisible(dc, &r) != 0; // a dragged divider repaints only what is right of it
            let icon_seen = icon >= 0 && seen(rc(0, r.top, x[0] + icon_x() + iw, r.bottom));
            if icon_seen && clip == clipcue::CUT { draw_dimmed(himl, icon, dc, x[0] + icon_x(), (pill.top + pill.bottom - ih) / 2, iw, ih); } // a cut file waits half-faded, like in Explorer
            else if icon_seen { ImageList_Draw(himl as _, icon, dc, x[0] + icon_x(), (pill.top + pill.bottom - ih) / 2, ILD_TRANSPARENT); }
            let (f_name, f_det) = list_fonts();
            SetBkMode(dc, TRANSPARENT as i32);
            let of = SelectObject(dc, f_name as HFONT);
            let shown = row_title(&name, drives);
            if EDIT_ROW.get() == i as isize {
                let er = EDIT_RECT.get();
                let frame = rc(er.left - sc(5), er.top - sc(3), er.right + sc(5), er.bottom + sc(3));
                fill(dc, frame, pal().line, sc(5));
                fill(dc, rc(frame.left + 1, frame.top + 1, frame.right - 1, frame.bottom - 1), self::pill(), sc(4));
                fill(dc, rc(frame.left + 1, frame.bottom - sc(2), frame.right - 1, frame.bottom), pal().accent, sc(2));
            } else if seen(rc(x[0], r.top, x[1], r.bottom)) {
                text(dc, &shown, rc(x[0] + icon_x() + iw + sc(12), pill.top, x[1] - sc(8), pill.bottom), clipcue::ink(pal().text, card, clip), DT_LEFT);
            }
            SelectObject(dc, f_det as HFONT);
            let dim = clipcue::ink(if sel { mix(pal().dim, pal().text, 0.45) } else { pal().dim }, card, clip);
            let details = if drives { drive_text(&name, 1) } else { friendly_date(time) };
            text(dc, &details, rc(x[1] + sc(CELL_LEFT), pill.top, x[2] - sc(CELL_RIGHT), pill.bottom), dim, DT_LEFT);
            if let Some(cap) = if drives { drive_info(&name).and_then(|d| d.2) } else { None } {
                // how full the drive is, right of its free space; a column too narrow for both keeps the number
                let (right, mid) = (x[2] - sc(10), (pill.top + pill.bottom) / 2);
                if x[1] + sc(20) + label_width(dc, &details) <= right - sc(USAGE_W) {
                    usage_bar(dc, rc(right - sc(USAGE_W), mid - sc(3), right, mid - sc(3) + sc(7)), card, cap);
                }
            }
            let kind = if drives { drive_text(&name, 2) } else { type_text(&name, is_dir) };
            text(dc, &kind, rc(x[2] + sc(CELL_LEFT), pill.top, x[3] - sc(CELL_RIGHT), pill.bottom), dim, DT_LEFT | DT_PATH_ELLIPSIS);
            if cw[3] > 0 {
                let value = if drives { Some(drive_text(&name, 3)) } else if size != SIZE_UNKNOWN {
                    Some(size_text(size))
                } else if is_dir { smart::preview(&name) } else { None };
                if let Some(value) = value { text(dc, &value, size_cell(RECT { right: x[4].min(pill.right), ..pill }, cw[3]), dim, DT_RIGHT); }
            }
            if cw[4] > 0 {
                let av = crate::availability::text(avail);
                if !av.is_empty() { text(dc, av, rc(x[4] + sc(CELL_LEFT), pill.top, x[4] + cw[4] - sc(CELL_RIGHT), pill.bottom), dim, DT_LEFT | DT_END_ELLIPSIS); }
            }
            SelectObject(dc, of);
            CDRF_SKIPDEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}
