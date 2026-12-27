//! Отрисовка страниц: боковая панель, шапка, таблицы, «Производительность», «Что тормозит», «Параметры».
use crate::{app::*, data::*, model::*, ui::*};
use std::collections::{HashMap, VecDeque};
use winapi::shared::windef::POINT;

pub const ROW_H: f64 = 28.0;
pub const NAV_W: f64 = 48.0;
pub const NAV_W_OPEN: f64 = 220.0;
pub const BAND_H: f64 = 52.0;
/// Минимальная ширина колонки при перетаскивании границы (логические px).
pub const COL_MIN: f64 = 48.0;
/// Максимальная ширина: дальше колонка просто уводит остальные за правый край.
pub const COL_MAX: f64 = 900.0;

pub fn series_color(i: usize, dark: bool) -> Rgb {
    let c = [Rgb(10, 132, 255), Rgb(94, 92, 230), Rgb(48, 209, 88), Rgb(255, 159, 10), Rgb(191, 90, 242)][i.min(4)]; // Apple system blue, indigo, green, orange, purple
    if dark { c } else { c.lerp(Rgb(0, 0, 0), 0.18) }
}

/// Ширина правой подписи в шапке «Производительности»: имя устройства берёт столько, сколько просит, но не отнимает у
/// заголовка его собственную ширину. Раньше здесь стояли фиксированные 420 px, и длинные названия процессоров обрезались
/// многоточием («… @ 2.40…»), хотя бо́льшая часть шапки пустовала.
fn device_width(total: i32, title_w: i32, device_w: i32, gap: i32) -> i32 {
    device_w.min((total - title_w - gap).max(0))
}

/// График: сетка, заливка под линией и сама линия; самое новое значение — справа.
/// `shade` — слой одной заливкой, без линии (время ядра): рисуется поверх заливок рядов, но под их линиями.
pub fn draw_graph(g: &G, r: R, series: &[(&VecDeque<f32>, Rgb)], shade: Option<(&VecDeque<f32>, Rgb)>, ymax: f32, grid: bool) {
    let th = g.th;
    g.fill(r, th.bg.lerp(if th.dark { Rgb(0, 0, 0) } else { Rgb(255, 255, 255) }, 0.12));
    if grid {
        let (cols, rows) = (20, 10);
        let gc = th.border.lerp(th.bg, 0.25);
        for i in 1..cols {
            g.vline(r.l + r.w() * i / cols, r.t, r.b, gc);
        }
        for i in 1..rows {
            g.hline(r.l, r.r, r.t + r.h() * i / rows, gc);
        }
    }
    g.with_clip(r.inset(1), || {
        let points = |data: &VecDeque<f32>| -> Vec<POINT> {
            let n = data.len();
            let pt = |i: usize, v: f32| POINT {
                x: r.r - ((n - 1 - i) as i32) * r.w() / (CAP as i32 - 1),
                y: r.b - 1 - ((v / ymax.max(0.001)).clamp(0.0, 1.0) * (r.h() - 2) as f32) as i32,
            };
            data.iter().enumerate().map(|(i, &v)| pt(i, v)).collect()
        };
        let fill = |pts: &[POINT], color: Rgb| {
            let mut poly = pts.to_vec();
            poly.push(POINT { x: pts[pts.len() - 1].x, y: r.b });
            poly.push(POINT { x: pts[0].x, y: r.b });
            g.polygon(&poly, color);
        };
        let lines: Vec<(Vec<POINT>, Rgb)> = series.iter().filter(|(d, _)| d.len() >= 2).map(|(d, c)| (points(d), *c)).collect();
        for (pts, color) in &lines {
            fill(pts, th.bg.lerp(*color, 0.28));
        }
        if let Some((data, color)) = shade.filter(|(d, _)| d.len() >= 2) {
            fill(&points(data), th.bg.lerp(color, 0.55));
        }
        for (pts, color) in &lines {
            g.polyline(pts, *color, g.px(1.5).max(1));
        }
    });
    let first = series.first().map_or(th.border, |s| s.1);
    g.frame(r, th.bg.lerp(first, 0.75));
}

pub fn draw_timeline_graph(g: &G, r: R, series: &[(&[f32], Rgb)], ymax: f32) {
    let th = g.th;
    g.fill(r, th.bg.lerp(if th.dark { Rgb(0, 0, 0) } else { Rgb(255, 255, 255) }, 0.12));
    let (cols, rows) = (12, 5);
    let gc = th.border.lerp(th.bg, 0.25);
    for i in 1..cols {
        g.vline(r.l + r.w() * i / cols, r.t, r.b, gc);
    }
    for i in 1..rows {
        g.hline(r.l, r.r, r.t + r.h() * i / rows, gc);
    }
    g.clip(r.inset(1));
    for (data, color) in series {
        let n = data.len();
        if n < 2 {
            continue;
        }
        let span = (n - 1).max(1) as i32;
        let pts: Vec<POINT> = data
            .iter()
            .enumerate()
            .map(|(i, &v)| POINT {
                x: r.l + (i as i32 * r.w()) / span,
                y: r.b - 1 - ((v / ymax.max(0.001)).clamp(0.0, 1.0) * (r.h() - 2) as f32) as i32,
            })
            .collect();
        let mut poly = pts.clone();
        poly.push(POINT { x: pts[n - 1].x, y: r.b });
        poly.push(POINT { x: pts[0].x, y: r.b });
        g.polygon(&poly, th.bg.lerp(*color, 0.22));
        g.polyline(&pts, *color, g.px(1.5).max(1));
    }
    g.unclip();
    let first = series.first().map_or(th.border, |s| s.1);
    g.frame(r, th.bg.lerp(first, 0.75));
}

impl App {
    // ---------------- боковая панель ----------------
    pub fn draw_nav(&self, g: &G, ui: &Ui, lay: &Lay) {
        let th = g.th;
        g.fill(lay.nav, th.nav);
        g.glyph(lay.nav_toggle, '\u{E700}', th.text, false);
        if ui.hit == Hit::NavToggle {
            g.round(lay.nav_toggle.inset(g.px(2.0)), g.px(4.0), Some(th.hover), None);
            g.glyph(lay.nav_toggle, '\u{E700}', th.text, false);
        }
        for (i, r) in lay.nav_items.iter().enumerate() {
            let (page, icon, label) = NAV[i];
            let sel = page == ui.page;
            let hov = ui.hit == Hit::Nav(i);
            if sel || hov {
                g.round(r.inset(g.px(3.0)), g.px(5.0), Some(if sel { th.sel } else { th.hover }), None);
            }
            if sel {
                g.round(R::new(r.l + g.px(3.0), r.t + r.h() / 2 - g.px(8.0), r.l + g.px(6.0), r.t + r.h() / 2 + g.px(8.0)), g.px(2.0), Some(th.accent), None);
            }
            let ir = R::new(r.l, r.t, r.l + g.px(NAV_W), r.b);
            g.glyph(ir, icon, if sel { th.accent } else { th.text }, false);
            if ui.nav_open {
                g.text(R::new(r.l + g.px(NAV_W), r.t, r.r - g.px(8.0), r.b), label, Font::Ui, th.text);
            }
        }
    }

    // ---------------- шапка страницы ----------------
    pub fn draw_band(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        g.fill(lay.band, th.bg);
        let title_str;
        let title = if ui.paused && matches!(ui.page, Page::Processes | Page::Details | Page::Connections) {
            title_str = format!("{} · {}", page_title(ui.page), t!("Пауза", "Paused", zh: "已暂停", tw: "已暫停"));
            title_str.as_str()
        } else {
            page_title(ui.page)
        };
        g.text(lay.title, title, Font::Title, th.text);
        if ui.page_has_search() {
            g.round(lay.search, g.px(5.0), Some(th.panel), Some(th.border));
            g.hline(lay.search.l + g.px(5.0), lay.search.r - g.px(5.0), lay.search.b - 1, th.accent.lerp(th.panel, 0.4));
            g.glyph(R::new(lay.search.r - g.px(32.0), lay.search.t, lay.search.r - g.px(4.0), lay.search.b), '\u{E721}', th.dim, true);
        }
        for (r, btn, label, glyph) in &lay.buttons {
            let enabled = self.btn_enabled(ui, d, *btn);
            let active = (*btn == Btn::Pause && ui.paused)
                || (*btn == Btn::HideSys && d.cfg.hide_system)
                || (*btn == Btn::PickWin && ui.picking_window)
                || (*btn == Btn::TreeView && d.cfg.tree_view)
                || (*btn == Btn::Panel && d.cfg.details_panel);
            let hov = enabled && ui.hit == Hit::Button(*btn);
            if active {
                g.round(*r, g.px(5.0), Some(th.sel), Some(th.accent));
            } else if hov {
                g.round(*r, g.px(5.0), Some(th.hover), None);
            }
            let c = if !enabled {
                th.dim.lerp(th.bg, 0.35)
            } else if active {
                th.accent
            } else {
                th.text
            };
            let gr = R::new(r.l + g.px(8.0), r.t, r.l + g.px(30.0), r.b);
            g.glyph(gr, *glyph, if enabled && *btn == Btn::Efficiency { Rgb(48, 209, 88) } else { c }, true);
            if !label.is_empty() {
                g.text(R::new(r.l + g.px(32.0), r.t, r.r - g.px(8.0), r.b), label, Font::Ui, c);
            }
        }
        g.hline(lay.band.l, lay.band.r, lay.band.b - 1, th.border);
    }

    // ---------------- таблица ----------------
    pub fn draw_table(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        let page = ui.page;
        let cols = columns(page);
        let xs = &lay.col_x;
        let area = lay.rows_area;

        // шапка
        let sort = ui.sort_of(page);
        for (i, c) in cols.iter().enumerate() {
            let cell = R::new(xs[i], lay.header.t, xs[i + 1], lay.header.b);
            let mut fill = None;
            if let Some(m) = c.metric {
                let agg = agg_value(d, m);
                fill = Some(heat(&th, agg, 100.0));
            }
            if let Some(f) = fill {
                g.fill(cell, f);
            }
            let hov = ui.hit == Hit::Header(i);
            if hov || sort.0 == i {
                g.fill(cell, if th.dark { th.heat1.lerp(th.bg, 0.45).lerp(fill.unwrap_or(th.bg), 0.5) } else { th.hover });
                if let Some(f) = fill.filter(|_| sort.0 != i) {
                    g.fill(cell, f.lerp(th.text, 0.06));
                }
            }
            let inner = cell.inset(g.px(8.0));
            if let Some(m) = c.metric {
                let val = agg_text(d, m);
                if page == Page::Processes {
                    let top = R::new(inner.l, cell.t + g.px(8.0), inner.r, cell.t + g.px(32.0));
                    g.text_right(top, &val, Font::Big, th.text);
                    g.text_right(R::new(inner.l, cell.t + g.px(32.0), inner.r, cell.b - g.px(4.0)), c.title, Font::Small, th.dim);
                } else {
                    g.text_right(inner, c.title, Font::Semibold, th.text);
                }
            } else if c.align == Align::Right {
                g.text_right(R::new(inner.l, cell.t, inner.r, cell.b - if page == Page::Processes { g.px(4.0) } else { 0 }), c.title, if page == Page::Processes { Font::Small } else { Font::Semibold }, if page == Page::Processes { th.dim } else { th.text });
            } else {
                let lr = R::new(inner.l + if i == 0 { g.px(12.0) } else { 0 }, if page == Page::Processes { cell.b - g.px(28.0) } else { cell.t }, inner.r, cell.b - if page == Page::Processes { g.px(2.0) } else { 0 });
                g.text(lr, c.title, if page == Page::Processes { Font::Small } else { Font::Semibold }, if page == Page::Processes { th.dim } else { th.text });
            }
            if sort.0 == i {
                let ch = if sort.1 { '\u{E70D}' } else { '\u{E70E}' }; // стрелка вниз/вверх
                let ar = R::new(cell.l + (cell.w() - g.px(16.0)) / 2, cell.t + g.px(0.0), cell.l + (cell.w() + g.px(16.0)) / 2, cell.t + g.px(12.0));
                if c.metric.is_some() {
                    g.glyph(ar, ch, th.text, true);
                } else {
                    g.glyph(R::new(cell.r - g.px(24.0), cell.t, cell.r - g.px(4.0), cell.t + g.px(14.0)), ch, th.dim, true);
                }
            }
            if i > 0 {
                g.vline(cell.l, lay.header.t, lay.header.b, th.border);
            }
        }
        g.hline(lay.header.l, lay.header.r, lay.header.b - 1, th.border);
        // граница, под которой курсор (или которую тянут): тонкая линия акцентом
        if let Hit::ColResize(i) = ui.hit {
            if i < lay.col_x.len() {
                g.vline(lay.col_x[i] - 1, lay.header.t, lay.header.b, th.accent);
            }
        }

        // строки
        let row_h = g.px(ROW_H);
        g.clip(area);
        let first = (ui.scroll / row_h as f64).floor().max(0.0) as usize;
        let last = ((ui.scroll + area.h() as f64) / row_h as f64).ceil() as usize + 1;
        for (i, row) in ui.rows.iter().enumerate().skip(first).take(last.saturating_sub(first)) {
            let y = area.t + i as i32 * row_h - ui.scroll as i32;
            if row.header {
                // a section heading: the name over the whole row, no cells
                g.fill(R::new(area.l, y, area.r, y + row_h), th.bg);
                g.text(R::new(xs[0] + g.px(12.0), y, area.r, y + row_h), row.cells.first().map_or("", String::as_str), Font::Semibold, th.accent);
                g.hline(area.l, area.r, y + row_h - 1, th.border);
                continue;
            }
            let selected = ui.is_selected(&row.key);
            let hovered = matches!(ui.hit, Hit::Row(j) | Hit::Chevron(j) if j == i);
            let base = if selected { th.sel } else if hovered { th.hover } else { th.bg };
            g.fill(R::new(area.l, y, xs[cols.len()].min(area.r), y + row_h), base);
            for (ci, c) in cols.iter().enumerate() {
                let cell = R::new(xs[ci], y, xs[ci + 1], y + row_h);
                let mut tc = th.text;
                if let Some(Some((v, scale))) = row.heat.get(ci) {
                    let h = heat(&th, *v, *scale);
                    g.fill(cell, if selected { h.lerp(th.text, 0.07) } else if hovered { h.lerp(th.text, 0.04) } else { h });
                    if *v < 0.05 {
                        tc = th.dim;
                    }
                }
                let text = row.cells.get(ci).map(String::as_str).unwrap_or("");
                let inner = R::new(cell.l + g.px(8.0), cell.t, cell.r - g.px(8.0), cell.b);
                if ci == 0 {
                    let mut x = inner.l + g.px(4.0) + row.depth as i32 * g.px(22.0);
                    if matches!(page, Page::Processes | Page::Users) {
                        if row.expandable {
                            g.glyph(R::new(x - g.px(4.0), y, x + g.px(14.0), y + row_h), if row.expanded { '\u{E70D}' } else { '\u{E76C}' }, th.dim, true);
                        }
                        x += g.px(18.0);
                    }
                    if row.icon_path.is_some() || page == Page::Processes || (page == Page::Users && row.depth > 0) {
                        let sz = g.px(16.0);
                        let ico = row.icon_path.as_deref().and_then(|p| d.res.get(p)).map_or(0, |r| r.icon);
                        g.icon(if ico != 0 { ico } else { d.res.generic_icon }, x, y + (row_h - sz) / 2, sz);
                        x += sz + g.px(8.0);
                    }
                    g.text(R::new(x, y, inner.r, y + row_h), text, Font::Ui, th.text);
                } else if page == Page::Processes && ci == cols.len() - 1 && row.sev > 0 {
                    let col = match row.sev {
                        3 => th.bad,
                        2 => th.warn,
                        _ => th.dim,
                    };
                    g.text(inner, text, Font::Ui, col);
                } else if c.align == Align::Right {
                    g.text_right(inner, text, Font::Ui, tc);
                } else {
                    g.text(inner, text, Font::Ui, tc);
                }
            }
            for ci in 1..cols.len() {
                if cols[ci].metric.is_some() || cols[ci - 1].metric.is_some() {
                    g.vline(xs[ci], y, y + row_h, th.border);
                }
            }
        }
        g.unclip();

        if ui.rows.is_empty() {
            let msg = if ui.search.is_empty() { t!("Нет данных", "No data", ja: "データなし", pt: "Sem dados", zh: "无数据", es: "Sin datos", de: "Keine Daten", fr: "Aucune donnée", tr: "Veri yok", tw: "無資料") } else { t!("Ничего не найдено", "Nothing found", ja: "見つかりません", pt: "Nada encontrado", zh: "未找到任何内容", es: "No se encontró nada", de: "Nichts gefunden", fr: "Aucun résultat", tr: "Bir şey bulunamadı", tw: "找不到任何項目", ko: "검색 결과가 없습니다") };
            g.text_center(R::new(area.l, area.t + g.px(30.0), area.r, area.t + g.px(70.0)), msg, Font::Ui, th.dim);
        }

        // полоса прокрутки
        draw_vbar(g, lay.vbar, ui.rows.len() as f64 * row_h as f64, ui.scroll, ui.drag.is_some() || ui.hit == Hit::VBar);
    }

    // ---------------- панель сведений (инспектор) ----------------
    pub fn draw_detail_panel(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        let p = lay.detail_panel;
        if p.w() <= 0 {
            return;
        }
        g.fill(p, th.nav);
        g.vline(p.l, p.t, p.b, th.border);
        let pad = g.px(12.0);
        let copy_hov = ui.hit == Hit::DetailCopy;
        g.round(lay.detail_copy, g.px(4.0), Some(if copy_hov { th.hover } else { th.panel }), Some(th.border));
        g.text_center(lay.detail_copy, t!("Копир.", "Copy", zh: "复制", tw: "複製"), Font::Small, th.text);

        let rows = ui.selected_rows();
        if !rows.is_empty() {
            let whov = ui.hit == Hit::DetailWatch;
            g.round(lay.detail_watch, g.px(4.0), Some(if whov { th.hover } else { th.panel }), Some(th.border));
            g.text_center(lay.detail_watch, t!("След.", "Watch", zh: "追踪", tw: "追蹤"), Font::Small, th.accent);
        }
        let draw_kv = |y: &mut i32, k: &str, v: &str| {
            let rh = g.px(22.0);
            let kw = g.px(108.0);
            g.text(R::new(p.l + pad, *y, p.l + pad + kw, *y + rh), k, Font::Small, th.dim);
            g.text_right(R::new(p.l + pad + kw, *y, p.r - pad, *y + rh), v, Font::Small, th.text);
            *y += rh;
        };

        if rows.is_empty() {
            g.text(R::new(p.l + pad, p.t + g.px(10.0), lay.detail_copy.l - g.px(8.0), p.t + g.px(32.0)), t!("Обзор системы", "System overview", zh: "系统概览", tw: "系統概覽"), Font::Semibold, th.text);
            g.text(R::new(p.l + pad, p.t + g.px(30.0), p.r - pad, p.t + g.px(48.0)), t!("Выберите процесс для деталей", "Select a process for details", zh: "选择一个进程以查看详情", tw: "選取處理程序以檢視詳細資料"), Font::Small, th.dim);
            g.hline(p.l, p.r, p.t + g.px(54.0), th.border);
            let body = R::new(p.l, p.t + g.px(60.0), p.r, p.b);
            g.clip(body);
            let mut y = body.t + g.px(6.0) - ui.detail_scroll as i32;
            let total_handles: u64 = d.procs.iter().map(|x| x.handles as u64).sum();
            let total_threads: u64 = d.procs.iter().map(|x| x.threads as u64).sum();
            draw_kv(&mut y, t!("ЦП", "CPU", zh: "CPU", tw: "CPU"), &format!("{:.1}%", d.cpu_total));
            draw_kv(&mut y, t!("Память", "Memory", zh: "内存", tw: "記憶體"), &format!("{:.1}%", d.mem_pct));
            draw_kv(&mut y, t!("Диск", "Disk", zh: "磁盘", tw: "磁碟"), &format!("{:.0}% ({})", d.sample.disk_active, fmt_disk_ru(d.sample.disk_read + d.sample.disk_write)));
            draw_kv(&mut y, t!("Процессы", "Processes", zh: "进程数", tw: "處理程序"), &d.procs.len().to_string());
            draw_kv(&mut y, t!("Дескрипторы", "Handles", zh: "句柄总数", tw: "控制代碼"), &group_thousands(total_handles));
            draw_kv(&mut y, t!("Потоки", "Threads", zh: "线程总数", tw: "執行緒"), &group_thousands(total_threads));
            if let Some(gpu0) = d.gpus.first() {
                let mut gs = format!("{:.0}%", gpu0.util);
                if gpu0.low_power {
                    gs += " (D3)";
                } else if let Some(t) = gpu0.temp {
                    gs += &format!(" ({t:.0} °C)");
                }
                draw_kv(&mut y, "GPU 0", &gs);
            }
            if let Some(npu0) = d.npus.first() {
                draw_kv(&mut y, "NPU 0", &format!("{:.0}%", npu0.util));
            }
            if let Some(bat) = &d.battery {
                draw_kv(&mut y, t!("Батарея", "Battery", zh: "电池", tw: "電池"), &format!("{}%", bat.percent));
            }
            draw_kv(&mut y, t!("Утечки", "Leak alerts", zh: "疑似泄漏", tw: "疑似洩漏"), &d.leaks.alerts().len().to_string());
            g.unclip();
            return;
        }

        if rows.len() > 1 {
            let mut pids: Vec<u32> = rows.iter().flat_map(|r| r.pids.iter().copied()).filter(|&x| x > 0).collect();
            pids.sort_unstable();
            pids.dedup();
            let matched: Vec<&Proc> = d.procs.iter().filter(|x| pids.contains(&x.pid)).collect();
            let cpu: f32 = matched.iter().map(|x| x.cpu).sum();
            let mem: u64 = matched.iter().map(|x| x.mem).sum();
            let disk: f64 = matched.iter().map(|x| x.disk).sum();
            let handles: u32 = matched.iter().map(|x| x.handles).sum();
            let threads: u32 = matched.iter().map(|x| x.threads).sum();
            g.text(R::new(p.l + pad, p.t + g.px(10.0), lay.detail_watch.l - g.px(8.0), p.t + g.px(32.0)), t!("Выбрано несколько", "Multiple selected", zh: "多项已选", tw: "已選取多項"), Font::Semibold, th.text);
            g.text(R::new(p.l + pad, p.t + g.px(30.0), p.r - pad, p.t + g.px(48.0)), &tf!("Строк: {} · PID: {}", "Rows: {} · PIDs: {}", zh: "行数：{} · 进程数：{}", tw: "列數：{} · 處理程序：{}", rows.len(), pids.len()), Font::Small, th.dim);
            g.hline(p.l, p.r, p.t + g.px(54.0), th.border);
            let body = R::new(p.l, p.t + g.px(60.0), p.r, p.b);
            g.clip(body);
            let mut y = body.t + g.px(6.0) - ui.detail_scroll as i32;
            draw_kv(&mut y, t!("ЦП", "CPU", zh: "CPU", tw: "CPU"), &fmt_cpu(cpu));
            draw_kv(&mut y, t!("Память", "Memory", zh: "内存", tw: "記憶體"), &fmt_mem(mem));
            draw_kv(&mut y, t!("Диск", "Disk", zh: "磁盘", tw: "磁碟"), &fmt_disk_ru(disk));
            draw_kv(&mut y, t!("Дескрипторы", "Handles", zh: "句柄数", tw: "控制代碼"), &group_thousands(handles as u64));
            draw_kv(&mut y, t!("Потоки", "Threads", zh: "线程数", tw: "執行緒"), &group_thousands(threads as u64));
            g.unclip();
            return;
        }

        let row = &rows[0];
        let title = row.cells.first().map(String::as_str).unwrap_or("");
        let sub = if row.pids.len() == 1 {
            format!("PID {}", row.pids[0])
        } else {
            tf!("Процессов: {}", "{} processes", zh: "进程数：{}", tw: "處理程序數：{}", row.pids.len())
        };
        g.text(R::new(p.l + pad, p.t + g.px(8.0), lay.detail_watch.l - g.px(8.0), p.t + g.px(30.0)), title, Font::Semibold, th.text);
        g.text(R::new(p.l + pad, p.t + g.px(30.0), p.r - pad, p.t + g.px(48.0)), &sub, Font::Small, th.dim);

        for (r, tab) in &lay.detail_tabs {
            let sel = ui.inspect_tab == *tab;
            let hov = ui.hit == Hit::DetailTab(*tab);
            if sel || hov {
                g.round(*r, g.px(4.0), Some(if sel { th.sel } else { th.hover }), None);
            }
            if sel {
                g.hline(r.l + g.px(4.0), r.r - g.px(4.0), r.b - g.px(2.0), th.accent);
            }
            g.text_center(*r, tab.label(), Font::Small, if sel { th.accent } else { th.text });
        }
        let tab_bot = lay.detail_tabs.first().map_or(p.t + g.px(84.0), |(r, _)| r.b + g.px(4.0));
        g.hline(p.l, p.r, tab_bot, th.border);

        let body = R::new(p.l, tab_bot + g.px(4.0), p.r, p.b - g.px(6.0));
        g.clip(body);
        let mut y = body.t + g.px(4.0) - ui.detail_scroll as i32;
        let single = (row.pids.len() == 1).then(|| d.procs.iter().find(|x| x.pid == row.pids[0])).flatten();

        match ui.inspect_tab {
            crate::inspector::InspectTab::Overview => {
                if let Some(pr) = single {
                    let st = if d.suspended.contains(&pr.pid) {
                        t!("Приостановлен", "Suspended", zh: "已挂起", tw: "已暫停")
                    } else if d.efficiency.contains(&pr.pid) {
                        t!("Эффективность", "Efficiency", zh: "能效模式", tw: "效率模式")
                    } else {
                        t!("Работает", "Running", zh: "运行中", tw: "執行中")
                    };
                    draw_kv(&mut y, "PID / PPID", &format!("{} / {}", pr.pid, pr.ppid));
                    draw_kv(&mut y, t!("Пользователь", "User", zh: "用户", tw: "使用者"), &pr.user);
                    draw_kv(&mut y, t!("Состояние", "Status", zh: "状态", tw: "狀態"), st);
                    draw_kv(&mut y, t!("ЦП / Средн.", "CPU / Avg", zh: "CPU / 均值", tw: "CPU / 平均"), &format!("{} / {}", fmt_cpu(pr.cpu), fmt_cpu(pr.avg)));
                    draw_kv(&mut y, t!("Память", "Memory", zh: "内存", tw: "記憶體"), &fmt_mem(pr.mem));
                    draw_kv(&mut y, t!("Выделено", "Commit", zh: "提交大小", tw: "認可大小"), &fmt_mem(pr.commit));
                    draw_kv(&mut y, t!("Диск", "Disk", zh: "磁盘", tw: "磁碟"), &fmt_disk_ru(pr.disk));
                    draw_kv(&mut y, t!("Сеть", "Network", zh: "网络", tw: "網路"), &fmt_net_ru(pr.net, d.etw.is_some()));
                    draw_kv(&mut y, t!("Дескрипторы", "Handles", zh: "句柄数", tw: "控制代碼"), &group_thousands(pr.handles as u64));
                    draw_kv(&mut y, t!("Потоки", "Threads", zh: "线程数", tw: "執行緒"), &group_thousands(pr.threads as u64));
                    if let Some(deep) = ui.inspect_cache.as_ref().filter(|c| c.pid == pr.pid && c.birth == pr.birth_ticks) {
                        draw_kv(&mut y, t!("Целостность", "Integrity", zh: "完整性级别", tw: "完整性層級"), deep.security.integrity);
                        draw_kv(&mut y, t!("Права админа", "Elevated", zh: "管理员提权", tw: "系統管理員權限"), deep.security.elevated.map_or("—", |e| if e { t!("Да", "Yes", zh: "是", tw: "是") } else { t!("Нет", "No", zh: "否", tw: "否") }));
                        draw_kv(&mut y, t!("Архитектура", "Arch", zh: "架构", tw: "架構"), deep.security.arch);
                        draw_kv(&mut y, t!("Сеанс", "Session", zh: "会话 ID", tw: "工作階段 ID"), &deep.security.session_id.map_or_else(|| "—".into(), |s| s.to_string()));
                        if let Some(sha) = &deep.security.sha256 {
                            let short = format!("{}…", &sha[..sha.len().min(16)]);
                            draw_kv(&mut y, "SHA-256", &short);
                        }
                    } else {
                        y += g.px(4.0);
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(18.0)), t!("Откройте вкладку справа для токена/SHA-256", "Switch to Modules/Env/Files to load token & hash", zh: "切换到右侧标签可按需加载令牌与 SHA-256", tw: "切換至右側分頁可按需載入權杖與 SHA-256"), Font::Small, th.dim);
                        y += g.px(20.0);
                    }
                    let inner_w = p.w() - pad * 2;
                    if let Some(svcs) = d.svc_pids.get(&pr.pid)
                        && !svcs.is_empty()
                    {
                        y += g.px(6.0);
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(18.0)), t!("Службы", "Services", zh: "承载服务", tw: "承載服務"), Font::Small, th.dim);
                        y += g.px(18.0);
                        let txt = svcs.join(", ");
                        let h = g.wrap_h(&txt, Font::Small, inner_w);
                        g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + h), &txt, Font::Small, th.text);
                        y += h + g.px(4.0);
                    }
                    if let Some(exe) = &pr.exe {
                        y += g.px(6.0);
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(18.0)), t!("Путь", "Executable", zh: "可执行路径", tw: "執行檔路徑"), Font::Small, th.dim);
                        y += g.px(18.0);
                        let h = g.wrap_h(exe, Font::Small, inner_w);
                        g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + h), exe, Font::Small, th.text);
                        y += h + g.px(4.0);
                    }
                    let cmd = process_cmd(d, pr.pid);
                    if !cmd.is_empty()
                    {
                        y += g.px(6.0);
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(18.0)), t!("Командная строка", "Command line", zh: "命令行", tw: "命令列"), Font::Small, th.dim);
                        y += g.px(18.0);
                        let h = g.wrap_h(&cmd, Font::Small, inner_w);
                        g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + h), &cmd, Font::Small, th.text);
                        y += h + g.px(4.0);
                    }
                    if !pr.reasons.is_empty() {
                        y += g.px(6.0);
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(18.0)), t!("Предупреждения", "Flags", zh: "风险提示", tw: "風險提示"), Font::Small, th.warn);
                        y += g.px(18.0);
                        for rsn in &pr.reasons {
                            let h = g.wrap_h(&rsn.text, Font::Small, inner_w);
                            g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + h), &rsn.text, Font::Small, if rsn.sev >= 3 { th.bad } else { th.warn });
                            y += h + g.px(2.0);
                        }
                    }
                } else {
                    let grp: Vec<&Proc> = d.procs.iter().filter(|x| row.pids.contains(&x.pid)).collect();
                    let cpu: f32 = grp.iter().map(|x| x.cpu).sum();
                    let mem: u64 = grp.iter().map(|x| x.mem).sum();
                    let disk: f64 = grp.iter().map(|x| x.disk).sum();
                    let handles: u32 = grp.iter().map(|x| x.handles).sum();
                    let threads: u32 = grp.iter().map(|x| x.threads).sum();
                    draw_kv(&mut y, t!("Процессы", "Processes", zh: "进程数", tw: "處理程序"), &row.pids.len().to_string());
                    draw_kv(&mut y, t!("ЦП", "CPU", zh: "CPU", tw: "CPU"), &fmt_cpu(cpu));
                    draw_kv(&mut y, t!("Память", "Memory", zh: "内存", tw: "記憶體"), &fmt_mem(mem));
                    draw_kv(&mut y, t!("Диск", "Disk", zh: "磁盘", tw: "磁碟"), &fmt_disk_ru(disk));
                    draw_kv(&mut y, t!("Дескрипторы", "Handles", zh: "句柄数", tw: "控制代碼"), &group_thousands(handles as u64));
                    draw_kv(&mut y, t!("Потоки", "Threads", zh: "线程数", tw: "執行緒"), &group_thousands(threads as u64));
                    y += g.px(8.0);
                    let pids_txt = row.pids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ");
                    let h = g.wrap_h(&pids_txt, Font::Small, p.w() - pad * 2);
                    g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(18.0)), "PIDs", Font::Small, th.dim);
                    y += g.px(18.0);
                    g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + h), &pids_txt, Font::Small, th.text);
                }
            }
            crate::inspector::InspectTab::Modules => {
                let Some(pr) = single else {
                    g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + g.px(60.0)), t!("Разверните группу и выберите один процесс.", "Expand the group and select a single process.", zh: "请展开分组并选择单个进程。", tw: "請展開群組並選取單一處理程序。"), Font::Small, th.dim);
                    g.unclip();
                    return;
                };
                if let Some(deep) = ui.inspect_cache.as_ref().filter(|c| c.pid == pr.pid && c.birth == pr.birth_ticks) {
                    if deep.modules.is_empty() {
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(24.0)), t!("Модули недоступны (нет прав)", "Modules unavailable (access denied)", zh: "无法枚举模块（权限不足）", tw: "無法列舉模組（權限不足）"), Font::Small, th.dim);
                    } else {
                        for (mi, m) in deep.modules.iter().enumerate() {
                            let rh = g.px(20.0);
                            if y + rh >= body.t && y <= body.b {
                                g.text(R::new(p.l + pad, y, p.r - pad - g.px(96.0), y + rh), &m.name, Font::Small, th.text);
                                // the signature mark fills in as the background check reaches the module
                                let (mark, col) = match crate::inspector::module_sig(pr.pid, pr.birth_ticks, mi) {
                                    crate::suspect::Sig::Signed => ("✓", crate::ui::Rgb(0x4C, 0xAF, 0x50)),
                                    crate::suspect::Sig::Invalid => ("✗", crate::ui::Rgb(0xE5, 0x39, 0x35)),
                                    crate::suspect::Sig::Unsigned => ("–", th.dim),
                                    crate::suspect::Sig::Unknown => ("", th.dim),
                                };
                                g.text(R::new(p.r - pad - g.px(96.0), y, p.r - pad - g.px(64.0), y + rh), mark, Font::Small, col);
                                g.text_right(R::new(p.r - pad - g.px(64.0), y, p.r - pad, y + rh), &format!("{} KB", m.size_kb), Font::Small, th.dim);
                            }
                            y += rh;
                            if y > body.b {
                                break;
                            }
                        }
                    }
                }
            }
            crate::inspector::InspectTab::Threads => {
                let Some(pr) = single else {
                    g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + g.px(60.0)), t!("Разверните группу и выберите один процесс.", "Expand the group and select a single process.", zh: "请展开分组并选择单个进程。", tw: "請展開群組並選取單一處理程序。"), Font::Small, th.dim);
                    g.unclip();
                    return;
                };
                if let Some(deep) = ui.inspect_cache.as_ref().filter(|c| c.pid == pr.pid && c.birth == pr.birth_ticks) {
                    if deep.threads.is_empty() {
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(24.0)), t!("Нет доступных потоков", "No threads enumerated", zh: "未读取到线程列表", tw: "未讀取到執行緒清單"), Font::Small, th.dim);
                    } else {
                        for t_ent in &deep.threads {
                            let rh = g.px(20.0);
                            if y + rh >= body.t && y <= body.b {
                                g.text(R::new(p.l + pad, y, p.r - pad - g.px(80.0), y + rh), &format!("TID {}", t_ent.tid), Font::Small, th.text);
                                g.text_right(R::new(p.r - pad - g.px(80.0), y, p.r - pad, y + rh), &format!("Prio {}", t_ent.prio), Font::Small, th.dim);
                            }
                            y += rh;
                            if y > body.b {
                                break;
                            }
                        }
                    }
                }
            }
            crate::inspector::InspectTab::Network => {
                let Some(pr) = single else {
                    g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + g.px(60.0)), t!("Разверните группу и выберите один процесс.", "Expand the group and select a single process.", zh: "请展开分组并选择单个进程。", tw: "請展開群組並選取單一處理程序。"), Font::Small, th.dim);
                    g.unclip();
                    return;
                };
                let conns = ui
                    .inspect_cache
                    .as_ref()
                    .filter(|c| c.pid == pr.pid && c.birth == pr.birth_ticks)
                    .map(|c| &c.conns);
                if let Some(list) = conns {
                    if list.is_empty() {
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(24.0)), t!("Активных соединений нет", "No active sockets", zh: "暂无活动网络连接", tw: "目前無使用中的網路連線"), Font::Small, th.dim);
                    } else {
                        for line in list {
                            let h = g.wrap_h(line, Font::Small, p.w() - pad * 2);
                            if y + h >= body.t && y <= body.b {
                                g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + h), line, Font::Small, th.text);
                            }
                            y += h + g.px(4.0);
                            if y > body.b {
                                break;
                            }
                        }
                    }
                }
            }
            crate::inspector::InspectTab::Env => {
                let Some(pr) = single else {
                    g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + g.px(60.0)), t!("Разверните группу и выберите один процесс.", "Expand the group and select a single process.", zh: "请展开分组并选择单个进程。", tw: "請展開群組並選取單一處理程序。"), Font::Small, th.dim);
                    g.unclip();
                    return;
                };
                if let Some(deep) = ui.inspect_cache.as_ref().filter(|c| c.pid == pr.pid && c.birth == pr.birth_ticks) {
                    if deep.env.is_empty() {
                        g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + g.px(48.0)), t!("Среда недоступна (WoW64 / системный процесс / нет прав)", "Environment unavailable (WoW64 / protected / access denied)", zh: "无法读取环境变量（32位进程或权限不足）", tw: "無法讀取環境變數（32位元處理程序或權限不足）"), Font::Small, th.dim);
                    } else {
                        for (k, v) in &deep.env {
                            let line = format!("{k} = {v}");
                            let h = g.wrap_h(&line, Font::Small, p.w() - pad * 2);
                            if y + h >= body.t && y <= body.b {
                                g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + h), &line, Font::Small, th.text);
                            }
                            y += h + g.px(4.0);
                            if y > body.b {
                                break;
                            }
                        }
                    }
                }
            }
            crate::inspector::InspectTab::Files => {
                let Some(pr) = single else {
                    g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + g.px(60.0)), t!("Разверните группу и выберите один процесс.", "Expand the group and select a single process.", zh: "请展开分组并选择单个进程。", tw: "請展開群組並選取單一處理程序。"), Font::Small, th.dim);
                    g.unclip();
                    return;
                };
                if let Some(deep) = ui.inspect_cache.as_ref().filter(|c| c.pid == pr.pid && c.birth == pr.birth_ticks) {
                    if deep.open_files.is_empty() {
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(24.0)), t!("Открытых файлов не найдено", "No open disk files found", zh: "未发现打开的磁盘文件句柄", tw: "未發現開啟的磁碟檔案控制代碼"), Font::Small, th.dim);
                    } else {
                        for f in &deep.open_files {
                            let h = g.wrap_h(f, Font::Small, p.w() - pad * 2);
                            if y + h >= body.t && y <= body.b {
                                g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + h), f, Font::Small, th.text);
                            }
                            y += h + g.px(4.0);
                            if y > body.b {
                                break;
                            }
                        }
                    }
                }
            }
            crate::inspector::InspectTab::Handles => {
                let Some(pr) = single else {
                    g.text_wrapped(R::new(p.l + pad, y, p.r - pad, y + g.px(60.0)), t!("Разверните группу и выберите один процесс.", "Expand the group and select a single process.", zh: "请展开分组并选择单个进程。", tw: "請展開群組並選取單一處理程序。"), Font::Small, th.dim);
                    g.unclip();
                    return;
                };
                if let Some(deep) = ui.inspect_cache.as_ref().filter(|c| c.pid == pr.pid && c.birth == pr.birth_ticks) {
                    if deep.handles.is_empty() {
                        g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(24.0)), t!("Таблица дескрипторов недоступна", "The handle table could not be read", zh: "句柄表不可读", tw: "無法讀取控制代碼表"), Font::Small, th.dim);
                    } else {
                        for (ty, n) in &deep.handles {
                            if y + g.px(20.0) >= body.t && y <= body.b {
                                g.text(R::new(p.l + pad, y, p.r - pad, y + g.px(20.0)), &format!("{ty}  ×{n}"), Font::Small, th.text);
                            }
                            y += g.px(20.0);
                            if y > body.b {
                                break;
                            }
                        }
                    }
                }
            }
        }
        g.unclip();
    }

    // ---------------- «Журнал» (5-секундная шкала и слежение) ----------------
    pub fn draw_history(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        let area = lay.hist_graph;
        if area.w() <= 0 || area.h() <= 0 {
            return;
        }
        g.clip(area);
        match ui.hist_mode {
            HistMode::Timeline => {
                if d.frames5.len() < 2 {
                    let msg = if d.frames5.is_empty() {
                        t!("Сбор 5-секундной истории… Первая точка появится через ~5 с.", "Collecting 5-second history… First sample arrives in ~5 s.", zh: "正在采集 5 秒精度历史… 约 5 秒后出现首条采样点。", tw: "正在收集 5 秒精度歷程… 約 5 秒後顯示第一筆取樣。")
                    } else {
                        t!("Ожидание следующей 5-секундной точки…", "Waiting for second 5-second sample…", zh: "等待下一条 5 秒采样点…", tw: "等待下一筆 5 秒取樣…")
                    };
                    let card = R::new(area.l, area.t + g.px(12.0), area.r, area.t + g.px(74.0));
                    g.round(card, g.px(6.0), Some(th.panel), Some(th.border));
                    g.text_center(card, msg, Font::Ui, th.dim);
                    g.unclip();
                    return;
                }
                let cap = ui.hist_range.max_frames();
                let start = d.frames5.len().saturating_sub(cap);
                let raw: Vec<&crate::history::Frame5s> = d.frames5.iter().skip(start).collect();
                let buckets = (area.w() as usize / 2).clamp(120, 480);
                let win = crate::history::downsample_frames(&raw, buckets);
                let n = win.len();
                let banner_h = g.px(36.0);
                let banner = R::new(area.l, area.t, area.r, area.t + banner_h);
                g.round(banner, g.px(6.0), Some(th.panel), Some(th.border));

                let mut cpu = Vec::with_capacity(n);
                let mut mem = Vec::with_capacity(n);
                let mut gpu = Vec::with_capacity(n);
                let mut disk_k = Vec::with_capacity(n);
                let mut net_k = Vec::with_capacity(n);
                for f in &win {
                    cpu.push(f.cpu_pct());
                    mem.push(f.mem_pct());
                    gpu.push(f.gpu_pct());
                    disk_k.push(f.disk_kbs as f32);
                    net_k.push(f.net_kbs as f32);
                }

                let top_t = banner.b + g.px(26.0);
                let gap = g.px(34.0);
                let half_h = ((area.b - top_t - gap) / 2).max(g.px(80.0));
                let g1 = R::new(area.l, top_t, area.r, top_t + half_h);
                let g2 = R::new(area.l, g1.b + gap, area.r, (g1.b + gap + half_h).min(area.b));

                let hover_idx = ui.hist_hover.and_then(|hx| {
                    (hx >= area.l && hx <= area.r && area.w() > 0 && n > 1).then(|| {
                        let rel = ((hx - area.l) as f64 / area.w() as f64).clamp(0.0, 1.0);
                        (rel * (n - 1) as f64).round() as usize
                    })
                });
                let focus = hover_idx.unwrap_or(n - 1);
                let fr = &win[focus];
                let tstr = crate::history::fmt_local_hms(fr.ts);
                let top_lbl = if fr.top_name.is_empty() {
                    "—".to_string()
                } else {
                    format!("{} ({:.1}%)", fr.top_name, fr.top_cpu_x10 as f32 / 10.0)
                };
                let summary = format!(
                    "{}  ·  CPU {:.1}%  ·  Mem {:.1}%  ·  GPU {:.1}%  ·  Disk {:.0}% ({} KB/s)  ·  Net {} KB/s  ·  Top: {}",
                    tstr,
                    fr.cpu_pct(),
                    fr.mem_pct(),
                    fr.gpu_pct(),
                    fr.disk_active_pct(),
                    fr.disk_kbs,
                    fr.net_kbs,
                    top_lbl
                );
                g.text(banner.inset(g.px(10.0)), &summary, Font::Small, th.text);

                let c_cpu = series_color(0, th.dark);
                let c_mem = series_color(2, th.dark);
                let c_gpu = series_color(4, th.dark);
                let peak_txt = crate::history::peak_cpu_frame(&win).map_or_else(String::new, |pk| {
                    let who = if pk.top_name.is_empty() { "CPU" } else { pk.top_name.as_str() };
                    format!(" · Peak: {who} {:.1}% @ {}", pk.cpu_pct(), crate::history::fmt_local_hms(pk.ts))
                });
                let hdr1 = format!(
                    "{}{}",
                    tf!("ЦП / Память / GPU ({} · {} точек)", "CPU / Memory / GPU ({} · {} pts)", zh: "CPU / 内存 / GPU（{} · {} 点）", tw: "CPU / 記憶體 / GPU（{} · {} 點）", ui.hist_range.label(), raw.len()),
                    peak_txt
                );
                g.text(R::new(g1.l, g1.t - g.px(22.0), g1.r - g.px(48.0), g1.t), &hdr1, Font::Small, th.dim);
                g.text_right(R::new(g1.r - g.px(48.0), g1.t - g.px(22.0), g1.r, g1.t), "100%", Font::Small, th.dim);
                draw_timeline_graph(g, g1, &[(&cpu, c_cpu), (&mem, c_mem), (&gpu, c_gpu)], 100.0);

                let io_max = disk_k.iter().chain(net_k.iter()).copied().fold(128.0f32, f32::max) * 1.15;
                g.text(R::new(g2.l, g2.t - g.px(22.0), g2.r - g.px(120.0), g2.t), t!("Диск / Сеть (КБ/с)", "Disk / Network throughput (KB/s)", zh: "磁盘 / 网络吞吐 (KB/s)", tw: "磁碟 / 網路輸送量 (KB/s)"), Font::Small, th.dim);
                g.text_right(R::new(g2.r - g.px(120.0), g2.t - g.px(22.0), g2.r, g2.t), &format!("{:.0} KB/s", io_max), Font::Small, th.dim);
                draw_timeline_graph(g, g2, &[(&disk_k, series_color(3, th.dark)), (&net_k, series_color(1, th.dark))], io_max);

                if hover_idx.is_some() && n > 1 {
                    let cx = area.l + (focus as i32 * area.w()) / (n - 1) as i32;
                    g.vline(cx, g1.t, g1.b, th.accent);
                    g.vline(cx, g2.t, g2.b, th.accent);
                }
            }
            HistMode::Watch => {
                let Some(w) = &d.watch else {
                    let card = R::new(area.l, area.t + g.px(12.0), area.r, area.t + g.px(74.0));
                    g.round(card, g.px(6.0), Some(th.panel), Some(th.border));
                    g.text_center(card, t!("Слежение не выбрано. Выберите процесс на вкладке «Процессы»/«Подробности» и нажмите «След.».", "No process watched yet. Select a process in Processes/Details and click Watch.", zh: "尚未选择追踪目标。请在「进程」或「详细信息」页选中进程并点击「追踪」。", tw: "尚未選取追蹤目標。請在「處理程序」或「詳細資料」頁選取處理程序並點擊「追蹤」。"), Font::Ui, th.dim);
                    g.unclip();
                    return;
                };
                let banner_h = g.px(48.0);
                let banner = R::new(area.l, area.t, area.r, area.t + banner_h);
                g.round(banner, g.px(6.0), Some(th.panel), Some(th.border));

                let n = w.points.len();
                let hover_idx = ui.hist_hover.and_then(|hx| {
                    (hx >= area.l && hx <= area.r && area.w() > 0 && n > 1).then(|| {
                        let rel = ((hx - area.l) as f64 / area.w() as f64).clamp(0.0, 1.0);
                        (rel * (n - 1) as f64).round() as usize
                    })
                });
                let focus = hover_idx.unwrap_or_else(|| n.saturating_sub(1));
                let cur = w.points.get(focus).copied().unwrap_or_default();
                let head = format!(
                    "{}  ·  PIDs: {}  ·  @ {} (started {})",
                    w.display_name,
                    cur.pids,
                    crate::history::fmt_local_hms(cur.ts),
                    crate::history::fmt_local_hms(w.started_ts)
                );
                let stats = format!(
                    "CPU: {:.1}%  ·  Mem: {:.1} MB  ·  Disk: {:.0} KB/s  ·  Net: {:.0} KB/s  ·  Handles: {}  ·  Threads: {}",
                    cur.cpu, cur.mem_mb, cur.disk_kbs, cur.net_kbs, cur.handles, cur.threads
                );
                g.text(R::new(banner.l + g.px(12.0), banner.t + g.px(4.0), banner.r - g.px(12.0), banner.t + g.px(24.0)), &head, Font::Semibold, th.text);
                g.text(R::new(banner.l + g.px(12.0), banner.t + g.px(24.0), banner.r - g.px(12.0), banner.b - g.px(4.0)), &stats, Font::Small, th.dim);

                if n < 2 {
                    g.text_center(R::new(area.l, banner.b + g.px(20.0), area.r, banner.b + g.px(60.0)), t!("Накопление точек слежения…", "Collecting watch samples…", zh: "正在积累进程追踪采样…", tw: "正在累積處理程序追蹤取樣…"), Font::Ui, th.dim);
                    g.unclip();
                    return;
                }

                let mut cpu = Vec::with_capacity(n);
                let mut mem = Vec::with_capacity(n);
                let mut handles = Vec::with_capacity(n);
                let mut threads = Vec::with_capacity(n);
                for pt in &w.points {
                    cpu.push(pt.cpu);
                    mem.push(pt.mem_mb);
                    handles.push(pt.handles as f32);
                    threads.push(pt.threads as f32);
                }

                let top_t = banner.b + g.px(26.0);
                let gap = g.px(28.0);
                let h = ((area.b - top_t - gap * 2) / 3).max(g.px(64.0));
                let g1 = R::new(area.l, top_t, area.r, top_t + h);
                let g2 = R::new(area.l, g1.b + gap, area.r, g1.b + gap + h);
                let g3 = R::new(area.l, g2.b + gap, area.r, (g2.b + gap + h).min(area.b));

                let cpu_max = cpu.iter().copied().fold(25.0f32, f32::max).clamp(10.0, 100.0);
                g.text(R::new(g1.l, g1.t - g.px(20.0), g1.r, g1.t), "CPU %", Font::Small, th.dim);
                draw_timeline_graph(g, g1, &[(&cpu, series_color(0, th.dark))], cpu_max);

                let mem_max = (mem.iter().copied().fold(32.0f32, f32::max) * 1.15).max(16.0);
                g.text(R::new(g2.l, g2.t - g.px(20.0), g2.r - g.px(100.0), g2.t), t!("Память (МБ)", "Memory (MB)", zh: "内存 (MB)", tw: "記憶體 (MB)"), Font::Small, th.dim);
                g.text_right(R::new(g2.r - g.px(100.0), g2.t - g.px(20.0), g2.r, g2.t), &format!("{:.0} MB", mem_max), Font::Small, th.dim);
                draw_timeline_graph(g, g2, &[(&mem, series_color(2, th.dark))], mem_max);

                let ht_max = handles.iter().chain(threads.iter()).copied().fold(64.0f32, f32::max) * 1.15;
                g.text(R::new(g3.l, g3.t - g.px(20.0), g3.r - g.px(100.0), g3.t), t!("Дескрипторы и потоки", "Handles & Threads", zh: "句柄与线程数", tw: "控制代碼與執行緒數"), Font::Small, th.dim);
                g.text_right(R::new(g3.r - g.px(100.0), g3.t - g.px(20.0), g3.r, g3.t), &format!("{:.0}", ht_max), Font::Small, th.dim);
                draw_timeline_graph(g, g3, &[(&handles, series_color(3, th.dark)), (&threads, series_color(4, th.dark))], ht_max);

                if hover_idx.is_some() {
                    let cx = area.l + (focus as i32 * area.w()) / (n - 1) as i32;
                    g.vline(cx, g1.t, g1.b, th.accent);
                    g.vline(cx, g2.t, g2.b, th.accent);
                    g.vline(cx, g3.t, g3.b, th.accent);
                }
            }
            HistMode::Table => {}
        }
        g.unclip();
    }

    // ---------------- «Что тормозит» ----------------
    pub fn draw_insights(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        let mut y = lay.body.t + g.px(16.0) - ui.scroll as i32;
        let w = (lay.body.w() - g.px(48.0)).min(g.px(900.0));
        g.clip(lay.body);
        for h in d.hints() {
            let th_h = g.wrap_h(&h, Font::Ui, w - g.px(32.0)) + g.px(24.0);
            let r = R::new(lay.body.l + g.px(24.0), y, lay.body.l + g.px(24.0) + w, y + th_h);
            g.round(r, g.px(6.0), Some(th.panel), Some(th.border));
            g.text_wrapped(R::new(r.l + g.px(16.0), r.t + g.px(12.0), r.r - g.px(16.0), r.b - g.px(12.0)), &h, Font::Ui, th.text);
            y += th_h + g.px(10.0);
        }
        g.unclip();
    }

    // ---------------- «Параметры» ----------------
    pub fn draw_settings(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        g.clip(lay.body);
        for (r, id) in &lay.setting_cards {
            g.round(*r, g.px(6.0), Some(th.panel), Some(th.border));
            let (title, desc) = setting_text(*id);
            g.text(R::new(r.l + g.px(16.0), r.t + g.px(8.0), r.r - g.px(220.0), r.t + g.px(30.0)), title, Font::Semibold, th.text);
            g.text(R::new(r.l + g.px(16.0), r.t + g.px(30.0), r.r - g.px(220.0), r.b - g.px(6.0)), &desc, Font::Small, th.dim);
            let ctl = R::new(r.r - g.px(200.0), r.t, r.r - g.px(16.0), r.b);
            match id {
                SettingId::Theme => {
                    let seg = [t!("Светлая", "Light", ja: "ライト", pt: "Claro", zh: "浅色", es: "Claro", de: "Hell", fr: "Clair", tr: "Açık", tw: "淺色"), t!("Тёмная", "Dark", ja: "ダーク", pt: "Escuro", zh: "深色", es: "Oscuro", de: "Dunkel", fr: "Sombre", tr: "Koyu", tw: "深色"), t!("Системная", "System", ja: "システム", pt: "Sistema", zh: "系统", es: "Sistema", fr: "Système", tr: "Sistem", tw: "系統")];
                    let sw = ctl.w() / 3;
                    for (i, s) in seg.iter().enumerate() {
                        let sr = R::new(ctl.l + i as i32 * sw, r.t + g.px(14.0), ctl.l + (i as i32 + 1) * sw, r.b - g.px(14.0));
                        let on = d.cfg.theme as usize == i;
                        g.round(sr, g.px(4.0), Some(if on { th.accent } else { th.bg }), Some(th.border));
                        g.text_center(sr, s, Font::Small, if on { if th.dark { Rgb(0, 0, 0) } else { Rgb(255, 255, 255) } } else { th.text });
                    }
                }
                _ => {
                    let on = setting_on(*id, d);
                    let enabled = !(*id == SettingId::Etw && !d.is_admin);
                    let t = R::new(ctl.r - g.px(44.0), r.t + r.h() / 2 - g.px(10.0), ctl.r, r.t + r.h() / 2 + g.px(10.0));
                    g.round(t, g.px(10.0), Some(if on { th.accent } else { th.bg }), Some(if on { th.accent } else { th.dim }));
                    let kn = g.px(7.0);
                    let cx = if on { t.r - g.px(11.0) } else { t.l + g.px(11.0) };
                    g.round(R::new(cx - kn, t.t + g.px(10.0) - kn, cx + kn, t.t + g.px(10.0) + kn), kn, Some(if on { if th.dark { Rgb(0, 0, 0) } else { Rgb(255, 255, 255) } } else { th.dim }), None);
                    if !enabled {
                        g.text_right(R::new(ctl.l, r.t, t.l - g.px(10.0), r.b), t!("нужен администратор", "administrator needed", ja: "管理者権限が必要です", pt: "requer administrador", zh: "需要管理员权限", es: "se necesita administrador", de: "Administrator erforderlich", fr: "droits d’administrateur requis", tr: "yönetici izni gerekiyor", tw: "需要系統管理員權限"), Font::Small, th.dim);
                    }
                }
            }
        }
        g.unclip();
        let _ = ui;
    }

    // ---------------- «Производительность» ----------------
    pub fn draw_performance(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        let items = perf_items(d);
        let sel_idx = items.iter().position(|i| i.kind == ui.perf_sel).unwrap_or(0);
        // «Сводка графиков»: только графики, без списка слева и без чисел под ними
        let summary = d.cfg.summary;
        g.fill(lay.perf_list, th.bg);
        for (i, r) in lay.perf_items.iter().enumerate() {
            let it = &items[i];
            let sel = sel_idx == i;
            let hov = ui.hit == Hit::PerfItem(i);
            if sel || hov {
                g.round(r.inset(g.px(2.0)), g.px(6.0), Some(if sel { th.sel } else { th.hover }), None);
            }
            let thumb = R::new(r.l + g.px(10.0), r.t + g.px(10.0), r.l + g.px(10.0) + g.px(72.0), r.b - g.px(10.0));
            draw_graph(g, thumb, it.thumb.as_deref().unwrap_or(&it.graphs[0].series), None, it.graphs[0].ymax, false);
            let tx = thumb.r + g.px(10.0);
            g.text(R::new(tx, r.t + g.px(10.0), r.r - g.px(6.0), r.t + g.px(30.0)), &it.title, Font::Ui, th.text);
            g.text(R::new(tx, r.t + g.px(30.0), r.r - g.px(6.0), r.t + g.px(48.0)), &it.line1, Font::Small, th.dim);
            g.text(R::new(tx, r.t + g.px(46.0), r.r - g.px(6.0), r.t + g.px(64.0)), &it.line2, Font::Small, th.dim);
        }
        if !summary {
            g.vline(lay.perf_list.r, lay.perf_list.t, lay.perf_list.b, th.border);
        }

        let m = lay.perf_main;
        let it = &items[sel_idx];
        let gap = g.px(16.0);
        let name_w = device_width(m.w(), g.text_w(&it.big_title, Font::Huge), g.text_w(&it.device, Font::Big), gap);
        let split = m.r - name_w;
        // text_w (GetTextExtentPoint32W) меряет на несколько px шире, чем нужно DrawTextW, так что запас не нужен
        let title_r = if name_w > 0 { split - gap } else { m.r }; // нет подписи — нет и зазора

        if summary {
            g.text(R::new(m.l, m.t, title_r, m.t + g.px(48.0)), &it.big_title, Font::Huge, th.text);
            g.text_right(R::new(split, m.t + g.px(10.0), m.r, m.t + g.px(40.0)), &it.device, Font::Big, th.text);
            let block_h = (m.h() - g.px(78.0)).max(g.px(60.0));
            let block = R::new(m.l, m.t + g.px(56.0), m.r, m.t + g.px(56.0) + block_h);
            self.draw_graph_block(g, it, block);
            g.text(R::new(m.l, block.b + g.px(2.0), m.l + g.px(200.0), block.b + g.px(20.0)), &graph_span(d.tick_ms), Font::Small, th.dim);
            g.text_right(R::new(m.r - g.px(100.0), block.b + g.px(2.0), m.r, block.b + g.px(20.0)), "0", Font::Small, th.dim);
            return;
        }

        let pl = perf_layout(m, g.s, it.metrics());
        let sy = ui.scroll.round() as i32;
        let shift = |r: R| R::new(r.l, r.t - sy, r.r, r.b - sy);
        let clip = R::new(lay.perf_list.r + g.px(1.0), lay.perf_main.t, lay.body.r, lay.perf_main.b);
        g.with_clip(clip, || {
            g.text(shift(R::new(m.l, m.t, title_r, m.t + g.px(48.0))), &it.big_title, Font::Huge, th.text);
            g.text_right(shift(R::new(split, m.t + g.px(10.0), m.r, m.t + g.px(40.0))), &it.device, Font::Big, th.text);

            let block = shift(pl.graph);
            self.draw_graph_block(g, it, block);
            g.text(R::new(m.l, block.b + g.px(2.0), m.l + g.px(200.0), block.b + g.px(20.0)), &graph_span(d.tick_ms), Font::Small, th.dim);
            g.text_right(R::new(m.r - g.px(100.0), block.b + g.px(2.0), m.r, block.b + g.px(20.0)), "0", Font::Small, th.dim);
            if let Some((cap, segs)) = &it.composition {
                let cy = pl.comp_y - sy;
                g.text(R::new(m.l, cy, m.r, cy + g.px(18.0)), cap, Font::Small, th.dim);
                let br = R::new(m.l, cy + g.px(22.0), m.r, cy + g.px(22.0) + g.px(28.0));
                g.fill(br, th.bg.lerp(th.text, 0.06));
                let mut x = br.l;
                for (frac, color) in segs {
                    let w = (br.w() as f32 * frac) as i32;
                    g.fill(R::new(x, br.t, (x + w).min(br.r), br.b), *color);
                    x += w;
                }
                g.frame(br, th.border);
            }
            // крупные показатели слева и перечень сведений справа
            let (mut bx, mut by) = (m.l, pl.stats_y - sy);
            for (i, (label, value)) in it.stats.iter().enumerate() {
                let col_i = i % pl.stat_cols;
                if i > 0 && col_i == 0 {
                    bx = m.l;
                    by += g.px(66.0);
                }
                let lbl_r = (bx + pl.col_w).min(pl.stats_r);
                let val_r = if col_i + 1 < pl.stat_cols { (bx + pl.col_w + pl.col_gap - g.px(6.0)).min(pl.stats_r) } else { pl.stats_r };
                g.text(R::new(bx, by, lbl_r, by + g.px(18.0)), label, Font::Small, th.dim);
                g.text(R::new(bx, by + g.px(18.0), val_r, by + g.px(48.0)), value, Font::Big, th.text);
                bx += pl.col_w + pl.col_gap;
            }
            let mut ry = pl.facts_y - sy;
            for (k, v) in &it.facts {
                g.text(R::new(pl.facts_x, ry, pl.facts_x + pl.key_w, ry + g.px(22.0)), k, Font::Small, th.dim);
                g.text(R::new(pl.facts_x + pl.key_w, ry, m.r, ry + g.px(22.0)), v, Font::Small, th.text);
                ry += g.px(22.0);
            }
        });

        draw_vbar(g, lay.vbar, pl.content_h as f64, ui.scroll, ui.drag.is_some() || ui.hit == Hit::VBar);
    }

    /// Графики страницы: один большой, два друг под другом или сетка 2×N.
    fn draw_graph_block(&self, g: &G, it: &PerfItem, r: R) {
        let gap = g.px(10.0);
        let one = |gs: &GraphSpec, rr: R| {
            let lab = g.px(18.0);
            let (lbl_r, rhs_l) = split_header(rr.l, rr.r, g.text_w(&gs.label, Font::Small) + g.px(4.0), g.text_w(&gs.right, Font::Small) + g.px(4.0), g.px(8.0));
            g.text(R::new(rr.l, rr.t, lbl_r, rr.t + lab), &gs.label, Font::Small, g.th.dim);
            g.text_right(R::new(rhs_l, rr.t, rr.r, rr.t + lab), &gs.right, Font::Small, g.th.dim);
            draw_graph(g, R::new(rr.l, rr.t + lab + g.px(2.0), rr.r, rr.b), &gs.series, gs.shade, gs.ymax, true);
        };
        match it.layout {
            GLayout::Single => one(&it.graphs[0], r),
            GLayout::Stack => {
                let h1 = (r.h() as f32 * 0.62) as i32;
                one(&it.graphs[0], R::new(r.l, r.t, r.r, r.t + h1 - gap / 2));
                if let Some(g2) = it.graphs.get(1) {
                    one(g2, R::new(r.l, r.t + h1 + gap / 2, r.r, r.b));
                }
            }
            GLayout::Grid => {
                let n = it.graphs.len() as i32;
                let rows = (n + 1) / 2;
                let (cw, ch) = ((r.w() - gap) / 2, (r.h() - gap * (rows - 1)) / rows);
                for (i, gs) in it.graphs.iter().enumerate() {
                    let (cx, cy) = (r.l + (i as i32 % 2) * (cw + gap), r.t + (i as i32 / 2) * (ch + gap));
                    one(gs, R::new(cx, cy, cx + cw, cy + ch));
                }
            }
            GLayout::Tiles => {
                // подпись одна на всю сетку, у плиток её нет: иначе на 32 процессорах от графика ничего не останется
                let lab = g.px(18.0);
                let head = it.graphs.first();
                let left_s = head.map_or("", |h| h.label.as_str());
                let right_s = head.map_or("", |h| h.right.as_str());
                let (lbl_r, rhs_l) = split_header(r.l, r.r, g.text_w(left_s, Font::Small) + g.px(4.0), g.text_w(right_s, Font::Small) + g.px(4.0), g.px(8.0));
                g.text(R::new(r.l, r.t, lbl_r, r.t + lab), left_s, Font::Small, g.th.dim);
                g.text_right(R::new(rhs_l, r.t, r.r, r.t + lab), right_s, Font::Small, g.th.dim);
                let area = R::new(r.l, r.t + lab + g.px(2.0), r.r, r.b);
                let n = it.graphs.len() as i32;
                let tgap = g.px(4.0);
                let cols = tile_cols(n, area.w(), area.h());
                let rows = (n + cols - 1) / cols;
                let (cw, ch) = ((area.w() - tgap * (cols - 1)) / cols, (area.h() - tgap * (rows - 1)) / rows);
                for (i, gs) in it.graphs.iter().enumerate() {
                    let (cx, cy) = (area.l + (i as i32 % cols) * (cw + tgap), area.t + (i as i32 / cols) * (ch + tgap));
                    draw_graph(g, R::new(cx, cy, cx + cw, cy + ch), &gs.series, gs.shade, gs.ymax, false);
                }
            }
        }
    }

    // ---------------- подсказка и уведомление ----------------
    // ---------------- окно «Запустить новую задачу» ----------------
    pub fn draw_run_dialog(&self, g: &G, ui: &Ui, lay: &Lay) {
        if !ui.run {
            return;
        }
        let th = g.th;
        let p = lay.run_panel;
        // затемняем рабочую область: окно читается как модальное
        g.fill(lay.body, th.bg.lerp(Rgb(0, 0, 0), if th.dark { 0.45 } else { 0.10 }));
        g.round(p, g.px(8.0), Some(th.panel), Some(th.dim.lerp(th.bg, 0.25)));
        g.text(R::new(p.l + g.px(24.0), p.t + g.px(16.0), p.r - g.px(24.0), p.t + g.px(42.0)), t!("Запустить новую задачу", "Run new task", ja: "新しいタスクの実行", pt: "Executar nova tarefa", zh: "运行新任务", es: "Ejecutar nueva tarea", de: "Neuen Task ausführen", fr: "Exécuter une nouvelle tâche", tr: "Yeni görev çalıştır", tw: "執行新工作"), Font::Semibold, th.text);
        g.text_right(lay.run_label, t!("Открыть:", "Open:", ja: "開く:", pt: "Abrir:", zh: "打开:", tw: "開啟："), Font::Ui, th.text);
        // рамка поля ввода: сам контрол лежит поверх неё (place_run_input)
        g.round(lay.run_input, g.px(5.0), Some(th.bg), Some(th.border));
        let hint = R::new(lay.run_input.l, lay.run_input.b + g.px(6.0), p.r - g.px(24.0), lay.run_input.b + g.px(28.0));
        g.text(hint, t!("Имя программы, папки, документа или веб-адреса", "A program, folder, document or web address", ja: "プログラム、フォルダー、ドキュメント、または Web アドレス", pt: "Um programa, pasta, documento ou endereço web", zh: "程序、文件夹、文档或网址", tw: "程式、資料夾、檔案或網址"), Font::Small, th.dim);
        let buttons = [
            (lay.run_ok, t!("ОК", "OK", ja: "OK", pt: "OK", zh: "确定", tw: "確定"), Hit::RunOk, true),
            (lay.run_cancel, t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消"), Hit::RunCancel, false),
            (lay.run_browse, t!("Обзор…", "Browse…", ja: "参照…", pt: "Procurar…", zh: "浏览…", tw: "瀏覽…"), Hit::RunBrowse, false),
        ];
        for (r, label, hit, primary) in buttons {
            let hov = ui.hit == hit;
            if primary {
                g.round(r, g.px(5.0), Some(th.accent.lerp(if th.dark { Rgb(255, 255, 255) } else { Rgb(0, 0, 0) }, if hov { 0.18 } else { 0.0 })), None);
                g.text_center(r, label, Font::Ui, if th.dark { Rgb(0, 0, 0) } else { Rgb(255, 255, 255) });
            } else {
                g.round(r, g.px(5.0), Some(if hov { th.hover } else { th.panel }), Some(th.border));
                g.text_center(r, label, Font::Ui, th.text);
            }
        }
    }

    pub fn draw_overlay(&self, g: &G, ui: &Ui, client: R) {
        let th = g.th;
        if let Some((text, (mx, my))) = &ui.tip {
            let w = g.px(430.0);
            let h = g.wrap_h(text, Font::Small, w - g.px(24.0)) + g.px(20.0);
            let mut x = mx + g.px(14.0);
            let mut y = my + g.px(20.0);
            if x + w > client.r {
                x = client.r - w - g.px(6.0);
            }
            if y + h > client.b {
                y = my - h - g.px(8.0);
            }
            let r = R::new(x, y, x + w, y + h);
            g.round(r, g.px(6.0), Some(th.panel), Some(th.dim.lerp(th.bg, 0.4)));
            g.text_wrapped(R::new(r.l + g.px(12.0), r.t + g.px(8.0), r.r - g.px(12.0), r.b - g.px(8.0)), text, Font::Small, th.text);
        }
        if let Some((msg, _)) = &ui.toast {
            let tw = g.text_w(msg, Font::Ui).min(client.w() - g.px(160.0)) + g.px(40.0);
            let r = R::new(client.l + (client.w() - tw) / 2 + g.px(20.0), client.b - g.px(60.0), client.l + (client.w() + tw) / 2 + g.px(20.0), client.b - g.px(20.0));
            g.round(r, g.px(6.0), Some(th.panel), Some(th.dim.lerp(th.bg, 0.5)));
            g.text_center(r.inset(g.px(8.0)), msg, Font::Ui, th.text);
        }
    }
}

fn agg_value(d: &Data, m: Metric) -> f64 {
    match m {
        Metric::Cpu => d.cpu_total as f64,
        Metric::Mem => d.mem_pct as f64,
        Metric::Disk => d.sample.disk_active as f64,
        Metric::Net => d.sample.net_util as f64,
        Metric::Gpu => d.sample.gpu_total as f64,
    }
}

fn agg_text(d: &Data, m: Metric) -> String {
    // the network header shows the speed: a share of the link rounds to "0%" for most traffic
    if m == Metric::Net {
        return crate::model::fmt_net_ru(d.sample.net.as_ref().map_or(0.0, |n| n.rx + n.tx), d.sample.net.is_some());
    }
    format!("{:.0}%", agg_value(d, m))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SettingId {
    Theme,
    Tray,
    Autostart,
    Etw,
    GpuTemp,
}

fn tray_desc(sc: winrust_common::shortcuts::Shortcut) -> String {
    if sc.is_none() {
        t!("Программа продолжит собирать историю и применять правила; вернуть окно можно через значок в трее", "The program keeps collecting history and applying rules; bring the window back from the tray icon", ja: "プログラムは履歴の収集とルールの適用を続けます。ウィンドウはトレイ アイコンから戻せます", pt: "O programa continua coletando o histórico e aplicando as regras; traga a janela de volta pelo ícone na bandeja", zh: "程序会持续收集历史记录并应用规则；可通过托盘图标将窗口调回来", es: "El programa sigue recopilando el historial y aplicando las reglas; vuelve a abrir la ventana desde el icono de la bandeja", de: "Das Programm sammelt weiter den Verlauf und wendet Regeln an; das Fenster holen Sie über das Symbol im Infobereich zurück", fr: "Le programme continue à collecter l’historique et à appliquer les règles\u{00A0}; affichez de nouveau la fenêtre depuis l’icône de la zone de notification", tr: "Program geçmiş toplamaya ve kuralları uygulamaya devam eder; tepsi simgesinden pencereyi geri getir", tw: "程式會持續收集歷程記錄並套用規則；可從系統匣圖示重新喚出視窗").into()
    } else {
        tf!("Программа продолжит собирать историю и применять правила; вернуть окно можно по {}", "The program keeps collecting history and applying rules; bring the window back with {}", ja: "プログラムは履歴の収集とルールの適用を続けます。ウィンドウは {} で戻せます", pt: "O programa continua coletando o histórico e aplicando as regras; traga a janela de volta com {}", zh: "程序会持续收集历史记录并应用规则；按 {} 可将窗口调回来", es: "El programa sigue recopilando el historial y aplicando las reglas; vuelve a abrir la ventana con {}", de: "Das Programm sammelt weiter den Verlauf und wendet Regeln an; das Fenster holen Sie mit {} zurück", fr: "Le programme continue à collecter l’historique et à appliquer les règles\u{00A0}; affichez de nouveau la fenêtre avec {}", tr: "Program geçmiş toplamaya ve kuralları uygulamaya devam eder; {} ile pencereyi geri getir", tw: "程式會持續收集歷程記錄並套用規則；按 {} 可重新喚出視窗", sc.format())
    }
}

pub fn setting_text(id: SettingId) -> (&'static str, String) {
    match id {
        SettingId::Theme => (t!("Тема оформления", "Theme", ja: "テーマ", pt: "Tema", zh: "主题", es: "Tema", de: "Design", fr: "Thème", tr: "Tema", tw: "佈景主題"), t!("Светлая, тёмная или как в системе", "Light, dark or follow the system", ja: "ライト、ダーク、またはシステムに従う", pt: "Claro, escuro ou seguir o sistema", zh: "浅色、深色或跟随系统", es: "Claro, oscuro o según el sistema", de: "Hell, dunkel oder wie das System", fr: "Clair, sombre ou selon le système", tr: "Açık, koyu veya sistemi izle", tw: "淺色、深色或跟隨系統").into()),
        SettingId::Tray => (t!("Закрытие окна сворачивает в трей", "Closing the window minimizes to tray", ja: "ウィンドウを閉じるとトレイに最小化", pt: "Fechar a janela minimiza para a bandeja", zh: "关闭窗口时最小化到托盘", es: "Cerrar la ventana la minimiza a la bandeja", de: "Beim Schließen des Fensters in den Infobereich minimieren", fr: "La fermeture de la fenêtre réduit l’application dans la zone de notification", tr: "Pencereyi kapatınca tepsiye küçült", tw: "關閉視窗時最小化至系統匣"), tray_desc(winrust_common::shortcuts::get(winrust_common::shortcuts::Action::TaskmgrToggle))),
        SettingId::Autostart => (t!("Запускать при входе в Windows", "Start with Windows", ja: "Windows と同時に起動", pt: "Iniciar com o Windows", zh: "随 Windows 启动", es: "Iniciar con Windows", de: "Mit Windows starten", fr: "Démarrer avec Windows", tr: "Windows ile başlat", tw: "隨 Windows 啟動"), t!("Сразу в трей, без окна", "Straight to the tray, no window", ja: "ウィンドウを表示せず、直接トレイへ", pt: "Direto na bandeja, sem janela", zh: "直接进托盘，不显示窗口", es: "Directo a la bandeja, sin ventana", de: "Direkt in den Infobereich, ohne Fenster", fr: "Directement dans la zone de notification, sans fenêtre", tr: "Doğrudan tepsiye, pencere açma", tw: "直接進入系統匣，不顯示視窗").into()),
        SettingId::Etw => (t!("Сеть по процессам", "Per-process network", ja: "プロセスごとのネットワーク", pt: "Rede por processo", zh: "按进程统计网络", es: "Red por proceso", de: "Netzwerk pro Prozess", fr: "Réseau par processus", tr: "İşlem başına ağ", tw: "個別處理程序網路流量"), t!("Колонка «Сеть» в процессах (ETW). Требуются права администратора", "'Network' column in Processes (ETW). Needs administrator rights", ja: "「プロセス」の「ネットワーク」列 (ETW)。管理者権限が必要です", pt: "Coluna 'Rede' em Processos (ETW). Exige direitos de administrador", zh: "进程中的「网络」列（ETW）。需要管理员权限", es: "Columna «Red» en Procesos (ETW). Necesita permisos de administrador", de: "Spalte „Netzwerk“ in den Prozessen (ETW). Erfordert Administratorrechte", fr: "Colonne « Réseau » dans Processus (ETW). Nécessite les droits d’administrateur", tr: "İşlemler'deki 'Ağ' sütunu (ETW). Yönetici izni gerekiyor", tw: "處理程序中的「網路」欄（ETW）。需要系統管理員權限").into()),
        SettingId::GpuTemp => (t!("Всегда читать температуру GPU", "Always read GPU temperature", ja: "GPU 温度を常に読み取る", pt: "Sempre ler a temperatura da GPU", zh: "始终读取 GPU 温度", es: "Leer siempre la temperatura de la GPU", de: "GPU-Temperatur immer lesen", fr: "Toujours lire la température du GPU", tr: "GPU sıcaklığını sürekli oku", tw: "一律讀取 GPU 溫度"), t!("Иначе температура читается только на странице GPU. Постоянный опрос может будить дискретную видеокарту ноутбука", "Otherwise the temperature is read only on the GPU page. Constant polling can wake a laptop's discrete GPU", ja: "オフの場合、温度は GPU ページでのみ読み取られます。常時ポーリングするとノート PC の外部 GPU が起動することがあります", pt: "Caso contrário, a temperatura é lida só na página da GPU. A leitura constante pode acordar a GPU dedicada de um notebook", zh: "否则温度仅在 GPU 页面读取。持续轮询可能唤醒笔记本的独立显卡", es: "Si no, la temperatura solo se lee en la página de la GPU. Consultarla todo el tiempo puede despertar la GPU dedicada de un portátil", de: "Sonst wird die Temperatur nur auf der GPU-Seite gelesen. Ständiges Abfragen kann die dedizierte GPU eines Laptops aufwecken", fr: "Sinon, la température n’est lue que dans la page GPU. Les interrogations constantes peuvent réveiller le GPU dédié d’un ordinateur portable.", tr: "Aksi hâlde sıcaklık yalnızca GPU sayfasında okunur. Sürekli ölçüm dizüstünün harici GPU'sunu uyandırabilir", tw: "否則僅在 GPU 頁面讀取溫度。持續輪詢可能會喚醒筆電的獨立顯示卡").into()),
    }
}

pub fn setting_on(id: SettingId, d: &Data) -> bool {
    match id {
        SettingId::Theme => false,
        SettingId::Tray => d.cfg.to_tray,
        SettingId::Autostart => crate::startup::self_autostart(),
        SettingId::Etw => d.etw.is_some(),
        SettingId::GpuTemp => d.cfg.gpu_temp_always,
    }
}

pub struct GraphSpec<'a> {
    pub label: String,
    pub right: String,
    pub series: Vec<(&'a VecDeque<f32>, Rgb)>,
    /// Слой одной заливкой под линиями: время ядра у ЦП («Показать время ядра»).
    pub shade: Option<(&'a VecDeque<f32>, Rgb)>,
    pub ymax: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GLayout {
    Single,
    Stack,
    Grid,
    /// Плитки одного размера под общей подписью: по графику на логический процессор.
    Tiles,
}

fn draw_vbar(g: &G, track: R, content: f64, scroll: f64, active: bool) {
    let area = track.h() as f64;
    if content <= area || area <= 0.0 {
        return;
    }
    let thumb_h = ((area / content) * area).max(g.px(24.0) as f64).min(area);
    let max_scroll = content - area;
    let ty = track.t as f64 + (scroll / max_scroll) * (area - thumb_h);
    let w = if active { g.px(6.0) } else { g.px(3.0) };
    g.round(R::new(track.r - w - g.px(2.0), ty as i32, track.r - g.px(2.0), (ty + thumb_h) as i32), g.px(2.0), Some(g.th.dim.lerp(g.th.bg, if active { 0.0 } else { 0.35 })), None);
}

/// Splits a horizontal header line `[l, r)` between a left title and a right label without needless ellipsis.
pub(crate) fn split_header(l: i32, r: i32, left_w: i32, right_w: i32, gap: i32) -> (i32, i32) {
    let avail = (r - l).max(0);
    if avail <= gap {
        let mid = l + avail / 2;
        return (mid, mid);
    }
    let usable = avail - gap;
    let lw = left_w.max(0);
    let rw = right_w.max(0);
    let left_alloc = if lw + rw <= usable || rw <= usable / 2 {
        usable - rw
    } else if lw <= usable / 2 {
        lw
    } else {
        usable / 2
    };
    let left_r = l + left_alloc;
    (left_r, left_r + gap)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PerfMetrics {
    pub layout: GLayout,
    pub has_composition: bool,
    pub stats_count: usize,
    pub stat_cols: usize,
    pub facts_count: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub struct PerfLayout {
    pub graph: R,
    pub comp_y: i32,
    pub stats_y: i32,
    pub stats_r: i32,
    pub stat_cols: usize,
    pub col_w: i32,
    pub col_gap: i32,
    pub facts_x: i32,
    pub facts_y: i32,
    pub key_w: i32,
    pub side_by_side: bool,
    pub last_bottom: i32,
    pub content_h: i32,
    pub max_scroll: i32,
}

/// Pure geometry for the Performance right pane so drawing, scrolling, and DPI layout share one source of truth.
pub fn perf_layout(vp: R, scale: f64, m: PerfMetrics) -> PerfLayout {
    let px = |v: f64| (v * scale).round() as i32;
    let frac = match m.layout {
        GLayout::Single | GLayout::Stack => 0.50,
        GLayout::Grid | GLayout::Tiles => 0.56,
    };
    let min_graph_h = match m.layout {
        GLayout::Single => px(160.0),
        GLayout::Stack => px(180.0),
        GLayout::Grid | GLayout::Tiles => px(210.0),
    };
    let block_h = ((vp.h() as f64 * frac).round() as i32).max(min_graph_h);
    let graph = R::new(vp.l, vp.t + px(56.0), vp.r, vp.t + px(56.0) + block_h);
    let comp_y = graph.b + px(30.0);
    let stats_y = if m.has_composition { comp_y + px(22.0) + px(28.0) + px(18.0) } else { comp_y };
    let stat_cols = m.stat_cols.max(1);
    let col_gap = px(20.0);
    let col_w = px(200.0).min(((vp.w() - (stat_cols as i32 - 1) * col_gap) / stat_cols as i32).max(px(110.0)));
    let stat_rows = m.stats_count.div_ceil(stat_cols) as i32;
    let stats_bottom = if stat_rows == 0 { stats_y } else { stats_y + (stat_rows - 1) * px(66.0) + px(48.0) };
    // the facts go right of the stats when there is room, otherwise below them: in a narrow window the value
    // column used to start past the right edge and showed nothing (#170)
    let min_facts_x = vp.l + stat_cols as i32 * (col_w + col_gap) + px(40.0);
    let side_by_side = vp.r - min_facts_x >= px(380.0);
    let (facts_x, facts_y) = if side_by_side {
        (min_facts_x.max(vp.r - px(520.0)), stats_y)
    } else {
        (vp.l, if stat_rows == 0 { stats_y } else { stats_bottom + px(18.0) })
    };
    let stats_r = if side_by_side { (facts_x - px(12.0)).max(vp.l) } else { vp.r };
    let key_w = px(230.0).min(((vp.r - facts_x) * 3 / 5).max(px(80.0)));
    let facts_bottom = facts_y + m.facts_count as i32 * px(22.0);
    let last_bottom = stats_bottom.max(facts_bottom);
    let content_h = (last_bottom - vp.t + px(12.0)).max(0);
    let max_scroll = (content_h - vp.h()).max(0);
    PerfLayout { graph, comp_y, stats_y, stats_r, stat_cols, col_w, col_gap, facts_x, facts_y, key_w, side_by_side, last_bottom, content_h, max_scroll }
}

fn mem_dimm_facts(mh: &crate::hw::MemHw) -> Option<(&'static str, Option<&str>)> {
    if mh.dimms.is_empty() {
        return None;
    }
    let mfr = mh.dimms.first().map(|x| x.mfr.as_str()).filter(|s| !s.is_empty());
    Some((mh.kind(), mfr))
}

pub fn perf_metrics(d: &Data, kind: PerfKind) -> PerfMetrics {
    let kinds = perf_kinds(d);
    let active = if kinds.contains(&kind) { kind } else { PerfKind::Cpu };
    match active {
        PerfKind::Cpu => {
            let layout = if d.cfg.cpu_graph == 1 && !d.series.cores.is_empty() { GLayout::Tiles } else { GLayout::Single };
            PerfMetrics { layout, has_composition: false, stats_count: 6, stat_cols: 2, facts_count: 8 }
        }
        PerfKind::Mem => {
            let facts_count = mem_dimm_facts(&d.hw_mem).map_or(0, |(kind_txt, mfr)| {
                4 + usize::from(!kind_txt.is_empty()) + usize::from(mfr.is_some())
            });
            PerfMetrics { layout: GLayout::Single, has_composition: true, stats_count: 6, stat_cols: 2, facts_count }
        }
        PerfKind::Disk(_) => PerfMetrics { layout: GLayout::Stack, has_composition: false, stats_count: 4, stat_cols: 2, facts_count: 5 },
        PerfKind::Nic(_) => PerfMetrics { layout: GLayout::Single, has_composition: false, stats_count: 2, stat_cols: 2, facts_count: 3 },
        PerfKind::Gpu(_) => PerfMetrics { layout: GLayout::Grid, has_composition: false, stats_count: 4, stat_cols: 2, facts_count: 5 },
        PerfKind::Npu(_) => PerfMetrics { layout: GLayout::Single, has_composition: false, stats_count: 1, stat_cols: 1, facts_count: 2 },
        PerfKind::Battery => PerfMetrics { layout: GLayout::Single, has_composition: false, stats_count: 4, stat_cols: 2, facts_count: 4 },
    }
}

/// Подпись отрезка времени под графиком: CAP точек по такту `tick_ms` (60 с при обычной частоте, 30 с при высокой,
/// 4 мин при низкой).
pub fn graph_span(tick_ms: u32) -> String {
    let secs = (CAP as u64 * tick_ms as u64 / 1000) as u32;
    if secs >= 120 && secs.is_multiple_of(60) {
        tf!("{} минуты", "{} minutes", ja: "{} 分", pt: "{} minutos", zh: "{} 分钟", es: "{} minutos", de: "{} Minuten", fr: "{} minutes", tr: "{} dakika", tw: "{} 分鐘", secs / 60)
    } else {
        tf!("{} секунд", "{} seconds", ja: "{} 秒", pt: "{} segundos", zh: "{} 秒", es: "{} segundos", de: "{} Sekunden", fr: "{} secondes", tr: "{} saniye", tw: "{} 秒", secs)
    }
}

/// Сколько колонок у сетки из `n` плиток в области `w`×`h`: берём ту, при которой плитка ближе всего к квадрату.
/// Для 8 процессоров в широкой области это 4×2, как в диспетчере задач Windows.
pub fn tile_cols(n: i32, w: i32, h: i32) -> i32 {
    if n <= 1 || w <= 0 || h <= 0 {
        return 1;
    }
    // счёт = «насколько плитка далека от квадрата» плюс штраф за пустые клетки: без штрафа четыре процессора
    // в широкой области встали бы как 3+1, а не 2×2
    let score = |c: i32| {
        let rows = (n + c - 1) / c;
        let (tw, th) = (w as f64 / c as f64, h as f64 / rows as f64);
        (tw / th).max(th / tw) + 0.35 * (c * rows - n) as f64
    };
    (1..=n).min_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(1)
}

/// Какой ресурс показывает пункт списка слева.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PerfKind {
    Cpu,
    Mem,
    Disk(usize),
    Nic(usize),
    Gpu(usize),
    Npu(usize),
    Battery,
}

/// Пункты списка: ЦП, память, каждый физический диск, каждый сетевой адаптер, каждая видеокарта, NPU, батарея.
pub fn perf_kinds(d: &Data) -> Vec<PerfKind> {
    let mut v = vec![PerfKind::Cpu, PerfKind::Mem];
    v.extend((0..d.disks.len()).map(PerfKind::Disk));
    v.extend((0..d.nics.len()).map(PerfKind::Nic));
    v.extend((0..d.gpus.len()).map(PerfKind::Gpu));
    v.extend((0..d.npus.len()).map(PerfKind::Npu));
    if d.battery.is_some() {
        v.push(PerfKind::Battery);
    }
    v
}

/// Элемент списка ресурсов слева на странице «Производительность» и данные для правой части.
pub struct PerfItem<'a> {
    pub kind: PerfKind,
    pub title: String,
    pub line1: String,
    pub line2: String,
    pub graphs: Vec<GraphSpec<'a>>,
    pub layout: GLayout,
    pub big_title: String,
    pub device: String,
    pub stats: Vec<(String, String)>,
    pub stat_cols: usize,
    pub facts: Vec<(String, String)>,
    /// Что рисовать в миниатюре слева, когда это не первый график (ЦП по логическим процессорам).
    pub thumb: Option<Vec<(&'a VecDeque<f32>, Rgb)>>,
    pub composition: Option<(String, Vec<(f32, Rgb)>)>,
}

fn gb(b: u64) -> String {
    tf!("{} ГБ", "{} GB", ja: "{} GB", pt: "{} GB", zh: "{} GB", fr: "{} Go", tw: "{} GB", dec(b as f64 / 1_073_741_824.0, 1))
}

fn mb_cache(b: u64) -> String {
    if b >= 1 << 20 { tf!("{} МБ", "{} MB", ja: "{} MB", pt: "{} MB", zh: "{} MB", fr: "{} Mo", tw: "{} MB", dec(b as f64 / 1_048_576.0, 1)) } else { tf!("{} КБ", "{} KB", ja: "{} KB", pt: "{} KB", zh: "{} KB", fr: "{} Ko", tw: "{} KB", b >> 10) }
}

/// A network rate as Windows' Task Manager writes it: Kbps below 1000, then Mbps, then Gbps. "530544 Kbps" on a gigabit
/// link was hard to hold against its speed (#457).
fn rate(kbps: f32) -> String {
    let (v, k) = if kbps >= 1e6 { (kbps / 1e6, 2) } else if kbps >= 1e3 { (kbps / 1e3, 1) } else { (kbps, 0) };
    let n = if k == 0 && v < 1.0 { "0".to_string() } else { dec(v as f64, if v < 100.0 { 1 } else { 0 }) };
    match k {
        0 => tf!("{} Кбит/с", "{} Kbps", ja: "{} Kbps", pt: "{} Kbps", zh: "{} Kbps", de: "{} Kbit/s", tw: "{} Kbps", n),
        1 => tf!("{} Мбит/с", "{} Mbps", ja: "{} Mbps", pt: "{} Mbps", zh: "{} Mbps", de: "{} Mbit/s", fr: "{} Mbit/s", tw: "{} Mbps", n),
        _ => tf!("{} Гбит/с", "{} Gbps", ja: "{} Gbps", pt: "{} Gbps", zh: "{} Gbps", de: "{} Gbit/s", fr: "{} Gbit/s", tw: "{} Gbps", n),
    }
}

/// Название подключения по имени адаптера: «Wi-Fi», «Ethernet», «Bluetooth» …
pub fn conn_name(adapter: &str) -> &'static str {
    let l = adapter.to_lowercase();
    if l.contains("wi-fi") || l.contains("wireless") || l.contains("wlan") || l.contains("802.11") {
        "Wi-Fi"
    } else if l.contains("bluetooth") {
        "Bluetooth"
    } else if l.contains("vmware") || l.contains("virtual") || l.contains("hyper-v") || l.contains("vethernet") || l.contains("vpn") || l.contains("tap-") {
        t!("Виртуальный адаптер", "Virtual adapter", ja: "仮想アダプター", pt: "Adaptador virtual", zh: "虚拟适配器", es: "Adaptador virtual", de: "Virtueller Adapter", fr: "Adaptateur virtuel", tr: "Sanal bağdaştırıcı", tw: "虛擬介面卡")
    } else {
        "Ethernet"
    }
}

pub fn perf_items<'a>(d: &'a Data) -> Vec<PerfItem<'a>> {
    let dark = d.cfg.theme != 0 && (d.cfg.theme == 1 || crate::sys::system_dark());
    let col = |i| series_color(i, dark);
    let s = &d.series;
    let last = |q: &VecDeque<f32>| q.back().copied().unwrap_or(0.0);
    let si = &d.sysinfo;
    let speed = si.base_mhz as f32 * d.sample.cpu_perf.max(1.0) / 100.0 / 1000.0;
    let total = d.sys.total_memory();
    let used = d.sys.used_memory();
    let cpu_brand = d.sys.cpus().first().map_or(String::new(), |c| c.brand().trim().to_string());
    let m = &d.meminfo;
    let ms = |x: f64| tf!("{} МБ/с", "{} MB/s", ja: "{} MB/秒", pt: "{} MB/s", zh: "{} MB/s", fr: "{} Mo/s", tr: "{} MB/sn", tw: "{} MB/s", dec(x / 1_048_576.0, 1));
    let gspec = |label: &str, right: &str, q, color, ymax| GraphSpec { label: label.into(), right: right.into(), series: vec![(q, color)], shade: None, ymax };
    // «Показать время ядра»: тёмная заливка под линией загрузки, без своей линии, как в диспетчере задач Windows
    let kernel_col = col(0).lerp(Rgb(0, 0, 0), if dark { 0.45 } else { 0.30 });
    let with_kernel = |mut gs: GraphSpec<'a>, k: Option<&'a VecDeque<f32>>| {
        gs.shade = k.filter(|k| d.cfg.kernel_times && !k.is_empty()).map(|k| (k, kernel_col));
        gs
    };
    let kinds = perf_kinds(d);
    let logical_cpu = d.cfg.cpu_graph == 1 && !s.cores.is_empty();
    let mut v = vec![];

    // для одинаковых названий подключений добавляем номер: «Wi-Fi», «Wi-Fi 2»
    let nic_titles: Vec<String> = {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        d.nics
            .iter()
            .map(|n| {
                let c = conn_name(&n.name);
                let k = seen.entry(c).or_insert(0);
                *k += 1;
                if *k > 1 { format!("{c} {k}") } else { c.to_string() }
            })
            .collect()
    };

    for kind in kinds {
        match kind {
            PerfKind::Cpu => v.push(PerfItem {
                kind,
                title: t!("ЦП", "CPU", ja: "CPU", pt: "CPU", zh: "CPU", fr: "Processeur", tw: "CPU").into(),
                line1: tf!("{:.0}%  {} ГГц", "{:.0}%  {} GHz", ja: "{:.0}%  {} GHz", pt: "{:.0}%  {} GHz", zh: "{:.0}%  {} GHz", de: "{:.0} %  {} GHz", fr: "{ :.0} %  {} GHz", tr: "%{:.0}  {} GHz", tw: "{:.0}%  {} GHz", last(&s.cpu), dec(speed as f64, 2)),
                line2: String::new(),
                graphs: {
                    let util = t!("% использования", "% utilization", ja: "使用率 (%)", pt: "% de utilização", zh: "% 利用率", es: "% de uso", de: "% Auslastung", fr: " % d’utilisation", tr: "% kullanım", tw: "% 使用率");
                    // узлы NUMA показываем как общую загрузку, пока узел в системе один
                    if logical_cpu {
                        s.cores.iter().enumerate().map(|(i, q)| with_kernel(GraphSpec { label: util.into(), right: "100%".into(), series: vec![(q, col(0))], shade: None, ymax: 100.0 }, s.core_kernel.get(i))).collect()
                    } else {
                        vec![with_kernel(gspec(util, "100%", &s.cpu, col(0), 100.0), Some(&s.kernel))]
                    }
                },
                layout: if logical_cpu { GLayout::Tiles } else { GLayout::Single },
                big_title: t!("ЦП", "CPU", ja: "CPU", pt: "CPU", zh: "CPU", fr: "Processeur", tw: "CPU").into(),
                device: cpu_brand.clone(),
                stats: vec![
                    (t!("Использование", "Utilization", ja: "使用率", pt: "Utilização", zh: "利用率", es: "Uso", de: "Auslastung", fr: "Utilisation", tr: "Kullanım", tw: "使用率").into(), format!("{:.0}%", last(&s.cpu))),
                    (t!("Скорость", "Speed", ja: "速度", pt: "Velocidade", zh: "速度", es: "Velocidad", de: "Geschwindigkeit", fr: "Vitesse", tr: "Hız", tw: "速度").into(), tf!("{} ГГц", "{} GHz", ja: "{} GHz", pt: "{} GHz", zh: "{} GHz", tw: "{} GHz", dec(speed as f64, 2))),
                    (t!("Процессы", "Processes", ja: "プロセス", pt: "Processos", zh: "进程", es: "Procesos", de: "Prozesse", fr: "Processus", tr: "İşlemler", tw: "處理程序").into(), m.processes.to_string()),
                    (t!("Потоки", "Threads", ja: "スレッド", pt: "Threads", zh: "线程", es: "Subprocesos", tr: "İş parçacıkları", tw: "執行緒").into(), m.threads.to_string()),
                    (t!("Дескрипторы", "Handles", ja: "ハンドル", pt: "Identificadores", zh: "句柄", es: "Identificadores", tr: "Tanıtıcılar", tw: "控制代碼").into(), m.handles.to_string()),
                    (t!("Время работы", "Up time", ja: "稼働時間", pt: "Tempo de atividade", zh: "运行时间", es: "Tiempo activo", de: "Betriebszeit", fr: "Durée de fonctionnement", tr: "Çalışma süresi", tw: "運作時間").into(), fmt_uptime(crate::perf::uptime_secs())),
                ],
                stat_cols: 2,
                facts: vec![
                    (t!("Базовая скорость:", "Base speed:", ja: "基本速度:", pt: "Velocidade base:", zh: "基准速度：", es: "Velocidad base:", de: "Basisgeschwindigkeit:", fr: "Vitesse de base :", tr: "Temel hız:", tw: "基本速度：").into(), tf!("{} ГГц", "{} GHz", ja: "{} GHz", pt: "{} GHz", zh: "{} GHz", tw: "{} GHz", dec(si.base_mhz as f64 / 1000.0, 2))),
                    (t!("Сокетов:", "Sockets:", ja: "ソケット:", pt: "Soquetes:", zh: "插槽：", de: "Sockel:", fr: "Sockets :", tr: "Yuva sayısı:", tw: "通訊端：").into(), si.sockets.to_string()),
                    (t!("Ядер:", "Cores:", ja: "コア:", pt: "Núcleos:", zh: "核心数：", es: "Núcleos:", de: "Kerne:", fr: "Cœurs :", tr: "Çekirdek sayısı:", tw: "核心：").into(), sysinfo::System::physical_core_count().unwrap_or(0).to_string()),
                    (t!("Логических процессоров:", "Logical processors:", ja: "論理プロセッサ:", pt: "Processadores lógicos:", zh: "逻辑处理器：", es: "Procesadores lógicos:", de: "Logische Prozessoren:", fr: "Processeurs logiques :", tr: "Mantıksal işlemciler:", tw: "邏輯處理器：").into(), d.sys.cpus().len().to_string()),
                    (t!("Виртуализация:", "Virtualization:", ja: "仮想化:", pt: "Virtualização:", zh: "虚拟化：", es: "Virtualización:", de: "Virtualisierung:", fr: "Virtualisation :", tr: "Sanallaştırma:", tw: "虛擬化：").into(), if si.virt { t!("Включено", "Enabled", ja: "有効", pt: "Ativada", zh: "已启用", es: "Habilitada", de: "Aktiviert", fr: "Activé", tr: "Etkin", tw: "已啟用") } else { t!("Отключено", "Disabled", ja: "無効", pt: "Desativada", zh: "已禁用", es: "Deshabilitada", de: "Deaktiviert", fr: "Désactivé", tr: "Devre dışı", tw: "已停用") }.into()),
                    (t!("Кэш L1:", "L1 cache:", ja: "L1 キャッシュ:", pt: "Cache L1:", zh: "L1 缓存：", es: "Caché L1:", de: "L1-Cache:", fr: "Cache L1 :", tr: "L1 önbellek:", tw: "L1 快取：").into(), mb_cache(si.l1)),
                    (t!("Кэш L2:", "L2 cache:", ja: "L2 キャッシュ:", pt: "Cache L2:", zh: "L2 缓存：", es: "Caché L2:", de: "L2-Cache:", fr: "Cache L2 :", tr: "L2 önbellek:", tw: "L2 快取：").into(), mb_cache(si.l2)),
                    (t!("Кэш L3:", "L3 cache:", ja: "L3 キャッシュ:", pt: "Cache L3:", zh: "L3 缓存：", es: "Caché L3:", de: "L3-Cache:", fr: "Cache L3 :", tr: "L3 önbellek:", tw: "L3 快取：").into(), mb_cache(si.l3)),
                ],
                thumb: Some(vec![(&s.cpu, col(0))]),
                composition: None,
            }),

            PerfKind::Mem => {
                let avail = total.saturating_sub(used);
                let mh = &d.hw_mem;
                let kind_txt = mh.kind();
                let reserved = (mh.installed_mb() * 1_048_576).saturating_sub(total);
                let compressed = d.procs.iter().find(|p| p.name.eq_ignore_ascii_case("Memory Compression")).map_or(0, |p| p.mem);
                let cached = if d.sample.mem_modified + d.sample.mem_standby > 0 { d.sample.mem_modified + d.sample.mem_standby } else { m.cache };
                let mut facts: Vec<(String, String)> = vec![];
                if let Some((kind_txt, mfr)) = mem_dimm_facts(mh) {
                    facts.push((t!("Скорость:", "Speed:", ja: "速度:", pt: "Velocidade:", zh: "速度：", es: "Velocidad:", de: "Geschwindigkeit:", fr: "Vitesse :", tr: "Hız:", tw: "速度：").into(), tf!("{} МТ/с", "{} MT/s", ja: "{} MT/秒", pt: "{} MT/s", zh: "{} MT/s", tr: "{} MT/sn", tw: "{} MT/s", mh.speed())));
                    facts.push((t!("Использовано слотов:", "Slots used:", ja: "使用中のスロット:", pt: "Slots usados:", zh: "已用插槽：", es: "Ranuras usadas:", de: "Verwendete Steckplätze:", fr: "Emplacements utilisés :", tr: "Kullanılan yuvalar:", tw: "已使用插槽：").into(), tf!("{} из {}", "{} of {}", ja: "{} / {}", pt: "{} de {}", zh: "{} / {}", es: "{} de {}", de: "{} von {}", fr: "{} sur {}", tr: "{} / {}", tw: "{} / {}", mh.dimms.len(), mh.slots.max(mh.dimms.len() as u32))));
                    facts.push((t!("Форм-фактор:", "Form factor:", ja: "フォーム ファクター:", pt: "Formato:", zh: "外形规格：", es: "Factor de forma:", de: "Formfaktor:", fr: "Format :", tr: "Biçim faktörü:", tw: "外型規格：").into(), mh.form().into()));
                    facts.push((t!("Зарезервировано аппаратурой:", "Hardware reserved:", ja: "ハードウェア予約済み:", pt: "Reservada para hardware:", zh: "硬件保留：", es: "Reservada para hardware:", de: "Von Hardware reserviert:", fr: "Réservée au matériel :", tr: "Donanıma ayrılmış:", tw: "硬體保留：").into(), tf!("{} МБ", "{} MB", ja: "{} MB", pt: "{} MB", zh: "{} MB", fr: "{} Mo", tw: "{} MB", dec(reserved as f64 / 1_048_576.0, 0))));
                    if !kind_txt.is_empty() {
                        facts.push((t!("Тип:", "Type:", ja: "種類:", pt: "Tipo:", zh: "类型：", es: "Tipo:", de: "Typ:", fr: "Type :", tr: "Tür:", tw: "類型：").into(), kind_txt.into()));
                    }
                    if let Some(mfr) = mfr {
                        facts.push((t!("Производитель:", "Manufacturer:", ja: "製造元:", pt: "Fabricante:", zh: "制造商：", es: "Fabricante:", de: "Hersteller:", fr: "Fabricant :", tr: "Üretici:", tw: "製造商：").into(), mfr.into()));
                    }
                }
                let t = total.max(1) as f32;
                let (mut seg, mut parts): (Vec<(f32, Rgb)>, Vec<String>) = (vec![], vec![]);
                seg.push((used as f32 / t, col(1)));
                parts.push(tf!("Используется {}", "In use {}", ja: "使用中 {}", pt: "Em uso {}", zh: "使用中 {}", es: "En uso {}", de: "In Verwendung {}", fr: "Utilisée {}", tr: "Kullanımda {}", tw: "使用中 {}", gb(used)));
                if d.sample.mem_modified > 0 {
                    seg.push((d.sample.mem_modified as f32 / t, col(1).lerp(Rgb(255, 255, 255), 0.25)));
                    parts.push(tf!("Изменено {}", "Modified {}", ja: "変更済み {}", pt: "Modificada {}", zh: "已修改 {}", es: "Modificada {}", de: "Geändert {}", fr: "Modifiée {}", tr: "Değiştirildi {}", tw: "已修改 {}", gb(d.sample.mem_modified)));
                }
                if d.sample.mem_standby > 0 {
                    seg.push(((d.sample.mem_standby.min(avail)) as f32 / t, col(1).lerp(Rgb(128, 128, 128), 0.6)));
                    parts.push(tf!("В режиме ожидания {}", "Standby {}", ja: "スタンバイ {}", pt: "Em espera {}", zh: "备用 {}", es: "En espera {}", fr: "En attente {}", tr: "Beklemede {}", tw: "待命 {}", gb(d.sample.mem_standby)));
                }
                if d.sample.mem_free > 0 {
                    parts.push(tf!("Свободно {}", "Free {}", ja: "空き {}", pt: "Livre {}", zh: "可用 {}", es: "Libre {}", de: "Frei {}", fr: "Libre {}", tr: "Boş {}", tw: "可用 {}", gb(d.sample.mem_free)));
                }
                v.push(PerfItem {
                    kind,
                    title: t!("Память", "Memory", ja: "メモリ", pt: "Memória", zh: "内存", es: "Memoria", de: "Arbeitsspeicher", fr: "Mémoire", tr: "Bellek", tw: "記憶體").into(),
                    line1: format!("{}/{} ({:.0}%)", dec(used as f64 / 1_073_741_824.0, 1), gb(total), d.mem_pct),
                    line2: String::new(),
                    graphs: vec![gspec(t!("Использование памяти", "Memory usage", ja: "メモリ使用量", pt: "Uso de memória", zh: "内存使用量", es: "Uso de memoria", de: "Arbeitsspeicherauslastung", fr: "Utilisation de la mémoire", tr: "Bellek kullanımı", tw: "記憶體使用量"), &gb(total), &s.mem, col(1), 100.0)],
                    layout: GLayout::Single,
                    big_title: t!("Память", "Memory", ja: "メモリ", pt: "Memória", zh: "内存", es: "Memoria", de: "Arbeitsspeicher", fr: "Mémoire", tr: "Bellek", tw: "記憶體").into(),
                    device: if kind_txt.is_empty() { gb(total) } else { format!("{} {}", gb(total), kind_txt) },
                    stats: vec![
                        (if compressed > 0 { t!("Используется (сжато)", "In use (compressed)", ja: "使用中 (圧縮)", pt: "Em uso (comprimida)", zh: "使用中（已压缩）", es: "En uso (comprimida)", de: "In Verwendung (komprimiert)", fr: "Utilisée (compressée)", tr: "Kullanımda (sıkıştırılmış)", tw: "使用中（已壓縮）") } else { t!("Используется", "In use", ja: "使用中", pt: "Em uso", zh: "使用中", es: "En uso", de: "In Verwendung", fr: "Utilisée", tr: "Kullanımda", tw: "使用中") }.into(), if compressed > 0 { format!("{} ({})", gb(used), gb(compressed)) } else { gb(used) }),
                        (t!("Доступно", "Available", ja: "利用可能", pt: "Disponível", zh: "可用", es: "Disponible", de: "Verfügbar", fr: "Disponible", tr: "Kullanılabilir", tw: "可用").into(), gb(avail)),
                        (t!("Выделено", "Committed", ja: "コミット済み", pt: "Confirmada", zh: "已提交", es: "Confirmada", de: "Zugesichert", fr: "Validée", tr: "Taahhüt edilen", tw: "已認可").into(), format!("{}/{}", dec(m.commit_total as f64 / 1_073_741_824.0, 1), gb(m.commit_limit))),
                        (t!("Кэшировано", "Cached", ja: "キャッシュ済み", pt: "Em cache", zh: "已缓存", es: "En caché", de: "Zwischengespeichert", fr: "En cache", tr: "Önbelleğe alınmış", tw: "已快取").into(), gb(cached)),
                        (t!("Выгружаемый пул", "Paged pool", ja: "ページ プール", pt: "Pool paginado", zh: "分页池", es: "Grupo paginado", de: "Ausgelagerter Pool", fr: "Pool paginé", tr: "Sayfalanabilir havuz", tw: "分頁集區").into(), tf!("{} МБ", "{} MB", ja: "{} MB", pt: "{} MB", zh: "{} MB", fr: "{} Mo", tw: "{} MB", dec(m.paged as f64 / 1_048_576.0, 0))),
                        (t!("Невыгружаемый пул", "Non-paged pool", ja: "非ページ プール", pt: "Pool não paginado", zh: "非分页池", es: "Grupo no paginado", de: "Nicht ausgelagerter Pool", fr: "Pool non paginé", tr: "Sayfalanamayan havuz", tw: "非分頁集區").into(), tf!("{} МБ", "{} MB", ja: "{} MB", pt: "{} MB", zh: "{} MB", fr: "{} Mo", tw: "{} MB", dec(m.nonpaged as f64 / 1_048_576.0, 0))),
                    ],
                    stat_cols: 2,
                    facts,
                    thumb: None,
                    composition: Some((tf!("Состав памяти: {}", "Memory composition: {}", ja: "メモリの構成: {}", pt: "Composição da memória: {}", zh: "内存构成：{}", es: "Composición de la memoria: {}", de: "Speicherzusammensetzung: {}", fr: "Composition de la mémoire : {}", tr: "Bellek bileşimi: {}", tw: "記憶體組成：{}", parts.join(" · ")), seg)),
                });
            }

            PerfKind::Disk(i) => {
                let dk = &d.disks[i];
                let info = &dk.info;
                let model = info.model.replace('_', " ");
                let kind_txt = match (info.kind.as_str(), info.bus.as_str()) {
                    ("", "") => "—".to_string(),
                    (k, "") => k.to_string(),
                    ("", b) => b.to_string(),
                    (k, b) => format!("{k} ({b})"),
                };
                let title = tf!("Диск {} ({})", "Disk {} ({})", ja: "ディスク {} ({})", pt: "Disco {} ({})", zh: "磁盘 {}（{}）", es: "Disco {} ({})", de: "Datenträger {} ({})", fr: "Disque {} ({})", tw: "磁碟 {}（{}）", dk.number, dk.letters.trim());
                let xfer_max = dk.s_rd.iter().chain(dk.s_wr.iter()).cloned().fold(1.0f32, f32::max) * 1.15;
                let system = dk.letters.to_uppercase().contains("C:");
                v.push(PerfItem {
                    kind,
                    title: title.clone(),
                    line1: if info.kind.is_empty() { t!("Локальный диск", "Local disk", ja: "ローカル ディスク", pt: "Disco local", zh: "本地磁盘", es: "Disco local", de: "Lokaler Datenträger", fr: "Disque local", tr: "Yerel disk", tw: "本機磁碟").into() } else { kind_txt.clone() },
                    line2: format!("{:.0}%", dk.active),
                    graphs: vec![
                        gspec(t!("Время активности", "Active time", ja: "アクティブな時間", pt: "Tempo ativo", zh: "活动时间", es: "Tiempo activo", de: "Aktive Zeit", fr: "Temps d’activité", tr: "Etkin süre", tw: "作用時間"), "100%", &dk.s_active, col(2), 100.0),
                        GraphSpec { label: t!("Скорость передачи данных", "Transfer rate", ja: "転送速度", pt: "Taxa de transferência", zh: "传输速率", es: "Velocidad de transferencia", de: "Übertragungsrate", fr: "Débit de transfert", tr: "Aktarım hızı", tw: "傳輸速率").into(), right: tf!("{} МБ/с", "{} MB/s", ja: "{} MB/秒", pt: "{} MB/s", zh: "{} MB/s", fr: "{} Mo/s", tr: "{} MB/sn", tw: "{} MB/s", dec(xfer_max as f64, 0)), series: vec![(&dk.s_rd, col(2)), (&dk.s_wr, col(2).lerp(Rgb(255, 255, 255), 0.45))], shade: None, ymax: xfer_max },
                    ],
                    layout: GLayout::Stack,
                    big_title: title,
                    device: model,
                    stats: vec![
                        (t!("Время активности", "Active time", ja: "アクティブな時間", pt: "Tempo ativo", zh: "活动时间", es: "Tiempo activo", de: "Aktive Zeit", fr: "Temps d’activité", tr: "Etkin süre", tw: "作用時間").into(), format!("{:.0}%", dk.active)),
                        (t!("Средний отклик", "Average response time", ja: "平均応答時間", pt: "Tempo médio de resposta", zh: "平均响应时间", es: "Tiempo medio de respuesta", de: "Durchschnittliche Antwortzeit", fr: "Temps de réponse moyen", tr: "Ortalama yanıt süresi", tw: "平均回應時間").into(), tf!("{} мс", "{} ms", ja: "{} ms", pt: "{} ms", zh: "{} ms", tw: "{} 毫秒", dec(dk.ms as f64, 1))),
                        (t!("Скорость чтения", "Read speed", ja: "読み取り速度", pt: "Velocidade de leitura", zh: "读取速度", es: "Velocidad de lectura", de: "Lesegeschwindigkeit", fr: "Vitesse de lecture", tr: "Okuma hızı", tw: "讀取速度").into(), ms(dk.rd)),
                        (t!("Скорость записи", "Write speed", ja: "書き込み速度", pt: "Velocidade de gravação", zh: "写入速度", es: "Velocidad de escritura", de: "Schreibgeschwindigkeit", fr: "Vitesse d’écriture", tr: "Yazma hızı", tw: "寫入速度").into(), ms(dk.wr)),
                    ],
                    stat_cols: 2,
                    facts: {
                        let mut fs = vec![
                            (t!("Ёмкость:", "Capacity:", ja: "容量:", pt: "Capacidade:", zh: "容量：", es: "Capacidad:", de: "Kapazität:", fr: "Capacité :", tr: "Kapasite:", tw: "容量：").into(), gb(info.capacity.max(dk.formatted))),
                            (t!("Форматированный объём:", "Formatted:", ja: "フォーマット済み:", pt: "Formatada:", zh: "已格式化：", es: "Formateado:", de: "Formatiert:", fr: "Formaté :", tr: "Biçimlendirilmiş:", tw: "已格式化：").into(), gb(dk.formatted)),
                            (t!("Системный диск:", "System disk:", ja: "システム ディスク:", pt: "Disco do sistema:", zh: "系统盘：", es: "Disco del sistema:", de: "Systemdatenträger:", fr: "Disque système :", tr: "Sistem diski:", tw: "系統磁碟：").into(), if system { t!("Да", "Yes", ja: "はい", pt: "Sim", zh: "是", es: "Sí", de: "Ja", fr: "Oui", tr: "Evet", tw: "是") } else { t!("Нет", "No", ja: "いいえ", pt: "Não", zh: "否", de: "Nein", fr: "Non", tr: "Hayır", tw: "否") }.into()),
                            (t!("Файл подкачки:", "Page file:", ja: "ページ ファイル:", pt: "Arquivo de paginação:", zh: "页面文件：", es: "Archivo de paginación:", de: "Auslagerungsdatei:", fr: "Fichier d’échange :", tr: "Sayfalama dosyası:", tw: "分頁檔：").into(), if system { t!("Да", "Yes", ja: "はい", pt: "Sim", zh: "是", es: "Sí", de: "Ja", fr: "Oui", tr: "Evet", tw: "是") } else { t!("Нет", "No", ja: "いいえ", pt: "Não", zh: "否", de: "Nein", fr: "Non", tr: "Hayır", tw: "否") }.into()),
                            (t!("Тип:", "Type:", ja: "種類:", pt: "Tipo:", zh: "类型：", es: "Tipo:", de: "Typ:", fr: "Type :", tr: "Tür:", tw: "類型：").into(), kind_txt),
                        ];
                        let h = &info.health;
                        let st = h.health_status();
                        if st != "Unknown" {
                            let life = h.wear_pct.map(|w| format!(" ({}%)", 100u8.saturating_sub(w))).unwrap_or_default();
                            fs.push((t!("Состояние (SMART):", "Health (SMART):", zh: "健康状态 (SMART)：", tw: "健康狀態 (SMART)：").into(), format!("{st}{life}")));
                        }
                        if let Some(t) = h.temp_c {
                            fs.push((t!("Температура:", "Temperature:", zh: "温度：", tw: "溫度：").into(), format!("{t} °C")));
                        }
                        if let Some(hrs) = h.power_on_hours {
                            fs.push((t!("Наработка:", "Power-on hours:", zh: "通电时间：", tw: "通電時間：").into(), tf!("{hrs} ч", "{hrs} h", zh: "{hrs} 小时", tw: "{hrs} 小時")));
                        }
                        if let Some(wr_gb) = h.data_written_gb {
                            let val = if wr_gb >= 1000 { format!("{:.1} TB", wr_gb as f64 / 1000.0) } else { format!("{wr_gb} GB") };
                            fs.push((t!("Записано всего:", "Total written:", zh: "累计写入：", tw: "累計寫入：").into(), val));
                        }
                        if !h.driver.is_empty() {
                            fs.push((t!("Драйвер:", "Driver:", zh: "驱动：", tw: "驅動程式：").into(), h.driver.clone()));
                        }
                        if !h.firmware.is_empty() {
                            fs.push((t!("Прошивка:", "Firmware:", zh: "固件版本：", tw: "韌體版本：").into(), h.firmware.clone()));
                        }
                        fs
                    },
                    thumb: None,
                    composition: None,
                });
            }

            PerfKind::Nic(i) => {
                let n = &d.nics[i];
                let title = nic_titles[i].clone();
                let (rx, tx) = (last(&n.s_rx), last(&n.s_tx));
                let ymax = n.s_rx.iter().chain(n.s_tx.iter()).cloned().fold(1000.0f32, f32::max) * 1.15;
                let conn = conn_name(&n.name);
                v.push(PerfItem {
                    kind,
                    title: title.clone(),
                    line1: conn.into(),
                    line2: tf!("О: {} П: {}", "S: {} R: {}", ja: "送: {} 受: {}", pt: "E: {} R: {}", zh: "发送：{} 接收：{}", es: "Env.: {} Rec.: {}", fr: "E : {} R : {}", tw: "傳送：{} 接收：{}", rate(tx), rate(rx)),
                    graphs: vec![GraphSpec { label: t!("Пропускная способность", "Throughput", ja: "スループット", pt: "Taxa de transferência", zh: "吞吐量", es: "Rendimiento", de: "Durchsatz", fr: "Débit", tr: "Verim", tw: "輸送量").into(), right: rate(ymax), series: vec![(&n.s_rx, col(3)), (&n.s_tx, col(3).lerp(Rgb(255, 255, 255), 0.4))], shade: None, ymax }],
                    layout: GLayout::Single,
                    big_title: title,
                    device: n.name.clone(),
                    stats: vec![(t!("Отправка", "Send", ja: "送信", pt: "Enviar", zh: "发送", es: "Enviar", de: "Senden", fr: "Envoyés", tr: "Gönder", tw: "傳送").into(), rate(tx)), (t!("Получение", "Receive", ja: "受信", pt: "Receber", zh: "接收", es: "Recibir", de: "Empfangen", fr: "Reçus", tr: "Al", tw: "接收").into(), rate(rx))],
                    stat_cols: 2,
                    facts: vec![(t!("Имя адаптера:", "Adapter name:", ja: "アダプター名:", pt: "Nome do adaptador:", zh: "适配器名称：", es: "Nombre del adaptador:", de: "Adaptername:", fr: "Nom de l’adaptateur :", tr: "Bağdaştırıcı adı:", tw: "介面卡名稱：").into(), n.name.clone()), (t!("Тип подключения:", "Connection type:", ja: "接続の種類:", pt: "Tipo de conexão:", zh: "连接类型：", es: "Tipo de conexión:", de: "Verbindungstyp:", fr: "Type de connexion :", tr: "Bağlantı türü:", tw: "連線類型：").into(), conn.into()), (t!("Скорость канала:", "Link speed:", ja: "リンク速度:", pt: "Velocidade do link:", zh: "链接速度：", es: "Velocidad de vínculo:", de: "Verbindungsgeschwindigkeit:", fr: "Vitesse de liaison :", tr: "Bağlantı hızı:", tw: "連結速度：").into(), tf!("{:.0} Мбит/с", "{:.0} Mbps", ja: "{:.0} Mbps", pt: "{:.0} Mbps", zh: "{:.0} Mbps", de: "{:.0} Mbit/s", fr: "{ :.0} Mbps", tw: "{:.0} Mbps", n.bw / 1e6))],
                    thumb: None,
                    composition: None,
                });
            }

            PerfKind::Gpu(i) => {
                let g = &d.gpus[i];
                let a = &g.adapter;
                let vram = a.dedicated.max(g.reg.vram);
                let shared_total = a.shared;
                let temp = g.temp.map(|t| format!("{} °C", dec(t as f64, 0)));
                let name = a.name.clone();
                let title = format!("GPU {i}");
                let vram_mb = (vram >> 20).max(1) as f32;
                v.push(PerfItem {
                    kind,
                    title: title.clone(),
                    line1: name.clone(),
                    line2: if g.low_power {
                        t!("Низкое питание (D3)", "Low power (D3)", zh: "低功耗待机 (D3)", tw: "低功耗待命 (D3)").into()
                    } else {
                        match &temp {
                            Some(t) => format!("{:.0}% ({t})", g.util),
                            None => format!("{:.0}%", g.util),
                        }
                    },
                    graphs: vec![
                        gspec("3D", "100%", &g.series.g3d, col(4), 100.0),
                        gspec(t!("Копирование", "Copy", ja: "コピー", pt: "Copiar", zh: "复制", es: "Copia", de: "Kopieren", fr: "Copie", tr: "Kopyala", tw: "複製"), "100%", &g.series.gcopy, col(4), 100.0),
                        gspec(t!("Видеокодирование", "Video encode", ja: "ビデオ エンコード", pt: "Codificação de vídeo", zh: "视频编码", es: "Codificación de video", de: "Videocodierung", fr: "Encodage vidéo", tr: "Video kodlama", tw: "視訊編碼"), "100%", &g.series.genc, col(4), 100.0),
                        gspec(t!("Видеодекодирование", "Video decode", ja: "ビデオ デコード", pt: "Decodificação de vídeo", zh: "视频解码", es: "Decodificación de video", de: "Videodecodierung", fr: "Décodage vidéo", tr: "Video çözme", tw: "視訊解碼"), "100%", &g.series.gdec, col(4), 100.0),
                        gspec(t!("Использование выделенной памяти GPU", "Dedicated GPU memory usage", ja: "専用 GPU メモリ使用量", pt: "Uso de memória dedicada da GPU", zh: "专用 GPU 内存使用量", es: "Uso de memoria de GPU dedicada", de: "Auslastung des dedizierten GPU-Speichers", fr: "Utilisation de la mémoire dédiée du GPU", tr: "Ayrılmış GPU belleği kullanımı", tw: "專用 GPU 記憶體使用量"), &gb(vram), &g.series.ded, col(4), vram_mb),
                        gspec(t!("Использование общей памяти GPU", "Shared GPU memory usage", ja: "共有 GPU メモリ使用量", pt: "Uso de memória compartilhada da GPU", zh: "共享 GPU 内存使用量", es: "Uso de memoria de GPU compartida", de: "Auslastung des gemeinsam genutzten GPU-Speichers", fr: "Utilisation de la mémoire partagée du GPU", tr: "Paylaşılan GPU belleği kullanımı", tw: "共用 GPU 記憶體使用量"), &gb(shared_total), &g.series.shr, col(4), (shared_total >> 20).max(1) as f32),
                    ],
                    layout: GLayout::Grid,
                    big_title: title,
                    device: name.clone(),
                    stats: vec![
                        (t!("Использование", "Utilization", ja: "使用率", pt: "Utilização", zh: "利用率", es: "Uso", de: "Auslastung", fr: "Utilisation", tr: "Kullanım", tw: "使用率").into(), format!("{:.0}%", g.util)),
                        (t!("Общая память GPU", "Shared GPU memory", ja: "共有 GPU メモリ", pt: "Memória compartilhada da GPU", zh: "共享 GPU 内存", es: "Memoria de GPU compartida", de: "Gemeinsam genutzter GPU-Speicher", fr: "Mémoire partagée du GPU", tr: "Paylaşılan GPU belleği", tw: "共用 GPU 記憶體").into(), format!("{}/{}", dec(g.shr_used as f64 / 1_073_741_824.0, 1), gb(shared_total))),
                        (t!("Память GPU", "GPU memory", ja: "GPU メモリ", pt: "Memória da GPU", zh: "GPU 内存", es: "Memoria de GPU", de: "GPU-Speicher", fr: "Mémoire du GPU", tr: "GPU belleği", tw: "GPU 記憶體").into(), format!("{}/{}", dec((g.ded_used + g.shr_used) as f64 / 1_073_741_824.0, 1), gb(vram + shared_total))),
                        (t!("Температура GPU", "GPU temperature", ja: "GPU 温度", pt: "Temperatura da GPU", zh: "GPU 温度", es: "Temperatura de la GPU", de: "GPU-Temperatur", fr: "Température du GPU", tr: "GPU sıcaklığı", tw: "GPU 溫度").into(), if g.low_power { t!("Сон (D3)", "Low power (D3)", zh: "低功耗 (D3)", tw: "低功耗 (D3)").into() } else { temp.clone().unwrap_or_else(|| "—".into()) }),
                    ],
                    stat_cols: 2,
                    facts: {
                        let dash = |s: &str| if s.is_empty() { "—".to_string() } else { s.to_string() };
                        vec![
                            (t!("Выделенная память GPU:", "Dedicated GPU memory:", ja: "専用 GPU メモリ:", pt: "Memória dedicada da GPU:", zh: "专用 GPU 内存：", es: "Memoria de GPU dedicada:", de: "Dedizierter GPU-Speicher:", fr: "Mémoire dédiée du GPU :", tr: "Ayrılmış GPU belleği:", tw: "專用 GPU 記憶體：").into(), format!("{}/{}", dec(g.ded_used as f64 / 1_073_741_824.0, 1), gb(vram))),
                            (t!("Версия драйвера:", "Driver version:", ja: "ドライバーのバージョン:", pt: "Versão do driver:", zh: "驱动程序版本：", es: "Versión del controlador:", de: "Treiberversion:", fr: "Version du pilote :", tr: "Sürücü sürümü:", tw: "驅動程式版本：").into(), dash(&g.reg.driver_version)),
                            (t!("Дата разработки:", "Driver date:", ja: "ドライバーの日付:", pt: "Data do driver:", zh: "驱动程序日期：", es: "Fecha del controlador:", de: "Treiberdatum:", fr: "Date du pilote :", tr: "Sürücü tarihi:", tw: "驅動程式日期：").into(), if g.reg.driver_date.is_empty() { "—".into() } else { ru_date(&g.reg.driver_date) }),
                            (t!("Версия DirectX:", "DirectX version:", ja: "DirectX のバージョン:", pt: "Versão do DirectX:", zh: "DirectX 版本：", es: "Versión de DirectX:", de: "DirectX-Version:", fr: "Version de DirectX :", tr: "DirectX sürümü:", tw: "DirectX 版本：").into(), dash(&a.dx)),
                            (t!("Физическое расположение:", "Physical location:", ja: "物理的な場所:", pt: "Local físico:", zh: "物理位置：", es: "Ubicación física:", de: "Physischer Standort:", fr: "Emplacement physique :", tr: "Fiziksel konum:", tw: "實體位置：").into(), dash(&a.location)),
                        ]
                    },
                    thumb: None,
                    composition: None,
                });
            }

            PerfKind::Npu(i) => {
                let npu = &d.npus[i];
                let title = format!("NPU {i}");
                v.push(PerfItem {
                    kind,
                    title: title.clone(),
                    line1: npu.adapter.name.clone(),
                    line2: format!("{:.0}%", npu.util),
                    graphs: vec![gspec(t!("Использование NPU", "NPU utilization", zh: "NPU 利用率", tw: "NPU 使用率"), "100%", &npu.series, col(4), 100.0)],
                    layout: GLayout::Single,
                    big_title: title,
                    device: npu.adapter.name.clone(),
                    stats: vec![(t!("Использование", "Utilization", zh: "利用率", tw: "使用率").into(), format!("{:.0}%", npu.util))],
                    stat_cols: 1,
                    facts: vec![
                        (t!("Выделенная память:", "Dedicated memory:", zh: "专用内存：", tw: "專用記憶體：").into(), gb(npu.adapter.dedicated)),
                        (t!("Общая память:", "Shared memory:", zh: "共享内存：", tw: "共用記憶體：").into(), gb(npu.adapter.shared)),
                    ],
                    thumb: None,
                    composition: None,
                });
            }

            PerfKind::Battery => {
                if let Some(b) = &d.battery {
                    let status = if b.charging {
                        t!("Зарядка", "Charging", zh: "正在充电", tw: "充電中")
                    } else if b.ac_online {
                        t!("От сети", "Plugged in", zh: "已接通电源", tw: "已接上電源")
                    } else {
                        t!("От батареи", "On battery", zh: "使用电池", tw: "使用電池")
                    };
                    let rate_w = if b.rate_mw != 0 {
                        format!("{:.1} W", (b.rate_mw as f64 / 1000.0).abs())
                    } else {
                        "—".into()
                    };
                    let rem = b.remaining_secs.map(|s| format!("{}h {}m", s / 3600, (s % 3600) / 60)).unwrap_or_else(|| "—".into());
                    let health = b.health_pct().map(|h| format!("{h:.0}%")).unwrap_or_else(|| "—".into());
                    let title = t!("Батарея", "Battery", zh: "电池", tw: "電池").to_string();
                    v.push(PerfItem {
                        kind,
                        title: title.clone(),
                        line1: status.into(),
                        line2: format!("{}% ({rate_w})", b.percent),
                        graphs: vec![gspec(t!("Заряд батареи", "Battery charge", zh: "电池电量", tw: "電池電量"), "100%", &d.battery_series, col(2), 100.0)],
                        layout: GLayout::Single,
                        big_title: title,
                        device: status.into(),
                        stats: vec![
                            (t!("Заряд", "Charge", zh: "电量", tw: "電量").into(), format!("{}%", b.percent)),
                            (t!("Мощность", "Power rate", zh: "实时功率", tw: "即時功率").into(), rate_w),
                            (t!("Осталось времени", "Time remaining", zh: "预计剩余时间", tw: "預估剩餘時間").into(), rem),
                            (t!("Здоровье батареи", "Battery health", zh: "电池健康度", tw: "電池健康度").into(), health),
                        ],
                        stat_cols: 2,
                        facts: vec![
                            (t!("Проектная ёмкость:", "Design capacity:", zh: "设计容量：", tw: "設計容量：").into(), if b.design_mwh > 0 { format!("{} mWh", b.design_mwh) } else { "—".into() }),
                            (t!("Полный заряд:", "Full charge capacity:", zh: "满充容量：", tw: "完整充電容量：").into(), if b.full_mwh > 0 { format!("{} mWh", b.full_mwh) } else { "—".into() }),
                            (t!("Текущая ёмкость:", "Current capacity:", zh: "当前容量：", tw: "目前容量：").into(), if b.current_mwh > 0 { format!("{} mWh", b.current_mwh) } else { "—".into() }),
                            (t!("Циклы:", "Cycle count:", zh: "循环次数：", tw: "循環次數：").into(), if b.cycle_count > 0 { b.cycle_count.to_string() } else { "—".into() }),
                        ],
                        thumb: None,
                        composition: None,
                    });
                }
            }
        }
    }
    v
}

impl PerfItem<'_> {
    pub fn metrics(&self) -> PerfMetrics {
        PerfMetrics {
            layout: self.layout,
            has_composition: self.composition.is_some(),
            stats_count: self.stats.len(),
            stat_cols: self.stat_cols,
            facts_count: self.facts.len(),
        }
    }
}

/// «10-19-2026» (месяц-день-год, как хранит драйвер) -> «19.10.2026».
pub fn ru_date(s: &str) -> String {
    let p: Vec<&str> = s.split(['-', '/']).collect();
    if let [m, d, y] = p[..] { format!("{d}.{m}.{y}") } else { s.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_device_name_gets_the_header_room_it_needs() {
        // «11th Gen Intel(R) Core(TM) i5-1135G7 @ 2.40GHz» — 452 px шрифтом Big, заголовок «CPU» — 63 px шрифтом Huge
        let (cpu, name, gap) = (63, 452, 16);
        assert_eq!(device_width(1400, cpu, name, gap), 452); // широкое окно: помещается целиком, а не 420 px
        assert_eq!(device_width(531, cpu, name, gap), 452); // ровно впритык
        assert_eq!(device_width(500, cpu, name, gap), 421); // тесно: обрезаем имя, но заголовок не трогаем
        assert_eq!(device_width(200, cpu, name, gap), 121);
        // совсем узкое окно: заголовок важнее, подпись исчезает, а не выталкивает его за край
        assert_eq!(device_width(70, cpu, name, gap), 0);
        assert_eq!(device_width(10, cpu, name, gap), 0);
        // короткая подпись никогда не растягивается
        assert_eq!(device_width(1400, 140, 90, gap), 90);
    }

    #[test]
    fn graph_span_follows_the_update_speed() {
        assert_eq!(graph_span(1000), "60 секунд"); // обычная
        assert_eq!(graph_span(500), "30 секунд"); // высокая
        assert_eq!(graph_span(4000), "4 минуты"); // низкая
    }

    #[test]
    fn logical_processor_tiles_stay_close_to_square() {
        use super::tile_cols;
        // 8 процессоров в широкой области — 4×2, как в диспетчере задач Windows
        assert_eq!(tile_cols(8, 1200, 600), 4);
        assert_eq!(tile_cols(4, 1200, 600), 2);
        assert_eq!(tile_cols(1, 1200, 600), 1);
        assert_eq!(tile_cols(2, 1200, 600), 2);
        // узкая высокая область укладывает их в колонку
        assert_eq!(tile_cols(4, 300, 1200), 1);
        // вырожденные размеры не делят на ноль
        assert_eq!(tile_cols(8, 0, 600), 1);
        assert_eq!(tile_cols(0, 1200, 600), 1);
        // плитка всегда не «уже» и не «ниже» разумного: отношение сторон не хуже 2:1 при 64 процессорах
        for n in [6, 12, 16, 24, 32, 64] {
            let c = tile_cols(n, 1200, 600);
            let rows = (n + c - 1) / c;
            let (w, h) = (1200.0 / c as f64, 600.0 / rows as f64);
            assert!((w / h).max(h / w) < 2.0, "n={n} cols={c} rows={rows}");
        }
    }

    #[test]
    fn rates_switch_units_like_windows() {
        assert_eq!(rate(0.0), "0 Кбит/с");
        assert_eq!(rate(0.4), "0 Кбит/с");
        assert_eq!(rate(8.0), "8,0 Кбит/с");
        assert_eq!(rate(999.0), "999 Кбит/с");
        assert_eq!(rate(1500.0), "1,5 Мбит/с");
        assert_eq!(rate(300_668.0), "301 Мбит/с"); // the numbers from #457, on a gigabit link
        assert_eq!(rate(530_544.0), "531 Мбит/с");
        assert_eq!(rate(2_500_000.0), "2,5 Гбит/с");
    }

    fn nic(name: &str) -> NicState {
        NicState { name: name.into(), rx: 0.0, tx: 0.0, bw: 1e9, s_rx: Default::default(), s_tx: Default::default() }
    }

    fn disk(number: u32, letters: &str) -> DiskState {
        DiskState {
            number,
            letters: letters.into(),
            info: crate::hw::DiskInfo { number, model: "TEST_DISK".into(), kind: "HDD".into(), bus: "SATA".into(), capacity: 2 << 40, formatted: 0, health: Default::default() },
            formatted: 1 << 40,
            active: 0.0,
            rd: 0.0,
            wr: 0.0,
            ms: 0.0,
            s_active: Default::default(),
            s_rd: Default::default(),
            s_wr: Default::default(),
        }
    }

    fn gpu(name: &str, vendor: u32) -> GpuState {
        GpuState {
            adapter: crate::gpu::Adapter { name: name.into(), vendor, luid: (vendor, 0), dedicated: 4 << 30, shared: 8 << 30, dx: "DirectX 12 (FL 12_1)".into(), location: "PCI-шина 0, устройство 2, функция 0".into(), hybrid_discrete: false, npu: false, software: false },
            reg: Default::default(),
            util: 0.0,
            ded_used: 0,
            shr_used: 0,
            temp: Some(55.0),
            low_power: false,
            series: Default::default(),
        }
    }

    #[test]
    fn several_disks_adapters_and_gpus_get_their_own_items() {
        let mut d = Data::new(crate::store::Settings::default());
        d.battery = None;
        d.npus.clear();
        d.disks = vec![disk(0, "C:"), disk(1, "D: E:")];
        d.nics = vec![nic("Intel Wi-Fi 6 AX200"), nic("Realtek PCIe GbE Family Controller"), nic("Qualcomm Wireless 802.11ac")];
        d.gpus = vec![gpu("Intel UHD Graphics", 0x8086), gpu("AMD Radeon RX", 0x1002)];
        let items = perf_items(&d);
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["ЦП", "Память", "Диск 0 (C:)", "Диск 1 (D: E:)", "Wi-Fi", "Ethernet", "Wi-Fi 2", "GPU 0", "GPU 1"]);
        assert_eq!(perf_kinds(&d).len(), items.len());
        // у каждого GPU — свои сведения: DirectX, расположение и температура (в том числе не NVIDIA)
        let g1 = items.last().unwrap();
        assert!(g1.facts.iter().any(|f| f.0.contains("DirectX") && f.1.contains("12")));
        assert!(g1.facts.iter().any(|f| f.0.contains("расположение") && f.1.contains("PCI")));
        assert!(g1.line2.contains("55 °C"));
        // второй диск — не системный
        let d1 = &items[3];
        assert!(d1.facts.iter().any(|f| f.0.contains("Системный") && f.1 == "Нет"));
        assert_eq!(conn_name("Bluetooth Device (Personal Area Network)"), "Bluetooth");
    }

    #[test]
    fn driver_date_is_converted_to_russian_order() {
        assert_eq!(ru_date("10-19-2026"), "19.10.2026");
        assert_eq!(ru_date("garbage"), "garbage");
    }

    #[test]
    fn battery_and_npu_perf_items_render_when_present() {
        let mut d = Data::new(crate::store::Settings::default());
        d.disks.clear();
        d.nics.clear();
        d.gpus.clear();
        d.npus = vec![NpuState {
            adapter: crate::gpu::NpuAdapter { name: "Test NPU".into(), luid: (1, 0), dedicated: 0, shared: 4 << 30 },
            util: 37.0,
            series: VecDeque::from([10.0, 37.0]),
        }];
        d.battery = Some(crate::hw::BatteryInfo {
            ac_online: false,
            charging: false,
            percent: 78,
            remaining_secs: Some(5400),
            design_mwh: 50000,
            full_mwh: 45000,
            current_mwh: 35100,
            rate_mw: -12500,
            voltage_mv: 11400,
            cycle_count: 120,
        });
        let items = perf_items(&d);
        assert!(items.iter().any(|i| matches!(i.kind, PerfKind::Npu(0)) && i.device == "Test NPU"));
        assert!(items.iter().any(|i| matches!(i.kind, PerfKind::Battery) && i.line2.contains("78%")));
    }

    #[test]
    fn perf_metrics_match_built_perf_items_for_every_kind() {
        let mut d = Data::new(crate::store::Settings::default());
        d.disks = vec![disk(0, "C:")];
        d.nics = vec![nic("Realtek PCIe GbE Family Controller")];
        d.gpus = vec![gpu("AMD Radeon(TM) Graphics", 0x1002)];
        let dimm = |kind: &'static str, mfr: &str| crate::hw::Dimm {
            size_mb: 8192,
            form: "DIMM",
            kind,
            speed: 3200,
            cfg_speed: 3200,
            locator: "DIMM_A1".into(),
            mfr: mfr.into(),
        };
        for cpu_graph in [0u8, 1] {
            d.cfg.cpu_graph = cpu_graph;
            d.series.cores = if cpu_graph == 1 { vec![VecDeque::new(); 4] } else { vec![] };
            for (dimms, expected_mem_facts) in [
                (vec![], 0),
                (vec![dimm("", "")], 4),
                (vec![dimm("DDR4", "")], 5),
                (vec![dimm("DDR4", "Crucial")], 6),
            ] {
                d.hw_mem = crate::hw::MemHw { dimms, slots: 2 };
                assert_eq!(perf_metrics(&d, PerfKind::Mem).facts_count, expected_mem_facts);
                for item in perf_items(&d) {
                    assert_eq!(perf_metrics(&d, item.kind), item.metrics(), "mismatch for {:?} cpu_graph={cpu_graph}", item.kind);
                }
            }
        }
    }

    #[test]
    fn perf_layout_reaches_all_rows_across_window_sizes_and_dpi() {
        let mut d = Data::new(crate::store::Settings::default());
        d.disks = vec![disk(0, "D:")];
        d.nics = vec![nic("Realtek PCIe GbE Family Controller")];
        d.gpus = vec![gpu("AMD Radeon(TM) Graphics", 0x1002)];
        let kinds = perf_kinds(&d);

        // Restored (~870x565), default (1000x740), intermediate (1280x800), and maximized (1920x1040) across 100%-200% DPI.
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let px = |v: f64| (v * scale).round() as i32;
            for (win_w, win_h, nav_open) in [(870.0, 565.0, false), (870.0, 565.0, true), (1000.0, 740.0, false), (1280.0, 800.0, false), (1920.0, 1040.0, false)] {
                let cw = px(win_w - 16.0);
                let ch = px(win_h - 39.0);
                let nav_w = px(if nav_open { NAV_W_OPEN } else { NAV_W });
                let body = R::new(nav_w, px(BAND_H), cw, ch);
                let list_w = px(268.0).min((body.w() / 3).max(px(200.0)));
                let vp = R::new(body.l + list_w + px(24.0), body.t + px(16.0), body.r - px(24.0), body.b - px(12.0));

                for &kind in &kinds {
                    let pl = perf_layout(vp, scale, perf_metrics(&d, kind));
                    assert!(pl.content_h >= 0 && pl.max_scroll >= 0);
                    // Scrolling to max_scroll must bring the bottom of the last stat/fact inside the viewport.
                    assert!(pl.last_bottom - pl.max_scroll <= vp.b, "clipped {kind:?} at {win_w}x{win_h} scale={scale}");
                    // 2-column stats must stay within the viewport horizontally even when nav is expanded,
                    // and never intrude into the facts column in side-by-side mode.
                    let right_col_l = vp.l + (pl.stat_cols as i32 - 1) * (pl.col_w + pl.col_gap);
                    assert!(right_col_l < pl.stats_r && pl.stats_r <= vp.r, "stat col off-screen for {kind:?} at {win_w}x{win_h} nav_open={nav_open}");
                    if pl.side_by_side {
                        assert!(pl.stats_r < pl.facts_x, "stats right edge overlaps facts for {kind:?} at {win_w}x{win_h} scale={scale}");
                    } else {
                        assert_eq!(pl.stats_r, vp.r);
                    }
                    // At 870x565, CPU, Disk, and GPU overflow vertically and therefore expose scroll range.
                    if win_w == 870.0 && win_h == 565.0 && !nav_open && matches!(kind, PerfKind::Cpu | PerfKind::Disk(_) | PerfKind::Gpu(_)) {
                        assert!(pl.max_scroll > 0, "expected scroll for {kind:?} at 870x565 scale={scale}");
                        assert!(!pl.side_by_side);
                    }
                    // Maximized 1920x1040 places facts beside stats and fits without needing a scrollbar.
                    if win_w == 1920.0 && win_h == 1040.0 {
                        assert!(pl.side_by_side, "expected side-by-side facts for {kind:?} when maximized");
                        assert_eq!(pl.max_scroll, 0, "maximized {kind:?} should fit without scrolling");
                    }
                }
            }
        }
    }

    #[test]
    fn split_header_keeps_short_titles_and_labels_untruncated() {
        // "Disk 0 (D:)" (130 px) + "WHALEKOM SSD 256GB" (210 px) in 490 px: both fit cleanly
        let (lr, rl) = split_header(0, 490, 130, 210, 12);
        assert!(lr >= 130 && 490 - rl >= 210 && rl - lr == 12);
        // "Dedicated GPU memory usage" (175 px) + "1.0 GB" (40 px) in 240 px: both fit cleanly
        let (lr, rl) = split_header(0, 240, 175, 40, 8);
        assert!(lr >= 175 && 240 - rl >= 40 && rl - lr == 8);
        // Overflow on left while right is small: right stays intact, left gets all remaining width
        let (lr, rl) = split_header(0, 240, 220, 40, 8);
        assert_eq!((lr, rl), (192, 200));
        // Overflow on both sides: splits evenly without overlap
        let (lr, rl) = split_header(0, 490, 300, 300, 12);
        assert_eq!((lr, rl), (239, 251));
    }

    #[test]
    fn tray_desc_follows_toggle_shortcut() {
        use winrust_common::shortcuts::{Action, MOD_ALT, MOD_CONTROL, NONE, Shortcut};
        assert!(tray_desc(Action::TaskmgrToggle.default()).contains("Ctrl+Alt+T"));
        assert!(tray_desc(Shortcut::new(MOD_CONTROL | MOD_ALT, b'M' as u32)).contains("Ctrl+Alt+M"));
        let off = tray_desc(NONE);
        assert!(!off.contains("Ctrl+Alt+T") && !off.contains("none"), "{off}");
    }
}
