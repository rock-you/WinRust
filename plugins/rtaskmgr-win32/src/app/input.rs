//! Input handling, hit-testing, and keyboard/mouse dispatch for `App`.
use super::*;

impl App {
    pub fn btn_enabled(&self, ui: &Ui, d: &Data, b: Btn) -> bool {
        let has_sel = ui.sel.is_some() || !ui.multi_sel.is_empty();
        match b {
            Btn::RunTask | Btn::More | Btn::ConnFilter | Btn::PickWin | Btn::Pause | Btn::HideSys | Btn::Panel | Btn::TreeView | Btn::HistMode => true,
            Btn::HistRange => ui.hist_mode == HistMode::Timeline,
            Btn::WatchStop => d.watch.is_some(),
            Btn::ConnClose => ui
                .sel
                .as_ref()
                .and_then(|k| ui.rows.iter().find(|r| &r.key == k))
                .and_then(|r| r.aux.parse::<usize>().ok())
                .and_then(|idx| d.conns.get(idx))
                .is_some_and(|c| c.proto == sys::ConnProto::Tcp4 && c.state != 2),
            Btn::EndTask | Btn::Efficiency | Btn::SvcStart | Btn::SvcStop | Btn::StartEnable | Btn::StartDisable | Btn::RuleDelete | Btn::BoostOn | Btn::BoostOff => {
                let _ = d;
                has_sel
            }
        }
    }

    // ================= события мыши/клавиатуры =================
    pub fn on_mouse_move(&self, hwnd: HWND, x: i32, y: i32) {
        if self.ui.borrow().picking_window {
            let (sx, sy) = self.to_screen(hwnd, x, y);
            let msg = if let Some((pid, title)) = sys::pid_at_screen_point(sx, sy) {
                let pname = self.data.borrow().procs.iter().find(|p| p.pid == pid).map(|p| p.name.clone()).unwrap_or_default();
                if title.is_empty() {
                    format!("PID {pid} — {pname}")
                } else {
                    format!("PID {pid} — {pname} — {title}")
                }
            } else {
                t!("Наведите на окно и нажмите (Esc — отмена)", "Point to a window and click (Esc to cancel)", zh: "将准星移至目标窗口并点击（Esc 取消）", tw: "將準心移至目標視窗並點擊（Esc 取消）").to_string()
            };
            self.toast(&msg);
            return;
        }
        let mut ui = self.ui.borrow_mut();
        ui.mouse = (x, y);
        ui.hover_list = !ui.run && ui.has_table() && ui.lay.as_ref().is_some_and(|l| l.rows_area.contains(x, y));
        // тянем границу колонки: ширина = начальная + сдвиг мыши
        if let Some((i, x0, w0)) = ui.col_drag
            && let Some(lay) = ui.lay.clone() {
                let s = self.scale;
                let j = i - 1;
                // не даём колонке уехать за правый край таблицы
                let max_w = (((lay.rows_area.r - lay.col_x[j]) as f64) / s - 8.0).clamp(COL_MIN, COL_MAX);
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
        let hit = self.hit_test(&ui, x, y);
        let mut redraw = hit != ui.hit;
        ui.hit = hit;
        if ui.page == Page::History && ui.hist_mode != HistMode::Table {
            let next_hover = ui.lay.as_ref().and_then(|l| l.hist_graph.contains(x, y).then_some(x));
            if next_hover != ui.hist_hover {
                ui.hist_hover = next_hover;
                redraw = true;
            }
        }
        if let Some((sy, s0)) = ui.drag
            && let Some(lay) = ui.lay.clone() {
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
        // подсказка над ячейкой «Подозрительное» или над иконками панели инструментов
        let mut want_tip: Option<(String, (i32, i32))> = None;
        if let Hit::Button(b) = hit {
            let txt = match b {
                Btn::PickWin => Some(t!("Найти процесс по окну (перетащите или нажмите на окно)", "Find process by window (drag or click onto a window)", zh: "拾取屏幕窗口以定位进程", tw: "選取螢幕視窗以定位處理程序")),
                Btn::Pause => Some(t!("Пауза обновления списка (Ctrl+P / Pause)", "Pause list refresh (Ctrl+P / Pause)", zh: "暂停刷新列表（Ctrl+P / Pause）", tw: "暫停重新整理清單（Ctrl+P / Pause）")),
                Btn::HideSys => Some(t!("Скрыть системные процессы", "Hide system processes", zh: "隐藏系统进程", tw: "隱藏系統處理程序")),
                Btn::TreeView => Some(t!("Дерево процессов", "Process tree", zh: "进程树视图", tw: "處理程序樹狀檢視")),
                Btn::Panel => Some(t!("Панель сведений", "Details panel", zh: "详情面板", tw: "詳細資料面板")),
                Btn::More => Some(t!("Дополнительные действия", "More actions", zh: "更多操作", tw: "更多動作")),
                _ => None,
            };
            if let Some(s) = txt {
                want_tip = Some((s.to_string(), (x, y)));
            }
        } else if let (Hit::Row(i), Some(lay)) = (hit, &ui.lay)
            && ui.page == Page::Processes {
                let last = lay.col_x.len() - 2;
                if x >= lay.col_x[last] && x < lay.col_x[last + 1]
                    && let Some(r) = ui.rows.get(i)
                        && !r.tip.is_empty() {
                            want_tip = Some((r.tip.clone(), (x, y)));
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

    fn pending_tip(&self) -> &'static RefCell<Option<(String, (i32, i32))>> {
        thread_local! { static P: &'static RefCell<Option<(String, (i32, i32))>> = Box::leak(Box::new(RefCell::new(None))); }
        P.with(|p| *p)
    }

    pub fn on_tip_timer(&self, hwnd: HWND) {
        unsafe { KillTimer(hwnd, 77) };
        let Some(tip) = self.pending_tip().borrow_mut().take() else { return };
        if !sys::is_admin()
            && let Some(log) = std::env::var_os("RTASKMGR_TIP_LOG")
        {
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

    pub fn on_lbutton_down(&self, hwnd: HWND, x: i32, y: i32) {
        if self.ui.borrow().picking_window {
            let (sx, sy) = self.to_screen(hwnd, x, y);
            self.finish_window_pick(sx, sy);
            return;
        }
        unsafe { SetFocus(hwnd) };
        let hit = {
            let mut ui = self.ui.borrow_mut();
            ui.tip = None;
            self.hit_test(&ui, x, y)
        };
        match hit {
            Hit::RunOk => self.run_command(),
            Hit::RunCancel => self.close_run_dialog(),
            Hit::RunBrowse => self.browse_file(),
            Hit::RunPanel => self.run_input.set_focus(), // клик по панели не должен отбирать ввод у поля
            Hit::NavToggle => {
                let mut ui = self.ui.borrow_mut();
                ui.nav_open = !ui.nav_open;
            }
            Hit::Nav(i) => self.go_page(NAV[i].0),
            Hit::Button(b) => self.on_button(hwnd, b),
            Hit::ColResize(i) => {
                {
                    let mut ui = self.ui.borrow_mut();
                    if let Some(lay) = &ui.lay {
                        let w0 = (lay.col_x[i] - lay.col_x[i - 1]) as f64 / self.scale;
                        ui.col_drag = Some((i, x, w0));
                    }
                }
                unsafe { SetCapture(hwnd) };
            }
            Hit::Header(i) => {
                {
                    let mut ui = self.ui.borrow_mut();
                    let cols = columns(ui.page);
                    let cur = ui.sort_of(ui.page);
                    let numeric = cols[i].align == Align::Right || cols[i].metric.is_some();
                    let ns = if cur.0 == i { (i, !cur.1) } else { (i, numeric) };
                    let p = ui.page;
                    ui.sorts.insert(p, ns);
                    // an explicit sort click must apply at once, even though the pointer is in the header
                    ui.hold = None;
                    ui.rows.clear();
                }
                self.rebuild();
            }
            Hit::Chevron(i) => {
                let key = self.ui.borrow().rows.get(i).map(|r| r.key.clone());
                if let Some(k) = key {
                    self.toggle_expand(&k);
                }
            }
            Hit::Row(i) => {
                let mut dbl: Option<String> = None;
                let ctrl = unsafe { GetKeyState(VK_CONTROL) } < 0;
                let shift = unsafe { GetKeyState(VK_SHIFT) } < 0;
                {
                    let mut ui = self.ui.borrow_mut();
                    if let Some(r) = ui.rows.get(i) {
                        let key = r.key.clone();
                        if shift {
                            let anchor = ui.sel.as_ref().and_then(|ak| ui.rows.iter().position(|x| &x.key == ak)).unwrap_or(i);
                            let (lo, hi) = (anchor.min(i), anchor.max(i));
                            ui.multi_sel.clear();
                            let range_keys: Vec<String> = ui.rows[lo..=hi].iter().map(|x| x.key.clone()).collect();
                            ui.multi_sel.extend(range_keys);
                            ui.sel = Some(key);
                        } else if ctrl {
                            if ui.multi_sel.is_empty()
                                && let Some(prev) = ui.sel.clone()
                            {
                                ui.multi_sel.insert(prev);
                            }
                            if !ui.multi_sel.remove(&key) {
                                ui.multi_sel.insert(key.clone());
                                ui.sel = Some(key);
                            } else if ui.sel.as_deref() == Some(&key) {
                                ui.sel = ui.multi_sel.iter().next().cloned();
                            }
                        } else {
                            let now = Instant::now();
                            if let Some((t, k)) = &ui.last_click
                                && *k == key && now.duration_since(*t) < Duration::from_millis(450) {
                                    dbl = Some(key.clone());
                                }
                            ui.last_click = Some((now, key.clone()));
                            ui.multi_sel.clear();
                            ui.multi_sel.insert(key.clone());
                            ui.sel = Some(key);
                        }
                        ui.detail_scroll = 0.0;
                    }
                }
                self.ensure_inspect_cache();
                if let Some(k) = dbl {
                    if self.ui.borrow().page == Page::Connections {
                        self.do_act(Act::GoToProc);
                    } else {
                        self.toggle_expand(&k);
                    }
                }
            }
            Hit::VBar => {
                let mut ui = self.ui.borrow_mut();
                ui.drag = Some((y, ui.scroll));
                unsafe { SetCapture(hwnd) };
            }
            Hit::PerfItem(i) => {
                let kind = perf_kinds(&self.data.borrow()).get(i).copied();
                if let Some(k) = kind {
                    let mut ui = self.ui.borrow_mut();
                    if ui.perf_sel != k {
                        ui.perf_sel = k;
                        ui.scroll = 0.0;
                        ui.drag = None;
                    }
                    drop(ui);
                    self.data.borrow_mut().want_gpu_temp = matches!(k, PerfKind::Gpu(_)); // температура сразу, не ждать следующего такта
                }
            }
            Hit::Setting(i) => self.on_setting(i, x),
            Hit::DetailTab(tab) => {
                {
                    let mut ui = self.ui.borrow_mut();
                    ui.inspect_tab = tab;
                    ui.detail_scroll = 0.0;
                }
                self.ensure_inspect_cache();
            }
            Hit::DetailCopy => return self.do_act(Act::CopyInspect),
            Hit::DetailWatch => return self.do_act(Act::WatchProc),
            Hit::DetailPanel => {}
            Hit::None => {
                // double-click on the Performance graph switches the graph summary view, as in Windows' Task Manager
                let toggle = {
                    let mut ui = self.ui.borrow_mut();
                    let on_graph = ui.page == Page::Performance && ui.lay.as_ref().is_some_and(|l| l.perf_main.contains(x, y));
                    let now = Instant::now();
                    let dbl = on_graph && ui.last_click.as_ref().is_some_and(|(t, k)| k == PERF_GRAPH && now.duration_since(*t) < Duration::from_millis(450));
                    ui.last_click = on_graph.then(|| (now, PERF_GRAPH.to_string())).filter(|_| !dbl);
                    dbl
                };
                if toggle {
                    return self.do_act(Act::ToggleSummary);
                }
                // clicking an empty spot in the list drops the selection and lets the auto-sort resume
                let mut ui = self.ui.borrow_mut();
                let in_rows = ui.lay.as_ref().is_some_and(|l| l.rows_area.contains(x, y));
                if in_rows {
                    ui.sel = None;
                    ui.multi_sel.clear();
                    ui.hold = None;
                }
            }
        }
        self.invalidate();
    }

    pub fn on_lbutton_up(&self) {
        if self.ui.borrow().picking_window {
            let (sx, sy) = nwg::GlobalCursor::position();
            if sys::pid_at_screen_point(sx, sy).is_some() {
                self.finish_window_pick(sx, sy);
            }
            return;
        }
        let mut ui = self.ui.borrow_mut();
        let resized = ui.col_drag.take().is_some();
        if ui.drag.take().is_some() || resized {
            unsafe { ReleaseCapture() };
        }
        drop(ui);
        if resized {
            self.save_settings(); // ширины колонок переживают перезапуск
        }
    }

    pub fn on_wheel(&self, delta: i16) {
        let mut ui = self.ui.borrow_mut();
        let step = delta as f64 / 120.0 * 3.0 * (ROW_H * self.scale).round();
        if ui.lay.as_ref().is_some_and(|l| l.detail_panel.w() > 0 && l.detail_panel.contains(ui.mouse.0, ui.mouse.1)) {
            ui.detail_scroll = (ui.detail_scroll - step).clamp(0.0, 20_000.0);
        } else {
            ui.scroll -= step;
        }
        ui.tip = None;
        drop(ui);
        self.invalidate();
    }

    pub fn on_rbutton_up(&self, hwnd: HWND, x: i32, y: i32) {
        if self.ui.borrow().picking_window {
            self.cancel_window_pick();
            return;
        }
        let hit = {
            let ui = self.ui.borrow();
            self.hit_test(&ui, x, y)
        };
        if self.ui.borrow().page == Page::Performance {
            let inside = self.ui.borrow().lay.as_ref().is_some_and(|l| l.body.contains(x, y));
            if inside {
                if let Hit::PerfItem(i) = hit {
                    let kinds = perf_kinds(&self.data.borrow());
                    if let Some(k) = kinds.get(i) {
                        self.ui.borrow_mut().perf_sel = *k;
                    }
                    self.invalidate();
                }
                let items = self.perf_menu();
                let (px, py) = self.to_screen(hwnd, x, y);
                if let Some(a) = self.show_menu(hwnd, &items, px, py) {
                    self.do_act(a);
                }
            }
            return;
        }
        if let Hit::Row(i) | Hit::Chevron(i) = hit {
            {
                let mut ui = self.ui.borrow_mut();
                if let Some(r) = ui.rows.get(i) {
                    let key = r.key.clone();
                    if !ui.is_selected(&key) {
                        ui.multi_sel.clear();
                        ui.multi_sel.insert(key.clone());
                        ui.sel = Some(key);
                    }
                }
            }
            self.invalidate();
            let items = self.row_menu();
            let (px, py) = self.to_screen(hwnd, x, y);
            if let Some(a) = self.show_menu(hwnd, &items, px, py) {
                self.do_act(a);
            }
        }
    }

    pub(super) fn to_screen(&self, hwnd: HWND, x: i32, y: i32) -> (i32, i32) {
        let mut p = winapi::shared::windef::POINT { x, y };
        unsafe { ClientToScreen(hwnd, &mut p) };
        (p.x, p.y)
    }

    pub fn on_key(&self, hwnd: HWND, vk: u32) {
        if vk as i32 == VK_ESCAPE && self.ui.borrow().picking_window {
            self.cancel_window_pick();
            return;
        }
        use winrust_common::shortcuts::{current_mods, get, Action, MOD_ALT, MOD_CONTROL, MOD_WIN};
        let mods = current_mods();
        let (page, n) = {
            let ui = self.ui.borrow();
            (ui.page, ui.rows.len())
        };
        if vk as i32 == VK_PAUSE || (mods == MOD_CONTROL && vk == 'P' as u32) {
            self.do_act(Act::TogglePause);
            return;
        }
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
                self.invalidate();
                return;
            }
        }
        if mods == MOD_CONTROL && vk == 'A' as u32 && self.ui.borrow().has_table() && n > 0 {
            let mut ui = self.ui.borrow_mut();
            ui.multi_sel = ui.rows.iter().map(|r| r.key.clone()).collect();
            if ui.sel.is_none() {
                ui.sel = ui.rows.first().map(|r| r.key.clone());
            }
            drop(ui);
            self.invalidate();
            return;
        }
        // type-ahead: a letter typed over the list narrows the search, as in the Windows Task Manager (#563)
        if mods & (MOD_CONTROL | MOD_ALT | MOD_WIN) == 0 && self.ui.borrow().page_has_search()
            && let Some(ch) = typeahead::key_char(vk, unsafe { GetKeyState(VK_SHIFT) } < 0)
            && let Some(text) = typeahead::typed(&self.search.text(), ch)
        {
            self.search.set_text(&text);
            self.on_search_changed();
            return;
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
                let target = {
                    let ui = self.ui.borrow();
                    ui.sel
                        .as_ref()
                        .and_then(|k| ui.rows.iter().find(|r| &r.key == k))
                        .filter(|r| r.expandable)
                        .map(|r| (r.key.clone(), r.expanded))
                };
                if let Some((k, open)) = target {
                    let want_open = vk as i32 == VK_RIGHT;
                    if want_open != open && matches!(page, Page::Processes | Page::Users) {
                        self.toggle_expand(&k);
                    }
                }
                None
            }
            _ => None,
        };
        if let Some(t) = target {
            {
                let mut ui = self.ui.borrow_mut();
                let t = skip_header(&ui.rows, t, !matches!(vk as i32, VK_UP | VK_PRIOR)); // the section headings are no rows to land on
                let key = ui.rows[t].key.clone();
                ui.multi_sel.clear();
                ui.multi_sel.insert(key.clone());
                ui.sel = Some(key);
                ui.detail_scroll = 0.0;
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
            self.ensure_inspect_cache();
        }
        self.invalidate();
    }
}
