use crate::typeahead;
use std::time::{Duration, Instant};
use winapi::shared::windef::HWND;
use super::*;

impl App {
    pub fn on_key(&self, hwnd: HWND, vk: u32) {
        use winrust_common::shortcuts::{current_mods, get, Action, MOD_ALT, MOD_CONTROL, MOD_WIN};
        let mods = current_mods();
        let (page, n) = {
            let ui = self.ui.borrow();
            (ui.page, ui.rows.len())
        };
        // Ctrl+C на «Производительности» копирует выбранный ресурс, как в диспетчере задач Windows
        if mods == MOD_CONTROL && vk == 'C' as u32 && self.ui.borrow().page == Page::Performance {
            return self.do_act(Act::CopyPerf);
        }
        if get(Action::TaskmgrSearch).matches(mods, vk) && self.ui.borrow().page_has_search() {
            unsafe { SetFocus(self.search.handle.hwnd().unwrap_or(hwnd)) };
            return;
        }
        if self.ui.borrow().has_table() && n > 0 {
            if get(Action::TaskmgrEndTask).matches(mods, vk) {
                self.do_act(Act::EndTask);
                self.invalidate();
                return;
            }
            if get(Action::TaskmgrRefresh).matches(mods, vk) {
                {
                    let mut ui = self.ui.borrow_mut();
                    ui.hold = None;
                    ui.rows.clear();
                }
                self.tick();
                self.rebuild(); // the list as it is known now, in its new order, until the fresh numbers arrive
                self.invalidate();
                return;
            }
        }
        // type-ahead: a letter typed over the list narrows the search, as in the Windows Task Manager (#563)
        if mods & (MOD_CONTROL | MOD_ALT | MOD_WIN) == 0 && self.ui.borrow().page_has_search() {
            if let Some(ch) = typeahead::key_char(vk, unsafe { GetKeyState(VK_SHIFT) } < 0) {
                if let Some(text) = typeahead::typed(&self.search.text(), ch) {
                    self.search.set_text(&text);
                    self.on_search_changed();
                    return;
                }
            }
        }
        if page == Page::Performance {
            let step = (ROW_H * 2.0 * self.scale).round();
            let mut ui = self.ui.borrow_mut();
            let (area, max_scroll) = ui.lay.as_ref().map_or((0.0, 0.0), |l| (l.perf_main.h() as f64, (l.perf_content_h - l.perf_main.h() as f64).max(0.0)));
            let page_step = (area * 0.85).max(step);
            let moved = match vk as i32 {
                VK_DOWN => { ui.scroll = (ui.scroll + step).clamp(0.0, max_scroll); true }
                VK_UP => { ui.scroll = (ui.scroll - step).clamp(0.0, max_scroll); true }
                VK_NEXT => { ui.scroll = (ui.scroll + page_step).clamp(0.0, max_scroll); true }
                VK_PRIOR => { ui.scroll = (ui.scroll - page_step).clamp(0.0, max_scroll); true }
                VK_HOME => { ui.scroll = 0.0; true }
                VK_END => { ui.scroll = max_scroll; true }
                VK_F5 => { drop(ui); self.tick(); return; }
                _ => false,
            };
            if moved {
                drop(ui);
                self.invalidate();
            }
            return;
        }
        if !self.ui.borrow().has_table() || n == 0 {
            return;
        }
        let cur = {
            let ui = self.ui.borrow();
            ui.sel.as_ref().and_then(|k| ui.rows.iter().position(|r| &r.key == k))
        };
        let step = ((self.ui.borrow().lay.as_ref().map_or(10, |l| l.rows_area.h()) as f64 / (ROW_H * self.scale).round()) as usize).max(1);
        let target = match vk as i32 {
            VK_DOWN => Some(cur.map_or(0, |c| (c + 1).min(n - 1))),
            VK_UP => Some(cur.map_or(0, |c| c.saturating_sub(1))),
            VK_NEXT => Some(cur.map_or(0, |c| (c + step).min(n - 1))),
            VK_PRIOR => Some(cur.map_or(0, |c| c.saturating_sub(step))),
            VK_HOME => Some(0),
            VK_END => Some(n - 1),
            VK_RIGHT | VK_LEFT => {
                let key = self.ui.borrow().sel.clone();
                if let Some(k) = key {
                    let want_open = vk as i32 == VK_RIGHT;
                    let open = self.ui.borrow().expanded.contains(&k);
                    if want_open != open && matches!(page, Page::Processes | Page::Users) {
                        self.toggle_expand(&k);
                    }
                }
                None
            }
            _ => None,
        };
        if let Some(t) = target {
            let mut ui = self.ui.borrow_mut();
            let t = skip_header(&ui.rows, t, !matches!(vk as i32, VK_UP | VK_PRIOR)); // the section headings are no rows to land on
            ui.sel = Some(ui.rows[t].key.clone());
            // держим выбранную строку в видимой области
            if let Some(lay) = ui.lay.clone() {
                let rh = (ROW_H * self.scale).round();
                let (top, bot) = (t as f64 * rh, (t as f64 + 1.0) * rh);
                if top < ui.scroll {
                    ui.scroll = top;
                } else if bot > ui.scroll + lay.rows_area.h() as f64 {
                    ui.scroll = bot - lay.rows_area.h() as f64;
                }
            }
        }
        self.invalidate();
    }

    // ================= страницы, строки =================
    pub fn go_page(&self, p: Page) {
        {
            let mut ui = self.ui.borrow_mut();
            if ui.page == p {
                return;
            }
            ui.page = p;
            ui.scroll = 0.0;
            ui.sel = None;
            ui.search.clear();
            ui.rows.clear();
            ui.hold = None;
            ui.tip = None;
        }
        self.search.set_text("");
        {
            let mut d = self.data.borrow_mut();
            match p {
                Page::Startup => d.load_startup(),
                Page::History => d.load_history(),
                _ => {}
            }
        }
        self.rebuild();
        self.save_settings();
    }

    pub fn rebuild(&self) {
        let d = self.data.borrow();
        let mut ui = self.ui.borrow_mut();
        if !ui.has_table() {
            return;
        }
        let mut rows = {
            let ctx = BuildCtx { page: ui.page, search: &ui.search, expanded: &ui.expanded, sort: ui.sort_of(ui.page) };
            build_rows(&d, &ctx)
        };
        // While the pointer is over the list or a row is selected the order stays put; the numbers keep
        // refreshing in place, so a process cannot move away right as it is clicked.
        if ui.hover_list || ui.sel.is_some() {
            let prev = ui.hold.take().unwrap_or_else(|| ui.rows.iter().map(|r| r.key.clone()).collect());
            rows = keep_order(rows, &prev);
            ui.hold = Some(rows.iter().map(|r| r.key.clone()).collect());
        } else {
            ui.hold = None;
        }
        if let Some(k) = ui.sel.clone() {
            if !rows.iter().any(|r| r.key == k) {
                ui.sel = None;
            }
        }
        ui.rows = rows;
    }

    pub(super) fn toggle_expand(&self, key: &str) {
        {
            let mut ui = self.ui.borrow_mut();
            if !ui.expanded.remove(key) {
                ui.expanded.insert(key.to_string());
            }
        }
        self.rebuild();
    }

    /// Из таймера: Windows-таймер может тикать чаще заданного, поэтому режем частоту.
    /// Hidden in the tray or minimized: nothing is drawn, so a look every 5 s (rules, history, notices) is enough.
    pub(super) fn hidden(&self) -> bool {
        self.win.handle.hwnd().is_none_or(|h| unsafe { IsWindowVisible(h) == 0 || IsIconic(h) != 0 })
    }

    pub fn on_timer(&self) {
        // the window icon follows the style and the variant (a no-op while they are unchanged)
        if let Some(h) = self.win.handle.hwnd() {
            winrust_common::icons::apply(h as _, 1);
        }
        // Elevated windows can miss appearance broadcasts from unelevated settings apps.
        self.refresh_system_theme();
        let Some(every) = Self::refresh_floor_ms(self.data.borrow().cfg.speed, self.hidden()) else { return };
        if self.last_tick.get().elapsed() >= Duration::from_millis(every) {
            self.last_tick.set(Instant::now());
            self.tick();
        }
    }

    pub fn tick(&self) {
        {
            let ui = self.ui.borrow();
            self.data.borrow_mut().want_gpu_temp = ui.page == Page::Performance && matches!(ui.perf_sel, PerfKind::Gpu(_));
        }
        let first = self.data.borrow().ticks == 0;
        if first {
            let notes = self.data.borrow_mut().refresh(); // the window is not shown yet: it opens with its list filled
            self.ticked(notes);
            return;
        }
        self.on_gathered(); // a result whose message got lost must not stop the ticks
        if !self.gathering.replace(true) {
            let (src, hwnd) = (self.data.borrow_mut().sources(), self.win.handle.hwnd().map_or(0, |h| h as usize));
            let tx = self.gathered.0.clone();
            let started = std::thread::Builder::new().spawn(move || {
                let _ = tx.send(gather(&src));
                unsafe { PostMessageW(hwnd as _, GATHERED, 0, 0) };
            });
            if started.is_err() {
                self.gathering.set(false);
            }
        }
    }

    /// The background reading is there.
    pub fn on_gathered(&self) {
        let Ok(g) = self.gathered.1.try_recv() else { return };
        self.gathering.set(false);
        let notes = self.data.borrow_mut().apply(g);
        self.ticked(notes);
    }

    fn ticked(&self, mut notes: Vec<String>) {
        notes.extend(crate::boost::take_done()); // фоновые действия страницы «Ускорение»
        notes.extend(crate::restart::take_failed());
        if !notes.is_empty() {
            let msg = notes.join("; ");
            self.toast(&msg);
            self.tray.show(&msg, Some(t!("Диспетчер задач", "Task Manager", ja: "タスク マネージャー", pt: "Gerenciador de Tarefas", zh: "任务管理器", es: "Administrador de tareas", de: "Task-Manager", fr: "Gestionnaire des tâches", tr: "Görev Yöneticisi", tw: "工作管理員", uk: "Диспетчер завдань")), None, None);
        }
        if self.hidden() {
            return; // the table, the page lists and the repaint wait until the window is shown
        }
        {
            let page = self.ui.borrow().page;
            let mut d = self.data.borrow_mut();
            if page == Page::Startup && d.every(10) {
                d.load_startup();
            }
            if page == Page::History && d.every(30) {
                d.load_history();
            }
        }
        self.rebuild();
        {
            let mut ui = self.ui.borrow_mut();
            if ui.toast.as_ref().is_some_and(|t| t.1.elapsed() > Duration::from_secs(4)) {
                ui.toast = None;
            }
        }
        self.invalidate();
    }

    pub fn toast(&self, msg: &str) {
        self.ui.borrow_mut().toast = Some((msg.to_string(), Instant::now()));
        self.invalidate();
    }

    pub fn on_search_changed(&self) {
        let t = self.search.text();
        {
            let mut ui = self.ui.borrow_mut();
            ui.search = t;
            ui.scroll = 0.0;
            ui.hold = None;
            ui.rows.clear();
        }
        self.rebuild();
        self.invalidate();
    }

    // ================= кнопки, настройки =================
}
