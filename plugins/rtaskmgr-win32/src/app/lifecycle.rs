use crate::{store, sys};
use native_windows_gui as nwg;
use std::{ptr::null, time::Instant};
use super::*;

impl App {
    /// Открывает своё окно ввода вместо диалога «Выполнить» проводника: тот живёт в отдельном
    /// COM-процессе explorer.exe и висит ещё десятки секунд после закрытия.
    pub fn open_run_dialog(&self) {
        self.search.set_visible(false);
        {
            let mut ui = self.ui.borrow_mut();
            ui.run = true;
            ui.tip = None;
        }
        self.run_input.set_text("");
        self.invalidate();
        self.place_run_input();
        self.run_input.set_focus();
    }

    pub fn close_run_dialog(&self) {
        if !self.ui.borrow().run {
            return;
        }
        self.ui.borrow_mut().run = false;
        self.run_input.set_visible(false);
        // фокус возвращаем окну: иначе он остаётся на скрытом поле ввода
        if let Some(h) = self.win.handle.hwnd() {
            unsafe { SetFocus(h) };
        }
        self.invalidate();
    }

    /// «Обзор…»: обычный диалог открытия файла, путь подставляется в поле ввода.
    pub(super) fn browse_file(&self) {
        let Some(path) = self.win.handle.hwnd().and_then(|h| sys::pick_file(h, &self.run_input.text())) else { return };
        // путь с пробелами — в кавычках, как это делает «Выполнить»
        let text = if path.contains(' ') { format!("\"{path}\"") } else { path };
        self.run_input.set_text(&text);
        self.run_input.set_focus();
    }

    pub fn run_command(&self) {
        if !self.ui.borrow().run {
            return;
        }
        let cmd = self.run_input.text();
        self.close_run_dialog();
        if cmd.trim().is_empty() {
            return;
        }
        if !sys::run_task(&cmd) {
            self.toast(&tf!("Не удалось запустить: {cmd}", "Could not start: {cmd}", ja: "起動できませんでした: {cmd}", pt: "Não foi possível iniciar: {cmd}", zh: "无法启动：{cmd}", es: "No se pudo iniciar: {cmd}", tw: "無法啟動：{cmd}", uk: "Не вдалося запустити: {cmd}"));
        }
    }

    /// Ставит поле ввода поверх нарисованной рамки (как `place_search` для панели поиска).
    pub fn place_run_input(&self) {
        let ui = self.ui.borrow();
        let Some(lay) = &ui.lay else { return };
        let show = ui.run;
        let s = self.scale;
        let r = lay.run_input;
        if self.run_rect.get() != r || self.run_input.visible() != show {
            self.run_rect.set(r);
            let lg = |v: i32| (v as f64 / s).round() as i32;
            self.run_input.set_position(lg(r.l) + 2, lg(r.t) + 4);
            self.run_input.set_size((lg(r.w()) - 4).max(40) as u32, 22);
            self.run_input.set_visible(show);
        }
    }

    // ================= проверка попаданий =================

    pub fn refresh_system_theme(&self) {
        // Setting changes can arrive synchronously during another UI operation.
        let (Ok(data), Ok(ui)) = (self.data.try_borrow(), self.ui.try_borrow_mut()) else { return };
        let changed = follows_changed_theme(data.cfg.theme, ui.th.dark, sys::system_dark);
        drop(ui);
        drop(data);
        if changed {
            self.apply_theme();
        }
    }

    pub fn apply_theme(&self) {
        let dark = {
            let d = self.data.borrow();
            match d.cfg.theme {
                0 => false,
                1 => true,
                _ => sys::system_dark(),
            }
        };
        let th = crate::ui::current_theme(dark);
        self.ui.borrow_mut().th = th;
        if let Some(h) = self.win.handle.hwnd() {
            sys::set_titlebar(h, th);
        }
        unsafe {
            let old = self.edit_brush.replace(winapi::um::wingdi::CreateSolidBrush(th.panel.c()) as isize);
            if old != 0 {
                winapi::um::wingdi::DeleteObject(old as _);
            }
        }
        set_menu_theme(th.dark);
        self.invalidate();
        for h in [self.search.handle.hwnd(), self.run_input.handle.hwnd()].into_iter().flatten() {
            unsafe { InvalidateRect(h, null(), 1) };
        }
    }

    /// Частота обновления из параметров — в таймер окна; «Приостановлено» просто останавливает его.
    #[allow(deprecated)]
    pub fn apply_speed(&self) {
        let speed = self.data.borrow().cfg.speed;
        self.timer.stop();
        if let Some(ms) = Self::speed_ms(speed) {
            self.data.borrow_mut().tick_ms = ms; // на паузе графики остаются в шаге последней частоты
            self.timer.set_interval(ms);
            self.timer.start();
        }
    }

    /// Период такта для частоты обновления; None — приостановлено.
    pub fn speed_ms(speed: u8) -> Option<u32> {
        match speed {
            0 => Some(500),
            2 => Some(4000),
            3 => None,
            _ => Some(1000),
        }
    }

    /// Keep the 100 ms timer tolerance at each speed, and the existing tray throttle.
    pub(super) fn refresh_floor_ms(speed: u8, hidden: bool) -> Option<u64> {
        Self::speed_ms(speed).map(|ms| if hidden { 4900 } else { u64::from(ms.saturating_sub(100)) })
    }

    pub fn save_settings(&self) {
        let ui = self.ui.borrow();
        let mut d = self.data.borrow_mut();
        d.cfg.view = NAV.iter().position(|n| n.0 == ui.page).unwrap_or(0);
        let (sc, sd) = ui.sort_of(Page::Processes);
        d.cfg.sort = sc;
        d.cfg.desc = sd;
        d.cfg.rules = d.rules.clone();
        let (p, s) = (self.win.position(), self.win.size());
        if p.0 > -10000 && s.0 > 100 {
            d.cfg.pos = p;
            d.cfg.size = s;
        }
        store::save(&d.cfg);
    }

    pub fn show_window(&self) {
        self.refresh_system_theme();
        self.win.set_visible(true);
        if let Some(h) = self.win.handle.hwnd() {
            unsafe {
                ShowWindow(h, SW_RESTORE);
                crate::single::ensure_on_screen(h);
                winrust_common::fg::force(h as _);
            }
        }
        // up to 5 s old from the tray: fresh numbers right away
        self.last_tick.set(Instant::now());
        self.tick();
    }

    /// The first close: keep running in the tray, or quit? `None` = cancelled, the window stays.
    pub fn ask_tray(&self) -> Option<bool> {
        let text = t!(
            "Оставить диспетчер задач работать в трее при закрытии окна?\n\nВ трее он продолжает собирать историю и применять правила. Изменить это можно в настройках или в меню значка в трее.",
            "Keep Task Manager running in the tray when you close the window?\n\nIn the tray it keeps collecting history and applying rules. You can change this later in Settings or in the tray icon's menu.",
            ja: "ウィンドウを閉じたときにタスク マネージャーをトレイで動作させたままにしますか?\n\nトレイでは履歴の収集とルールの適用を続けます。この設定は後で [設定] またはトレイ アイコンのメニューで変更できます。",
            pt: "Manter o Gerenciador de Tarefas em execução na bandeja ao fechar a janela?\n\nNa bandeja ele continua coletando o histórico e aplicando as regras. Você pode mudar isso depois em Configurações ou no menu do ícone da bandeja.",
            zh: "关闭窗口时让任务管理器继续在托盘中运行吗？\n\n在托盘中它会继续收集历史记录并执行规则。以后可以在设置或托盘图标的菜单中更改。", es: "¿Mantener el Administrador de tareas en la bandeja al cerrar la ventana?\n\nEn la bandeja sigue guardando el historial y aplicando las reglas. Puedes cambiarlo después en Configuración o en el menú del icono de la bandeja.", de: "Task-Manager im Infobereich weiterlaufen lassen, wenn Sie das Fenster schließen?\n\nIm Infobereich sammelt er weiter den Verlauf und wendet Regeln an. Sie können das später in den Einstellungen oder im Menü des Symbols im Infobereich ändern.", fr: "Garder le Gestionnaire des tâches actif dans la zone de notification après la fermeture de la fenêtre ?\n\nDans la zone de notification, il continue à collecter l’historique et à appliquer les règles. Vous pourrez modifier ce choix plus tard dans Paramètres ou dans le menu de l’icône de notification.", tr: "Pencereyi kapattığında Görev Yöneticisi tepside çalışmaya devam etsin mi?\n\nTepside geçmiş toplamayı ve kuralları uygulamayı sürdürür. Bunu sonra Ayarlar'dan veya tepsi simgesinin menüsünden değiştirebilirsin.", tw: "關閉視窗時，讓工作管理員繼續在系統匣中執行嗎？\n\n在系統匣中它會持續收集歷程記錄並套用規則。您之後可於「設定」或系統匣圖示的右鍵選單中變更此選項。", uk: "Залишити Диспетчер завдань працювати в треї після закриття вікна?\n\nУ треї він продовжує збирати історію та застосовувати правила. Змінити це можна в параметрах або в меню значка в треї."
        );
        let title = t!("Диспетчер задач", "Task Manager", ja: "タスク マネージャー", pt: "Gerenciador de Tarefas", zh: "任务管理器", es: "Administrador de tareas", de: "Task-Manager", fr: "Gestionnaire des tâches", tr: "Görev Yöneticisi", tw: "工作管理員", uk: "Диспетчер завдань");
        let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let h = self.win.handle.hwnd().unwrap_or(std::ptr::null_mut());
        let to_tray = match unsafe { MessageBoxW(h, w(text).as_ptr(), w(title).as_ptr(), MB_YESNOCANCEL | MB_ICONQUESTION) } {
            IDYES => true,
            IDNO => false,
            _ => return None,
        };
        {
            let mut d = self.data.borrow_mut();
            d.cfg.to_tray = to_tray;
            d.cfg.tray_asked = true;
        }
        Some(to_tray)
    }

    pub fn quit(&self) {
        self.save_settings();
        if let Some(s) = self.data.borrow_mut().etw.take() {
            crate::net::stop(s);
        }
        self.tray.set_visibility(false);
        nwg::stop_thread_dispatch();
    }
}


pub(super) fn follows_changed_theme(mode: u8, dark: bool, system_dark: impl FnOnce() -> bool) -> bool {
    mode == 2 && dark != system_dark()
}

// A process tree or user group can contain different executables. Such a
// selection must not silently create a rule for just its first process.
