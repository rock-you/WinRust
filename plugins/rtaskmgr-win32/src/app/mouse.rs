use crate::sys;
use std::cell::RefCell;
use winapi::shared::windef::HWND;
use super::*;

impl App {
    pub(super) fn hit_test(&self, ui: &Ui, x: i32, y: i32) -> Hit {
        let Some(lay) = &ui.lay else { return Hit::None };
        // открытое окно «Запустить новую задачу» забирает ввод целиком
        if ui.run {
            return if lay.run_ok.contains(x, y) {
                Hit::RunOk
            } else if lay.run_cancel.contains(x, y) {
                Hit::RunCancel
            } else if lay.run_browse.contains(x, y) {
                Hit::RunBrowse
            } else if lay.run_panel.contains(x, y) || lay.run_input.contains(x, y) {
                Hit::RunPanel
            } else {
                Hit::RunCancel // клик мимо панели закрывает, как у модального окна
            };
        }
        if lay.nav_toggle.contains(x, y) {
            return Hit::NavToggle;
        }
        if let Some(i) = lay.nav_items.iter().position(|r| r.contains(x, y)) {
            return Hit::Nav(i);
        }
        if lay.band.contains(x, y) {
            return lay.buttons.iter().find(|b| b.0.contains(x, y)).map_or(Hit::None, |b| Hit::Button(b.1));
        }
        match ui.page {
            Page::Performance => {
                if lay.perf_content_h > lay.perf_main.h() as f64 && lay.vbar.contains(x, y) && x >= lay.vbar.r - (12.0 * self.scale) as i32 {
                    return Hit::VBar;
                }
                lay.perf_items.iter().position(|r| r.contains(x, y)).map_or(Hit::None, Hit::PerfItem)
            }
            Page::Settings => lay.setting_cards.iter().position(|c| c.0.contains(x, y)).map_or(Hit::None, Hit::Setting),
            _ if ui.has_table() => {
                if lay.header.contains(x, y) {
                    let cols = columns(ui.page);
                    // сначала границы колонок: попасть в них должно быть проще, чем в заголовок (сортировку)
                    let tol = (5.0 * self.scale) as i32;
                    for i in 1..lay.col_x.len() {
                        if cols[i - 1].w == 0.0 {
                            continue; // гибкая колонка занимает остаток — тянуть её границу нечего
                        }
                        if (x - lay.col_x[i]).abs() <= tol {
                            return Hit::ColResize(i);
                        }
                    }
                    return (0..cols.len()).find(|&i| x >= lay.col_x[i] && x < lay.col_x[i + 1]).map_or(Hit::None, Hit::Header);
                }
                if lay.rows_area.contains(x, y) {
                    let content = ui.rows.len() as f64 * (ROW_H * self.scale).round();
                    if content > lay.rows_area.h() as f64 && x >= lay.rows_area.r - (10.0 * self.scale) as i32 {
                        return Hit::VBar;
                    }
                    let i = ((y - lay.rows_area.t) as f64 + ui.scroll) / (ROW_H * self.scale).round();
                    let i = i.floor() as usize;
                    if i < ui.rows.len() {
                        let r = &ui.rows[i];
                        if r.header {
                            return Hit::None; // a section heading is no row to select
                        }
                        let chev_x = lay.col_x[0] + (12.0 * self.scale) as i32 + r.depth as i32 * (22.0 * self.scale) as i32;
                        if matches!(ui.page, Page::Processes | Page::Users) && r.expandable && x >= chev_x - (4.0 * self.scale) as i32 && x < chev_x + (22.0 * self.scale) as i32 {
                            return Hit::Chevron(i);
                        }
                        return Hit::Row(i);
                    }
                }
                Hit::None
            }
            _ => Hit::None,
        }
    }

    pub fn btn_enabled(&self, ui: &Ui, d: &Data, b: Btn) -> bool {
        let has_sel = ui.sel.is_some();
        match b {
            Btn::RunTask | Btn::More => true,
            Btn::EndTask | Btn::Restart | Btn::Efficiency | Btn::SvcStart | Btn::SvcStop | Btn::StartEnable | Btn::StartDisable | Btn::RuleDelete | Btn::BoostOn | Btn::BoostOff => {
                let _ = d;
                has_sel
            }
        }
    }

    // ================= события мыши/клавиатуры =================
    pub fn on_mouse_move(&self, hwnd: HWND, x: i32, y: i32) {
        let mut ui = self.ui.borrow_mut();
        ui.mouse = (x, y);
        ui.hover_list = !ui.run && ui.has_table() && ui.lay.as_ref().is_some_and(|l| l.rows_area.contains(x, y));
        // тянем границу колонки: ширина = начальная + сдвиг мыши
        if let Some((i, x0, w0)) = ui.col_drag {
            if let Some(lay) = ui.lay.clone() {
                let s = self.scale;
                let j = i - 1;
                // не даём колонке уехать за правый край таблицы
                let max_w = (((lay.body.r - lay.col_x[j]) as f64) / s - 8.0).clamp(COL_MIN, COL_MAX);
                let w = (w0 + (x - x0) as f64 / s).clamp(COL_MIN, max_w);
                ui.hit = Hit::ColResize(i);
                let page = ui.page;
                drop(ui);
                {
                    let mut d = self.data.borrow_mut();
                    let v = d.cfg.colw.entry(page as usize).or_insert_with(|| columns(page).iter().map(|c| c.w).collect());
                    if v.len() < j + 1 {
                        v.resize(j + 1, 0.0);
                    }
                    v[j] = w;
                }
                self.invalidate();
                return;
            }
        }
        let hit = self.hit_test(&ui, x, y);
        let mut redraw = hit != ui.hit;
        ui.hit = hit;
        if let Some((sy, s0)) = ui.drag {
            if let Some(lay) = ui.lay.clone() {
                let (content, area) = if ui.page == Page::Performance {
                    (lay.perf_content_h, lay.perf_main.h() as f64)
                } else {
                    (ui.rows.len() as f64 * (ROW_H * self.scale).round(), lay.rows_area.h() as f64)
                };
                if content > area && area > 0.0 {
                    let thumb = ((area / content) * area).max(24.0 * self.scale).min(area);
                    ui.scroll = (s0 + (y - sy) as f64 * (content - area) / (area - thumb).max(1.0)).clamp(0.0, content - area);
                    redraw = true;
                }
            }
        }
        // подсказка над ячейкой «Подозрительное»: появляется после короткой паузы
        let mut want_tip: Option<(String, (i32, i32))> = None;
        if let (Hit::Row(i), Some(lay)) = (hit, &ui.lay) {
            if ui.page == Page::Processes {
                let last = lay.col_x.len() - 2;
                if x >= lay.col_x[last] && x < lay.col_x[last + 1] {
                    if let Some(r) = ui.rows.get(i) {
                        if !r.tip.is_empty() {
                            want_tip = Some((r.tip.clone(), (x, y)));
                        }
                    }
                }
            }
        }
        if want_tip.is_none() && ui.tip.is_some() {
            ui.tip = None;
            redraw = true;
        }
        let pending = want_tip.is_some();
        drop(ui);
        unsafe {
            if pending {
                *self.pending_tip().borrow_mut() = want_tip;
                SetTimer(hwnd, 77, 350, None);
            } else {
                KillTimer(hwnd, 77);
            }
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
        }
        if redraw {
            self.invalidate();
        }
    }

    pub(super) fn pending_tip(&self) -> &'static RefCell<Option<(String, (i32, i32))>> {
        thread_local! { static P: &'static RefCell<Option<(String, (i32, i32))>> = Box::leak(Box::new(RefCell::new(None))); }
        P.with(|p| *p)
    }

    pub fn on_tip_timer(&self, hwnd: HWND) {
        unsafe { KillTimer(hwnd, 77) };
        let Some(tip) = self.pending_tip().borrow_mut().take() else { return };
        if let Some(log) = std::env::var_os("RTASKMGR_TIP_LOG").filter(|_| !sys::is_admin()) {
            let _ = std::fs::write(log, &tip.0); // только для автотестов: какой текст показала бы подсказка
        }
        self.ui.borrow_mut().tip = Some(tip);
        self.invalidate();
    }

    pub fn on_mouse_leave(&self) {
        let mut ui = self.ui.borrow_mut();
        ui.hit = Hit::None;
        ui.hover_list = false;
        ui.tip = None;
        drop(ui);
        self.invalidate();
    }

}
