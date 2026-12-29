//! Окно приложения: состояние интерфейса, раскладка, события, меню и действия.
use crate::{data::*, draw::*, model::*, startup, store, sys, typeahead, ui::*};
mod actions;
mod input;
use native_windows_gui as nwg;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use winapi::shared::windef::{HMENU, HWND, POINT};
use winapi::shared::minwindef::{LPARAM, LRESULT, WPARAM};
use winapi::um::commctrl::{DefSubclassProc, SetWindowSubclass};
use winapi::um::winuser::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HistMode {
    #[default]
    Timeline,
    Watch,
    Table,
}

impl HistMode {
    pub fn next(self) -> Self {
        match self {
            HistMode::Timeline => HistMode::Watch,
            HistMode::Watch => HistMode::Table,
            HistMode::Table => HistMode::Timeline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HistMode::Timeline => t!("График (5с)", "Timeline (5s)", zh: "5秒曲线", tw: "5秒曲線"),
            HistMode::Watch => t!("Слежение", "Watch", zh: "进程追踪", tw: "處理程序追蹤"),
            HistMode::Table => t!("Таблица (CSV)", "Table (CSV)", zh: "表格 (CSV)", tw: "表格 (CSV)"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    RunTask,
    EndTask,
    Efficiency,
    More,
    SvcStart,
    SvcStop,
    StartEnable,
    StartDisable,
    RuleDelete,
    BoostOn,
    BoostOff,
    ConnFilter,
    ConnClose,
    PickWin,
    Pause,
    HideSys,
    Panel,
    TreeView,
    HistMode,
    HistRange,
    WatchStop,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    None,
    NavToggle,
    Nav(usize),
    Button(Btn),
    Header(usize),
    /// Граница колонки i (между i-1 и i) — тянется мышью.
    ColResize(usize),
    /// Кнопки окна «Запустить новую задачу».
    RunOk,
    RunCancel,
    RunBrowse,
    RunPanel,
    Row(usize),
    Chevron(usize),
    VBar,
    PerfItem(usize),
    Setting(usize),
    DetailTab(crate::inspector::InspectTab),
    DetailCopy,
    DetailWatch,
    DetailPanel,
}

#[derive(Clone)]
pub struct Lay {
    pub client: R,
    pub nav: R,
    pub nav_toggle: R,
    pub nav_items: Vec<R>,
    pub band: R,
    pub title: R,
    pub search: R,
    pub buttons: Vec<(R, Btn, &'static str, char)>,
    pub body: R,
    pub header: R,
    pub rows_area: R,
    pub col_x: Vec<i32>,
    pub vbar: R,
    pub perf_list: R,
    pub perf_items: Vec<R>,
    pub perf_main: R,
    pub perf_content_h: f64,
    pub perf_last_bottom: i32,
    pub setting_cards: Vec<(R, SettingId)>,
    pub detail_panel: R,
    pub detail_tabs: Vec<(R, crate::inspector::InspectTab)>,
    pub detail_copy: R,
    pub detail_watch: R,
    pub hist_graph: R,
    /// Окно «Запустить новую задачу»: панель, поле ввода (настоящий контрол поверх), кнопки.
    pub run_panel: R,
    pub run_label: R,
    pub run_input: R,
    pub run_ok: R,
    pub run_cancel: R,
    pub run_browse: R,
}

pub struct Ui {
    pub page: Page,
    pub nav_open: bool,
    pub th: Theme,
    pub rows: Vec<Row>,
    pub sel: Option<String>,
    pub multi_sel: HashSet<String>,
    /// Row order held while the pointer is over the list or a row is selected (see `keep_order`).
    pub hold: Option<Vec<String>>,
    pub hover_list: bool,
    pub expanded: HashSet<String>,
    pub sorts: HashMap<Page, (usize, bool)>,
    pub search: String,
    pub hit: Hit,
    pub mouse: (i32, i32),
    pub scroll: f64,
    pub drag: Option<(i32, f64)>,
    pub perf_sel: PerfKind,
    pub toast: Option<(String, Instant)>,
    pub tip: Option<(String, (i32, i32))>,
    pub lay: Option<Lay>,
    pub last_click: Option<(Instant, String)>,
    /// Перетаскивание границы колонки: (граница i, x нажатия, ширина колонки i-1 в начале).
    pub col_drag: Option<(usize, i32, f64)>,
    /// Открыто ли окно «Запустить новую задачу» (текст живёт в настоящем поле ввода).
    pub run: bool,
    pub conn_filter: ConnFilter,
    pub picking_window: bool,
    pub paused: bool,
    pub inspect_tab: crate::inspector::InspectTab,
    pub inspect_cache: Option<crate::inspector::ProcDeep>,
    pub detail_scroll: f64,
    pub hist_mode: HistMode,
    pub hist_range: crate::history::HistRange,
    pub hist_hover: Option<i32>,
}

impl Ui {
    pub fn sort_of(&self, p: Page) -> (usize, bool) {
        self.sorts.get(&p).copied().unwrap_or_else(|| default_sort(p))
    }
    pub fn page_has_search(&self) -> bool {
        matches!(self.page, Page::Processes | Page::Users | Page::Details | Page::Services | Page::Startup | Page::Rules | Page::Connections)
            || (self.page == Page::History && self.hist_mode == HistMode::Table)
    }
    pub fn has_table(&self) -> bool {
        self.page_has_search() || self.page == Page::Boost
    }
    pub fn is_selected(&self, key: &str) -> bool {
        self.multi_sel.contains(key) || self.sel.as_deref() == Some(key)
    }
    pub fn selected_rows(&self) -> Vec<Row> {
        self.rows.iter().filter(|r| self.is_selected(&r.key)).cloned().collect()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    RunTask,
    EndTask,
    EndTree,
    Efficiency,
    TrimMemory,
    Suspend(bool),
    Prio(u32),
    Affinity(bool),
    OpenDir,
    CopyCmd,
    RuleLower,
    RuleNotify,
    RulePersistPrio(u32),
    RulePersistEco,
    RulePersistHalf,
    RuleDelete,
    SvcStart,
    SvcStop,
    StartEnable,
    StartDisable,
    BoostOn,
    BoostOff,
    Export,
    SetTheme(u8),
    ToggleTray,
    ToggleAutostart,
    ToggleEtw,
    ToggleGpuTemp,
    ShowWindow,
    RelaunchAdmin,
    Exit,
    Toggle,
    Go(Page),
    CheckFileLock,
    ConnFilter,
    ConnClose,
    GoToProc,
    CopyConn,
    PickWin,
    Win(sys::WinOp),
    TogglePause,
    ToggleHideSys,
    TogglePanel,
    ToggleTree,
    GoToParent,
    InspectProc,
    CopyInspect,
    HistMode,
    HistRange,
    WatchProc,
    WatchStop,
    IoPrio(u32),
    DumpProc,
    FileProps,
    SvcRestart,
    SvcStartType(sys::SvcStartType),
    /// Страница «Производительность», ЦП: вид графика (0 общий, 1 логические процессоры, 2 узлы NUMA).
    CpuGraph(u8),
    ToggleKernelTimes,
    ToggleSummary,
    RefreshNow,
    SetSpeed(u8),
    CopyPerf,
}

/// `Ui::last_click` key of a click on the Performance graph (double-click there toggles the graph summary view).
const PERF_GRAPH: &str = "\0perf-graph";

pub enum MI {
    Item(&'static str, Act),
    Check(&'static str, Act, bool),
    /// Переключатель из набора: помечается точкой, а не галочкой («Изменить график на»).
    Radio(&'static str, Act, bool),
    /// Недоступный (серый) пункт, как «Узлы NUMA».
    Dim(&'static str),
    Sep,
    Sub(&'static str, Vec<MI>),
}

pub struct App {
    pub win: nwg::Window,
    pub search: nwg::TextInput,
    /// Поле ввода окна «Запустить новую задачу»: настоящий контрол, виден только пока окно открыто.
    pub run_input: nwg::TextInput,
    #[allow(dead_code, deprecated)] // owned only to stay alive: dropping it stops the 1 s refresh
    pub timer: nwg::Timer,
    pub tray: nwg::TrayNotification,
    #[allow(dead_code)] // the tray and the window keep using these handles: they must outlive them
    pub tray_icon: nwg::Icon,
    #[allow(dead_code)]
    pub icon_big: nwg::Icon,
    pub data: RefCell<Data>,
    pub ui: RefCell<Ui>,
    pub fonts: Fonts,
    pub scale: f64,
    pub edit_brush: Cell<isize>,
    pub search_rect: Cell<R>,
    pub run_rect: Cell<R>,
    pub last_tick: Cell<Instant>,
}

fn layout_log_path() -> Option<&'static std::ffi::OsString> {
    static P: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    // only for autotests, and never elevated: the variable names a file to overwrite
    P.get_or_init(|| std::env::var_os("RTASKMGR_LAYOUT_LOG").filter(|_| !sys::is_admin())).as_ref()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Ширина колонки: заданная перетаскиванием границы или по умолчанию (0 — «всё оставшееся место»).
pub fn col_width(cfg: &store::Settings, page: Page, i: usize, default: f64) -> f64 {
    if default == 0.0 {
        return 0.0; // гибкая колонка всегда занимает остаток — её ширину не запоминаем
    }
    cfg.colw.get(&(page as usize)).and_then(|v| v.get(i)).copied().filter(|w| *w > 0.0).map_or(default, |w| w.clamp(COL_MIN, COL_MAX))
}

fn page_buttons(ui: &Ui) -> Vec<(Btn, &'static str, char)> {
    let pause_glyph = if ui.paused { '\u{E768}' } else { '\u{E769}' };
    match ui.page {
        Page::Processes => vec![(Btn::RunTask, t!("Запустить новую задачу", "Run new task", ja: "新しいタスクの実行", pt: "Executar nova tarefa", zh: "运行新任务", es: "Ejecutar nueva tarea", de: "Neuen Task ausführen", fr: "Exécuter une nouvelle tâche", tr: "Yeni görev çalıştır", tw: "執行新工作"), '\u{E710}'), (Btn::EndTask, t!("Снять задачу", "End task", ja: "タスクの終了", pt: "Finalizar tarefa", zh: "结束任务", es: "Finalizar tarea", de: "Task beenden", fr: "Terminer la tâche", tr: "Görevi sonlandır", tw: "結束工作"), '\u{E711}'), (Btn::Efficiency, t!("Режим эффективности", "Efficiency mode", ja: "効率モード", pt: "Modo de eficiência", zh: "能效模式", es: "Modo de eficiencia", de: "Effizienzmodus", fr: "Mode d’efficacité", tr: "Verimlilik modu", tw: "效率模式"), '\u{E945}'), (Btn::PickWin, "", '\u{E81D}'), (Btn::Pause, "", pause_glyph), (Btn::HideSys, "", '\u{E71C}'), (Btn::TreeView, "", '\u{E8FD}'), (Btn::Panel, "", '\u{E8A0}'), (Btn::More, "", '\u{E712}')],
        Page::Users => vec![(Btn::EndTask, t!("Снять задачу", "End task", ja: "タスクの終了", pt: "Finalizar tarefa", zh: "结束任务", es: "Finalizar tarea", de: "Task beenden", fr: "Terminer la tâche", tr: "Görevi sonlandır", tw: "結束工作"), '\u{E711}'), (Btn::More, "", '\u{E712}')],
        Page::Details => vec![(Btn::RunTask, t!("Запустить новую задачу", "Run new task", ja: "新しいタスクの実行", pt: "Executar nova tarefa", zh: "运行新任务", es: "Ejecutar nueva tarea", de: "Neuen Task ausführen", fr: "Exécuter une nouvelle tâche", tr: "Yeni görev çalıştır", tw: "執行新工作"), '\u{E710}'), (Btn::EndTask, t!("Снять задачу", "End task", ja: "タスクの終了", pt: "Finalizar tarefa", zh: "结束任务", es: "Finalizar tarea", de: "Task beenden", fr: "Terminer la tâche", tr: "Görevi sonlandır", tw: "結束工作"), '\u{E711}'), (Btn::PickWin, "", '\u{E81D}'), (Btn::Pause, "", pause_glyph), (Btn::HideSys, "", '\u{E71C}'), (Btn::Panel, "", '\u{E8A0}'), (Btn::More, "", '\u{E712}')],
        Page::Services => vec![(Btn::SvcStart, t!("Запустить", "Start", ja: "開始", pt: "Iniciar", zh: "启动", es: "Iniciar", de: "Starten", fr: "Démarrer", tr: "Başlat", tw: "啟動"), '\u{E768}'), (Btn::SvcStop, t!("Остановить", "Stop", ja: "停止", pt: "Parar", zh: "停止", es: "Detener", de: "Beenden", fr: "Arrêter", tr: "Durdur", tw: "停止"), '\u{E71A}'), (Btn::More, "", '\u{E712}')],
        Page::Startup => vec![(Btn::StartEnable, t!("Включить", "Enable", ja: "有効にする", pt: "Ativar", zh: "启用", es: "Habilitar", de: "Aktivieren", fr: "Activer", tr: "Etkinleştir", tw: "啟用"), '\u{E73E}'), (Btn::StartDisable, t!("Отключить", "Disable", ja: "無効にする", pt: "Desativar", zh: "禁用", es: "Deshabilitar", de: "Deaktivieren", fr: "Désactiver", tr: "Devre dışı bırak", tw: "停用"), '\u{E711}'), (Btn::More, "", '\u{E712}')],
        Page::Rules => vec![(Btn::RuleDelete, t!("Удалить правило", "Delete rule", ja: "ルールを削除", pt: "Excluir regra", zh: "删除规则", es: "Eliminar regla", de: "Regel löschen", fr: "Supprimer la règle", tr: "Kuralı sil", tw: "刪除規則"), '\u{E74D}'), (Btn::More, "", '\u{E712}')],
        Page::History => {
            let mut v = vec![(Btn::HistMode, ui.hist_mode.label(), '\u{E9D2}')];
            if ui.hist_mode == HistMode::Timeline {
                v.push((Btn::HistRange, ui.hist_range.label(), '\u{E823}'));
            }
            v.push((Btn::WatchStop, t!("Остановить", "Stop watch", zh: "停止追踪", tw: "停止追蹤"), '\u{E71A}'));
            v.push((Btn::More, "", '\u{E712}'));
            v
        }
        Page::Boost => vec![(Btn::BoostOn, t!("Включить", "Enable", ja: "有効にする", pt: "Ativar", zh: "启用", es: "Habilitar", de: "Aktivieren", fr: "Activer", tr: "Etkinleştir", tw: "啟用"), '\u{E73E}'), (Btn::BoostOff, t!("Выключить", "Disable", ja: "無効にする", pt: "Desativar", zh: "禁用", es: "Deshabilitar", de: "Deaktivieren", fr: "Désactiver", tr: "Devre dışı bırak", tw: "停用"), '\u{E711}')],
        Page::Connections => vec![(Btn::ConnFilter, ui.conn_filter.label(), '\u{E71C}'), (Btn::ConnClose, t!("Разорвать", "Disconnect", ja: "切断", pt: "Desconectar", zh: "断开连接", tw: "中斷連線"), '\u{E711}'), (Btn::Pause, "", pause_glyph), (Btn::HideSys, "", '\u{E71C}'), (Btn::More, "", '\u{E712}')],
        _ => vec![],
    }
}

impl App {
    // ================= раскладка =================
    pub fn compute_layout(&self, g: &G, ui: &Ui, d: &Data, w: i32, h: i32) -> Lay {
        let s = g.s;
        let px = |v: f64| (v * s).round() as i32;
        let nav_w = px(if ui.nav_open { NAV_W_OPEN } else { NAV_W });
        let nav = R::new(0, 0, nav_w, h);
        let nav_toggle = R::new(0, px(6.0), px(NAV_W), px(6.0 + 44.0));
        let nav_items: Vec<R> = (0..NAV.len()).map(|i| R::new(0, px(56.0 + i as f64 * 44.0), nav_w, px(56.0 + i as f64 * 44.0 + 44.0))).collect();
        let band = R::new(nav_w, 0, w, px(BAND_H));
        let title = R::new(band.l + px(20.0), 0, band.l + px(320.0), band.b);
        // кнопки справа налево
        let mut buttons = vec![];
        let mut right = band.r - px(12.0);
        for (btn, label, glyph) in page_buttons(ui).into_iter().rev() {
            let bw = if label.is_empty() { px(36.0) } else { g.text_w(label, Font::Ui) + px(48.0) };
            let r = R::new(right - bw, px(10.0), right, px(10.0 + 32.0));
            buttons.push((r, btn, label, glyph));
            right -= bw + px(4.0);
        }
        buttons.reverse();
        let btn_left = buttons.first().map_or(band.r, |b| b.0.l);
        let sw = px(440.0).min((btn_left - title.l - px(220.0)).max(px(160.0)));
        let sx = (band.l + btn_left) / 2 - sw / 2 + px(60.0);
        let search = R::new(sx.max(title.l + px(190.0)), px(10.0), (sx.max(title.l + px(190.0))) + sw, px(10.0 + 32.0));
        let body = R::new(nav_w, band.b, w, h);
        let mut lay = Lay {
            client: R::new(0, 0, w, h),
            nav,
            nav_toggle,
            nav_items,
            band,
            title,
            search,
            buttons,
            body,
            header: R::new(0, 0, 0, 0),
            rows_area: R::new(0, 0, 0, 0),
            col_x: vec![],
            vbar: R::new(0, 0, 0, 0),
            perf_list: R::new(0, 0, 0, 0),
            perf_items: vec![],
            perf_main: R::new(0, 0, 0, 0),
            perf_content_h: 0.0,
            perf_last_bottom: 0,
            setting_cards: vec![],
            detail_panel: R::new(0, 0, 0, 0),
            detail_tabs: vec![],
            detail_copy: R::new(0, 0, 0, 0),
            detail_watch: R::new(0, 0, 0, 0),
            hist_graph: R::new(0, 0, 0, 0),
            run_panel: R::new(0, 0, 0, 0),
            run_label: R::new(0, 0, 0, 0),
            run_input: R::new(0, 0, 0, 0),
            run_ok: R::new(0, 0, 0, 0),
            run_cancel: R::new(0, 0, 0, 0),
            run_browse: R::new(0, 0, 0, 0),
        };
        let show_panel = d.cfg.details_panel && matches!(ui.page, Page::Processes | Page::Details) && body.w() >= px(900.0);
        let panel_w = px(if body.w() >= px(960.0) { 340.0 } else { 310.0 });
        let table_r = if show_panel { body.r - panel_w } else { body.r };
        if ui.has_table() {
            let cols = columns(ui.page);
            let hh = px(if ui.page == Page::Processes { 56.0 } else { 36.0 });
            lay.header = R::new(body.l, body.t, table_r, body.t + hh);
            lay.rows_area = R::new(body.l, body.t + hh, table_r, body.b);
            let fixed: f64 = (0..cols.len()).map(|i| col_width(&d.cfg, ui.page, i, cols[i].w)).sum();
            let rest = ((table_r - body.l) as f64 - fixed * s).max(px(140.0) as f64);
            let mut x = body.l;
            lay.col_x.push(x);
            for (i, c) in cols.iter().enumerate() {
                let w = col_width(&d.cfg, ui.page, i, c.w);
                x += if c.w == 0.0 { rest as i32 } else { px(w) };
                lay.col_x.push(x);
            }
            lay.vbar = lay.rows_area;
        }
        if show_panel {
            let p = R::new(table_r, body.t, body.r, body.b);
            lay.detail_panel = p;
            let pad = px(12.0);
            lay.detail_copy = R::new(p.r - pad - px(58.0), p.t + px(10.0), p.r - pad, p.t + px(34.0));
            lay.detail_watch = R::new(lay.detail_copy.l - px(6.0) - px(64.0), p.t + px(10.0), lay.detail_copy.l - px(6.0), p.t + px(34.0));
            let tab_y = p.t + px(54.0);
            let tab_h = px(28.0);
            let tabs_w = (p.w() - pad * 2).max(40);
            let tw = tabs_w / crate::inspector::InspectTab::ALL.len() as i32;
            lay.detail_tabs = crate::inspector::InspectTab::ALL
                .iter()
                .enumerate()
                .map(|(i, &tab)| {
                    let l = p.l + pad + i as i32 * tw;
                    let r = if i + 1 == crate::inspector::InspectTab::ALL.len() { p.r - pad } else { l + tw };
                    (R::new(l, tab_y, r, tab_y + tab_h), tab)
                })
                .collect();
        }
        match ui.page {
            Page::Performance => {
                // «Сводка графиков»: список ресурсов убран, график занимает всю страницу
                if d.cfg.summary {
                    lay.perf_list = R::new(body.l, body.t, body.l, body.b);
                    lay.perf_main = R::new(body.l + px(16.0), body.t + px(8.0), body.r - px(16.0), body.b - px(8.0));
                } else {
                    let list_w = px(268.0).min((body.w() / 3).max(px(200.0)));
                    lay.perf_list = R::new(body.l, body.t, body.l + list_w, body.b);
                    let n = perf_kinds(d).len().max(1) as i32;
                    let item_h = px(76.0).min((body.h() - px(16.0)) / n); // при множестве устройств пункты сжимаются
                    lay.perf_items = (0..n).map(|i| R::new(lay.perf_list.l + px(6.0), body.t + px(8.0) + i * item_h, lay.perf_list.r - px(6.0), body.t + px(8.0) + (i + 1) * item_h)).collect();
                    lay.perf_main = R::new(lay.perf_list.r + px(24.0), body.t + px(16.0), body.r - px(24.0), body.b - px(12.0));
                    lay.vbar = R::new(lay.perf_list.r + px(1.0), lay.perf_main.t, body.r, lay.perf_main.b);
                    let pl = perf_layout(lay.perf_main, s, perf_metrics(d, ui.perf_sel));
                    lay.perf_content_h = pl.content_h as f64;
                    lay.perf_last_bottom = pl.last_bottom;
                }
            }
            Page::Settings => {
                let ids = [SettingId::Theme, SettingId::Tray, SettingId::Autostart, SettingId::Etw, SettingId::GpuTemp];
                let cw = (body.w() - px(48.0)).min(px(900.0));
                lay.setting_cards = ids.iter().enumerate().map(|(i, id)| (R::new(body.l + px(24.0), body.t + px(16.0) + i as i32 * px(76.0), body.l + px(24.0) + cw, body.t + px(16.0) + i as i32 * px(76.0) + px(66.0)), *id)).collect();
            }
            Page::History if ui.hist_mode != HistMode::Table => {
                lay.hist_graph = R::new(body.l + px(24.0), body.t + px(16.0), body.r - px(24.0), body.b - px(16.0));
            }
            _ => {}
        }
        // окно «Запустить новую задачу» — по центру рабочей области
        if ui.run {
            let w = px(560.0).min(body.w() - px(40.0));
            let h = px(196.0);
            let x = body.l + (body.w() - w) / 2;
            let y = body.t + ((body.h() - h) / 2 - px(56.0)).max(px(16.0));
            lay.run_panel = R::new(x, y, x + w, y + h);
            lay.run_label = R::new(x + px(24.0), y + px(56.0), x + px(24.0) + px(58.0), y + px(56.0) + px(30.0));
            lay.run_input = R::new(x + px(24.0) + px(66.0), y + px(56.0), x + w - px(24.0), y + px(56.0) + px(30.0));
            // кнопки справа налево: «Обзор…», «Отмена», «ОК» (как в «Выполнить»)
            let bw = px(96.0);
            let (bt, bb) = (y + h - px(26.0) - px(30.0), y + h - px(26.0));
            lay.run_browse = R::new(x + w - px(24.0) - bw, bt, x + w - px(24.0), bb);
            lay.run_cancel = R::new(lay.run_browse.l - px(12.0) - bw, bt, lay.run_browse.l - px(12.0), bb);
            lay.run_ok = R::new(lay.run_cancel.l - px(12.0) - bw, bt, lay.run_cancel.l - px(12.0), bb);
        }
        lay
    }

    fn scroll_area_h(&self, ui: &Ui, lay: &Lay) -> f64 {
        match ui.page {
            Page::Performance => lay.perf_main.h() as f64,
            _ if ui.has_table() => lay.rows_area.h() as f64,
            _ => lay.body.h() as f64,
        }
    }

    fn content_height(&self, g: &G, ui: &Ui, lay: &Lay, d: &Data) -> f64 {
        match ui.page {
            Page::Performance => lay.perf_content_h,
            Page::Insights => {
                let w = (lay.body.w() - g.px(48.0)).min(g.px(900.0));
                d.hints().iter().map(|h| (g.wrap_h(h, Font::Ui, w - g.px(32.0)) + g.px(34.0)) as f64).sum::<f64>() + g.px(32.0) as f64
            }
            _ => ui.rows.len() as f64 * g.px(ROW_H) as f64,
        }
    }

    // ================= рисование =================
    pub fn paint(&self, hwnd: HWND) {
        let (Ok(d), Ok(mut ui)) = (self.data.try_borrow(), self.ui.try_borrow_mut()) else {
            unsafe { InvalidateRect(hwnd, null(), 0) };
            return;
        };
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = (rc.right, rc.bottom);
            if w > 0 && h > 0 {
                let mem = winapi::um::wingdi::CreateCompatibleDC(hdc);
                let bmp = winapi::um::wingdi::CreateCompatibleBitmap(hdc, w, h);
                let old = winapi::um::wingdi::SelectObject(mem, bmp as *mut _);
                let g = G { dc: mem, s: self.scale, th: ui.th, fonts: &self.fonts };
                let lay = self.compute_layout(&g, &ui, &d, w, h);
                // прокрутка не должна выходить за содержимое
                let area_h = self.scroll_area_h(&ui, &lay);
                let max_scroll = (self.content_height(&g, &ui, &lay, &d) - area_h).max(0.0);
                ui.scroll = ui.scroll.clamp(0.0, max_scroll);
                g.fill(lay.client, ui.th.bg);
                match ui.page {
                    Page::Performance => self.draw_performance(&g, &ui, &d, &lay),
                    Page::Insights => self.draw_insights(&g, &ui, &d, &lay),
                    Page::Settings => self.draw_settings(&g, &ui, &d, &lay),
                    Page::History if ui.hist_mode != HistMode::Table => self.draw_history(&g, &ui, &d, &lay),
                    _ => {
                        self.draw_table(&g, &ui, &d, &lay);
                        if lay.detail_panel.w() > 0 {
                            self.draw_detail_panel(&g, &ui, &d, &lay);
                        }
                    }
                }
                self.draw_band(&g, &ui, &d, &lay);
                self.draw_nav(&g, &ui, &lay);
                self.draw_overlay(&g, &ui, lay.client);
                self.draw_run_dialog(&g, &ui, &lay);
                winapi::um::wingdi::BitBlt(hdc, 0, 0, w, h, mem, 0, 0, winapi::um::wingdi::SRCCOPY);
                winapi::um::wingdi::SelectObject(mem, old);
                winapi::um::wingdi::DeleteObject(bmp as *mut _);
                winapi::um::wingdi::DeleteDC(mem);
                if let Some(path) = layout_log_path() {
                    // только для автотестов: где лежат кнопки, шапка и первая строка (физические пиксели клиентской области)
                    let mut t = format!("scale={}\nrow0={:?}\nheader={:?}\n", self.scale, (lay.rows_area.l, lay.rows_area.t, lay.rows_area.r, lay.rows_area.b), (lay.header.l, lay.header.t, lay.header.r, lay.header.b));
                    for (r, b, _, _) in &lay.buttons {
                        t += &format!("{:?}={},{},{},{}\n", b, r.l, r.t, r.r, r.b);
                    }
                    for (i, r) in lay.nav_items.iter().enumerate() {
                        t += &format!("nav{i}={},{},{},{}\n", r.l, r.t, r.r, r.b);
                    }
                    t += &format!("toggle={},{},{},{}\ncols={:?}\n", lay.nav_toggle.l, lay.nav_toggle.t, lay.nav_toggle.r, lay.nav_toggle.b, lay.col_x);
                    t += &format!("run={},{},{},{}\nrunok={},{},{},{}\n", lay.run_panel.l, lay.run_panel.t, lay.run_panel.r, lay.run_panel.b, lay.run_ok.l, lay.run_ok.t, lay.run_ok.r, lay.run_ok.b);
                    if ui.page == Page::Performance {
                        t += &format!(
                            "perf_main={},{},{},{}\nperf_vbar={},{},{},{}\nperf_content_h={:.0}\nperf_scroll={:.0}\nperf_max_scroll={:.0}\nperf_last_bottom={}\n",
                            lay.perf_main.l, lay.perf_main.t, lay.perf_main.r, lay.perf_main.b,
                            lay.vbar.l, lay.vbar.t, lay.vbar.r, lay.vbar.b,
                            lay.perf_content_h, ui.scroll, max_scroll, lay.perf_last_bottom
                        );
                    }
                    let _ = std::fs::write(path, t);
                }
                // the sidebar as UIA regions (screen px): Narrator reads and invokes each page like a button
                let mut org = POINT { x: 0, y: 0 };
                if ClientToScreen(hwnd, &mut org) != 0 {
                    let regions = lay
                        .nav_items
                        .iter()
                        .enumerate()
                        .map(|(i, r)| winrust_common::uia::Region {
                            id: i as i32,
                            name: NAV[i].2.to_string(),
                            rect: ((org.x + r.l) as f64, (org.y + r.t) as f64, r.w() as f64, r.h() as f64),
                        })
                        .collect();
                    winrust_common::uia::set_regions(hwnd as *mut std::ffi::c_void, regions);
                }
                ui.lay = Some(lay);
            }
            EndPaint(hwnd, &ps);
        }
        drop(ui);
        self.place_search();
        self.place_run_input();
    }

    /// Ставит поле поиска в шапку (оно настоящее, а рамка вокруг нарисована).
    pub fn place_search(&self) {
        let ui = self.ui.borrow();
        let Some(lay) = &ui.lay else { return };
        let show = ui.page_has_search() && !ui.run; // окно «Запустить новую задачу» убирает поиск
        let s = self.scale;
        let r = lay.search;
        if self.search_rect.get() != r || self.search.visible() != show {
            self.search_rect.set(r);
            let lg = |v: i32| (v as f64 / s).round() as i32;
            self.search.set_position(lg(r.l) + 10, lg(r.t) + 7);
            self.search.set_size((lg(r.w()) - 44).max(40) as u32, 20);
            self.search.set_visible(show);
        }
    }

    pub fn invalidate(&self) {
        if let Some(h) = self.win.handle.hwnd() {
            unsafe { InvalidateRect(h, null(), 0) };
        }
    }

    // ================= окно «Запустить новую задачу» =================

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
    fn browse_file(&self) {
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
            self.toast(&tf!("Не удалось запустить: {cmd}", "Could not start: {cmd}", ja: "起動できませんでした: {cmd}", pt: "Não foi possível iniciar: {cmd}", zh: "无法启动：{cmd}", tw: "無法啟動：{cmd}"));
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
    fn hit_test(&self, ui: &Ui, x: i32, y: i32) -> Hit {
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
                if lay.detail_panel.w() > 0 && lay.detail_panel.contains(x, y) {
                    if lay.detail_copy.contains(x, y) {
                        return Hit::DetailCopy;
                    }
                    if lay.detail_watch.contains(x, y) && !ui.selected_rows().is_empty() {
                        return Hit::DetailWatch;
                    }
                    if let Some(&(_, tab)) = lay.detail_tabs.iter().find(|(r, _)| r.contains(x, y)) {
                        return Hit::DetailTab(tab);
                    }
                    return Hit::DetailPanel;
                }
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
            ui.multi_sel.clear();
            ui.search.clear();
            ui.rows.clear();
            ui.hold = None;
            ui.tip = None;
            ui.detail_scroll = 0.0;
            ui.inspect_cache = None;
            ui.hist_hover = None;
        }
        self.search.set_text("");
        {
            let mut d = self.data.borrow_mut();
            match p {
                Page::Startup => d.load_startup(),
                Page::History => d.load_history(),
                Page::Connections => d.load_connections(),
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
            let ctx = BuildCtx { page: ui.page, search: &ui.search, expanded: &ui.expanded, sort: ui.sort_of(ui.page), hide_system: d.cfg.hide_system, tree_view: d.cfg.tree_view, conn_filter: ui.conn_filter };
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
        ui.multi_sel.retain(|k| rows.iter().any(|r| &r.key == k));
        if let Some(k) = ui.sel.clone()
            && !rows.iter().any(|r| r.key == k) {
                ui.sel = ui.multi_sel.iter().next().cloned();
            }
        ui.rows = rows;
    }

    fn toggle_expand(&self, key: &str) {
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
    fn hidden(&self) -> bool {
        self.win.handle.hwnd().is_none_or(|h| unsafe { IsWindowVisible(h) == 0 || IsIconic(h) != 0 })
    }

    pub fn on_timer(&self) {
        // the window icon follows the style and the variant (a no-op while they are unchanged)
        if let Some(h) = self.win.handle.hwnd() {
            winrust_common::icons::apply(h as _, 1);
        }
        // Elevated windows can miss appearance broadcasts from unelevated settings apps.
        self.refresh_system_theme();
        let every = if self.hidden() { 4900 } else { 900 };
        if self.last_tick.get().elapsed() >= Duration::from_millis(every) {
            self.last_tick.set(Instant::now());
            self.tick();
        }
    }

    pub fn tick(&self) {
        let vis = !self.hidden();
        {
            let ui = self.ui.borrow();
            let mut d = self.data.borrow_mut();
            d.visible = vis;
            d.want_gpu_temp = vis && ui.page == Page::Performance && matches!(ui.perf_sel, PerfKind::Gpu(_));
            d.want_conns = vis && ui.page == Page::Connections;
            d.want_gpu = vis && matches!(ui.page, Page::Processes | Page::Details);
        }
        let mut notes = self.data.borrow_mut().refresh();
        notes.extend(crate::boost::take_done()); // фоновые действия страницы «Ускорение»
        notes.extend(sys::take_async_notes());
        if !notes.is_empty() {
            let msg = notes.join("; ");
            self.toast(&msg);
            self.tray.show(&msg, Some(t!("Диспетчер задач", "Task Manager", ja: "タスク マネージャー", pt: "Gerenciador de Tarefas", zh: "任务管理器", es: "Administrador de tareas", de: "Task-Manager", fr: "Gestionnaire des tâches", tr: "Görev Yöneticisi", tw: "工作管理員")), None, None);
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
        if !self.ui.borrow().paused {
            self.rebuild();
        }
        {
            let mut ui = self.ui.borrow_mut();
            if ui.toast.as_ref().is_some_and(|t| t.1.elapsed() > Duration::from_secs(4)) {
                ui.toast = None;
            }
        }
        self.invalidate();
    }

    pub fn on_drop_files(&self, paths: Vec<std::path::PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let Ok(exe) = std::env::current_exe() else { return };
        if let Err(e) = winrust_common::locksmith::spawn_unlock(&exe, &paths) {
            self.toast(&tf!("Не удалось открыть окно разблокировки: {e}", "Failed to open File Locksmith: {e}", zh: "无法打开文件占用检查：{e}", tw: "無法開啟檔案佔用檢查：{e}"));
        }
    }

    fn finish_window_pick(&self, sx: i32, sy: i32) {
        self.ui.borrow_mut().picking_window = false;
        unsafe { ReleaseCapture() };
        if let Some((pid, _)) = sys::pid_at_screen_point(sx, sy) {
            self.jump_to_pid(pid);
        } else {
            self.invalidate();
        }
    }

    fn cancel_window_pick(&self) {
        self.ui.borrow_mut().picking_window = false;
        unsafe { ReleaseCapture() };
        self.toast(t!("Выбор окна отменён", "Window pick cancelled", zh: "已取消窗口拾取", tw: "已取消視窗拾取"));
        self.invalidate();
    }

    pub fn jump_to_pid(&self, pid: u32) {
        let target_page = {
            let page = self.ui.borrow().page;
            if matches!(page, Page::Processes | Page::Details) { page } else { Page::Details }
        };
        if self.ui.borrow().page != target_page {
            self.go_page(target_page);
        } else {
            self.ui.borrow_mut().search.clear();
            self.search.set_text("");
            self.rebuild();
        }
        // If hide_system hid the target process, reveal it so the jump always lands on the process.
        if self.data.borrow().cfg.hide_system && !self.ui.borrow().rows.iter().any(|r| r.pids.contains(&pid)) {
            self.data.borrow_mut().cfg.hide_system = false;
            self.save_settings();
            self.rebuild();
        }
        // For Processes view, reveal `pid`: in tree view remove ancestor collapse keys; in group view expand its group.
        if target_page == Page::Processes {
            let tree = self.data.borrow().cfg.tree_view;
            if tree {
                let ancestors: Vec<String> = {
                    let d = self.data.borrow();
                    let by_pid: HashMap<u32, u32> = d.procs.iter().map(|p| (p.pid, p.ppid)).collect();
                    let mut keys = Vec::new();
                    let mut cur = Some(pid);
                    for _ in 0..32 {
                        let Some(id) = cur else { break };
                        keys.push(format!("t:{id}"));
                        cur = by_pid.get(&id).copied().filter(|&pp| pp > 0 && pp != id);
                    }
                    keys
                };
                let changed = {
                    let mut ui = self.ui.borrow_mut();
                    let before = ui.expanded.len();
                    for k in ancestors {
                        ui.expanded.remove(&k);
                    }
                    ui.expanded.len() != before
                };
                if changed {
                    self.rebuild();
                }
            } else {
                let group_to_expand = {
                    let d = self.data.borrow();
                    d.procs.iter().find(|p| p.pid == pid).map(|p| group_key(&p.name))
                };
                if let Some(gk) = group_to_expand {
                    let ui = self.ui.borrow();
                    let already_visible = ui.rows.iter().any(|r| r.pids == [pid]);
                    drop(ui);
                    if !already_visible {
                        self.ui.borrow_mut().expanded.insert(gk);
                        self.rebuild();
                    }
                }
            }
        }
        let mut ui = self.ui.borrow_mut();
        let idx = ui.rows.iter().position(|r| r.pids == [pid]).or_else(|| ui.rows.iter().position(|r| r.pids.contains(&pid)));
        if let Some(i) = idx {
            let key = ui.rows[i].key.clone();
            ui.multi_sel.clear();
            ui.multi_sel.insert(key.clone());
            ui.sel = Some(key);
            ui.detail_scroll = 0.0;
            if let Some(lay) = ui.lay.clone() {
                let rh = (ROW_H * self.scale).round();
                let (top, bot) = (i as f64 * rh, (i as f64 + 1.0) * rh);
                if top < ui.scroll {
                    ui.scroll = top;
                } else if bot > ui.scroll + lay.rows_area.h() as f64 {
                    ui.scroll = bot - lay.rows_area.h() as f64;
                }
            }
        }
        drop(ui);
        self.ensure_inspect_cache();
        self.invalidate();
    }

    pub fn selected_single_pid(&self) -> Option<u32> {
        let ui = self.ui.borrow();
        let rows = ui.selected_rows();
        if rows.len() == 1 && rows[0].pids.len() == 1 {
            Some(rows[0].pids[0])
        } else {
            None
        }
    }

    pub fn ensure_inspect_cache(&self) {
        let tab = self.ui.borrow().inspect_tab;
        if tab == crate::inspector::InspectTab::Overview {
            return;
        }
        let Some(pid) = self.selected_single_pid() else { return };
        let (birth, exe) = {
            let d = self.data.borrow();
            d.procs
                .iter()
                .find(|p| p.pid == pid)
                .map_or((0, None), |p| (p.birth_ticks, p.exe.clone()))
        };
        let have = self.ui.borrow().inspect_cache.as_ref().is_some_and(|c| c.pid == pid && c.birth == birth);
        let mut deep = if have {
            self.ui.borrow_mut().inspect_cache.take().unwrap()
        } else {
            crate::inspector::inspect_process_with_exe(pid, birth, exe.as_deref())
        };
        if tab == crate::inspector::InspectTab::Files && !deep.open_files_loaded {
            crate::inspector::load_open_files(&mut deep);
        }
        if tab == crate::inspector::InspectTab::Handles && !deep.handles_loaded {
            crate::inspector::load_handle_types(&mut deep);
        }
        if tab == crate::inspector::InspectTab::Modules {
            // background thread: the marks appear one by one as WinVerifyTrust answers
            crate::inspector::start_module_sigs(&deep);
        }
        self.ui.borrow_mut().inspect_cache = Some(deep);
    }

    pub fn build_inspect_report(&self) -> String {
        let ui = self.ui.borrow();
        let d = self.data.borrow();
        let rows = ui.selected_rows();
        if rows.is_empty() {
            let total_handles: u64 = d.procs.iter().map(|p| p.handles as u64).sum();
            let total_threads: u64 = d.procs.iter().map(|p| p.threads as u64).sum();
            let pairs = vec![
                ("CPU", format!("{:.1}%", d.cpu_total)),
                ("Memory", format!("{:.1}%", d.mem_pct)),
                ("Processes", d.procs.len().to_string()),
                ("Handles", total_handles.to_string()),
                ("Threads", total_threads.to_string()),
                ("Leak alerts", d.leaks.alerts().len().to_string()),
            ];
            return crate::inspector::format_report("System Overview", 0, &pairs, None);
        }
        if rows.len() > 1 {
            let mut pids: Vec<u32> = rows.iter().flat_map(|r| r.pids.iter().copied()).filter(|&p| p > 0).collect();
            pids.sort_unstable();
            pids.dedup();
            let matched: Vec<&Proc> = d.procs.iter().filter(|p| pids.contains(&p.pid)).collect();
            let cpu: f32 = matched.iter().map(|p| p.cpu).sum();
            let mem: u64 = matched.iter().map(|p| p.mem).sum();
            let handles: u32 = matched.iter().map(|p| p.handles).sum();
            let threads: u32 = matched.iter().map(|p| p.threads).sum();
            let pairs = vec![
                ("Selected rows", rows.len().to_string()),
                ("Processes", matched.len().to_string()),
                ("CPU", fmt_cpu(cpu)),
                ("Memory", fmt_mem(mem)),
                ("Handles", handles.to_string()),
                ("Threads", threads.to_string()),
            ];
            return crate::inspector::format_report("Multi-selection", 0, &pairs, None);
        }
        let r = &rows[0];
        if r.pids.len() == 1
            && let Some(p) = d.procs.iter().find(|p| p.pid == r.pids[0])
        {
            let cmd = process_cmd(&d, p.pid);
            let mut pairs = vec![
                ("PPID", p.ppid.to_string()),
                ("User", p.user.clone()),
                ("CPU", fmt_cpu(p.cpu)),
                ("Avg 30s", fmt_cpu(p.avg)),
                ("Memory", fmt_mem(p.mem)),
                ("Commit", fmt_mem(p.commit)),
                ("Handles", p.handles.to_string()),
                ("Threads", p.threads.to_string()),
            ];
            // the running sampler carries per-process utilization; until its first pair lands, fall back to
            // one cheap PDH snapshot of the cumulative engine time
            match d.gpu_pct.get(&p.pid) {
                Some(pct) => {
                    let eng = d.gpu_engines.get(&p.pid).copied().unwrap_or(1);
                    let eng_word = if eng == 1 { "engine" } else { "engines" };
                    pairs.push(("GPU", format!("{pct:.1}% on {} {eng_word}", eng)));
                }
                None => {
                    if let Some(list) = crate::gpu::gpu_engine_running()
                        && let Some(ge) = list.iter().find(|g| g.pid == p.pid)
                    {
                        let secs = ge.running_100ns as f64 / 1e7;
                        let eng = if ge.engines == 1 { "engine" } else { "engines" };
                        pairs.push(("GPU", format!("{secs:.1} s on {} {eng}", ge.engines)));
                    }
                }
            }
            if let Some(exe) = &p.exe {
                pairs.push(("Path", exe.clone()));
            }
            if !cmd.is_empty() {
                pairs.push(("Command line", cmd));
            }
            let deep = ui.inspect_cache.as_ref().filter(|c| c.pid == p.pid && c.birth == p.birth_ticks);
            return crate::inspector::format_report(&p.name, p.pid, &pairs, deep);
        }
        let pids_str = r.pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
        let pairs = vec![
            ("Processes", r.pids.len().to_string()),
            ("PIDs", pids_str),
        ];
        crate::inspector::format_report(r.cells.first().map(String::as_str).unwrap_or(""), 0, &pairs, None)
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
    fn on_button(&self, hwnd: HWND, b: Btn) {
        match b {
            Btn::RunTask => self.do_act(Act::RunTask),
            Btn::EndTask => self.do_act(Act::EndTask),
            Btn::Efficiency => self.do_act(Act::Efficiency),
            Btn::SvcStart => self.do_act(Act::SvcStart),
            Btn::SvcStop => self.do_act(Act::SvcStop),
            Btn::StartEnable => self.do_act(Act::StartEnable),
            Btn::StartDisable => self.do_act(Act::StartDisable),
            Btn::RuleDelete => self.do_act(Act::RuleDelete),
            Btn::BoostOn => self.do_act(Act::BoostOn),
            Btn::BoostOff => self.do_act(Act::BoostOff),
            Btn::ConnFilter => self.do_act(Act::ConnFilter),
            Btn::ConnClose => self.do_act(Act::ConnClose),
            Btn::PickWin => self.do_act(Act::PickWin),
            Btn::Pause => self.do_act(Act::TogglePause),
            Btn::HideSys => self.do_act(Act::ToggleHideSys),
            Btn::TreeView => self.do_act(Act::ToggleTree),
            Btn::Panel => self.do_act(Act::TogglePanel),
            Btn::HistMode => self.do_act(Act::HistMode),
            Btn::HistRange => self.do_act(Act::HistRange),
            Btn::WatchStop => self.do_act(Act::WatchStop),
            Btn::More => {
                let items = self.more_menu();
                let r = self.ui.borrow().lay.as_ref().and_then(|l| l.buttons.iter().find(|x| x.1 == Btn::More).map(|x| x.0));
                if let Some(r) = r {
                    let (x, y) = self.to_screen(hwnd, r.r - 220, r.b + 2);
                    if let Some(a) = self.show_menu(hwnd, &items, x, y) {
                        self.do_act(a);
                    }
                }
            }
        }
    }

    fn on_setting(&self, i: usize, x: i32) {
        let id = self.ui.borrow().lay.as_ref().and_then(|l| l.setting_cards.get(i).map(|c| (c.1, c.0)));
        let Some((id, r)) = id else { return };
        match id {
            SettingId::Theme => {
                let ctl_l = r.r - (200.0 * self.scale) as i32;
                let seg = ((x - ctl_l) / (((200.0 * self.scale) as i32 - (16.0 * self.scale) as i32) / 3).max(1)).clamp(0, 2);
                self.do_act(Act::SetTheme(seg as u8));
            }
            SettingId::Tray => self.do_act(Act::ToggleTray),
            SettingId::Autostart => self.do_act(Act::ToggleAutostart),
            SettingId::Etw => self.do_act(Act::ToggleEtw),
            SettingId::GpuTemp => self.do_act(Act::ToggleGpuTemp),
        }
    }

    fn export(&self) {
        let ui = self.ui.borrow();
        let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let (y, mo, d, h, mi, s) = sys::local_time();
        let dir = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default().join("Desktop");

        if ui.page == Page::History && ui.hist_mode != HistMode::Table {
            let data = self.data.borrow();
            let mut out = String::from("\u{feff}");
            match ui.hist_mode {
                HistMode::Timeline => {
                    let cap = ui.hist_range.max_frames();
                    let start = data.frames5.len().saturating_sub(cap);
                    out += "Timestamp;CPU%;Mem%;GPU%;DiskActive%;DiskKB/s;NetKB/s;TopProcess;TopCPU%";
                    for fr in data.frames5.iter().skip(start) {
                        out += &format!(
                            "\r\n{};{:.1};{:.1};{:.1};{:.1};{};{};{};{:.1}",
                            crate::history::fmt_local_hms(fr.ts),
                            fr.cpu_pct(),
                            fr.mem_pct(),
                            fr.gpu_pct(),
                            fr.disk_active_pct(),
                            fr.disk_kbs,
                            fr.net_kbs,
                            esc(&fr.top_name),
                            fr.top_cpu_x10 as f32 / 10.0
                        );
                    }
                }
                HistMode::Watch => {
                    let Some(w) = &data.watch else {
                        drop(data);
                        drop(ui);
                        return self.toast(t!("Нет данных слежения для экспорта", "No watch data to export", zh: "没有可导出的进程追踪数据", tw: "沒有可匯出的處理程序追蹤資料"));
                    };
                    out += "Timestamp;Process;PIDs;CPU%;MemoryMB;DiskKB/s;NetKB/s;Handles;Threads";
                    for pt in &w.points {
                        out += &format!(
                            "\r\n{};{};{};{:.1};{:.1};{:.1};{:.1};{};{}",
                            crate::history::fmt_local_hms(pt.ts),
                            esc(&w.display_name),
                            pt.pids,
                            pt.cpu,
                            pt.mem_mb,
                            pt.disk_kbs,
                            pt.net_kbs,
                            pt.handles,
                            pt.threads
                        );
                    }
                }
                HistMode::Table => {}
            }
            let path = dir.join(format!("rtaskmgr-history-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}.csv"));
            drop(data);
            drop(ui);
            match std::fs::write(&path, out) {
                Ok(()) => self.toast(&tf!("Сохранено: {}", "Saved: {}", ja: "保存しました: {}", pt: "Salvo: {}", zh: "已保存：{}", es: "Guardado: {}", de: "Gespeichert: {}", fr: "Enregistré : {}", tr: "Kaydedildi: {}", tw: "已儲存：{}", path.display())),
                Err(e) => self.toast(&tf!("Не удалось сохранить CSV: {e}", "Could not save CSV: {e}", ja: "CSV を保存できませんでした: {e}", pt: "Não foi possível salvar o CSV: {e}", zh: "无法保存 CSV：{e}", es: "No se pudo guardar el CSV: {e}", de: "CSV konnte nicht gespeichert werden: {e}", fr: "Impossible d’enregistrer le CSV : {e}", tr: "CSV kaydedilemedi: {e}", tw: "無法儲存 CSV：{e}")),
            }
            return;
        }

        if !ui.has_table() {
            drop(ui);
            return self.toast(t!("На этой странице нечего экспортировать", "Nothing to export on this page", ja: "このページにはエクスポートするものがありません", pt: "Nada para exportar nesta página", zh: "此页面没有可导出的内容", es: "No hay nada que exportar en esta página", de: "Auf dieser Seite gibt es nichts zu exportieren", fr: "Rien à exporter sur cette page", tr: "Bu sayfada dışa aktarılacak bir şey yok", tw: "此頁面沒有可匯出的內容"));
        }
        let mut out = String::from("\u{feff}");
        out += &columns(ui.page).iter().map(|c| esc(c.title)).collect::<Vec<_>>().join(";");
        for r in ui.rows.iter().filter(|r| !r.header) {
            out += "\r\n";
            out += &r.cells.iter().map(|c| esc(c)).collect::<Vec<_>>().join(";");
        }
        let name = format!("rtaskmgr-{}-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}.csv", page_title(ui.page));
        drop(ui); // the dialog pumps messages: nothing may stay borrowed
        let Some(path) = save_csv_as(self.win.handle.hwnd().unwrap_or(std::ptr::null_mut()) as _, &dir, &name) else { return };
        match std::fs::write(&path, out) {
            Ok(()) => self.toast(&tf!("Сохранено: {}", "Saved: {}", ja: "保存しました: {}", pt: "Salvo: {}", zh: "已保存：{}", es: "Guardado: {}", de: "Gespeichert: {}", fr: "Enregistré : {}", tr: "Kaydedildi: {}", tw: "已儲存：{}", path.display())),
            Err(e) => self.toast(&tf!("Не удалось сохранить CSV: {e}", "Could not save CSV: {e}", ja: "CSV を保存できませんでした: {e}", pt: "Não foi possível salvar o CSV: {e}", zh: "无法保存 CSV：{e}", es: "No se pudo guardar el CSV: {e}", de: "CSV konnte nicht gespeichert werden: {e}", fr: "Impossible d’enregistrer le CSV : {e}", tr: "CSV kaydedilemedi: {e}", tw: "無法儲存 CSV：{e}")),
        }
    }

    // ================= окно, тема, настройки =================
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
        let th = theme(dark);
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
        set_menu_theme(dark);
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
            zh: "关闭窗口时让任务管理器继续在托盘中运行吗？\n\n在托盘中它会继续收集历史记录并执行规则。以后可以在设置或托盘图标的菜单中更改。", es: "¿Mantener el Administrador de tareas en la bandeja al cerrar la ventana?\n\nEn la bandeja sigue guardando el historial y aplicando las reglas. Puedes cambiarlo después en Configuración o en el menú del icono de la bandeja.", de: "Task-Manager im Infobereich weiterlaufen lassen, wenn Sie das Fenster schließen?\n\nIm Infobereich sammelt er weiter den Verlauf und wendet Regeln an. Sie können das später in den Einstellungen oder im Menü des Symbols im Infobereich ändern.", fr: "Garder le Gestionnaire des tâches actif dans la zone de notification après la fermeture de la fenêtre ?\n\nDans la zone de notification, il continue à collecter l’historique et à appliquer les règles. Vous pourrez modifier ce choix plus tard dans Paramètres ou dans le menu de l’icône de notification.", tr: "Pencereyi kapattığında Görev Yöneticisi tepside çalışmaya devam etsin mi?\n\nTepside geçmiş toplamayı ve kuralları uygulamayı sürdürür. Bunu sonra Ayarlar'dan veya tepsi simgesinin menüsünden değiştirebilirsin.", tw: "關閉視窗時，讓工作管理員繼續在系統匣中執行嗎？\n\n在系統匣中它會持續收集歷程記錄並套用規則。您之後可於「設定」或系統匣圖示的右鍵選單中變更此選項。"
        );
        let title = t!("Диспетчер задач", "Task Manager", ja: "タスク マネージャー", pt: "Gerenciador de Tarefas", zh: "任务管理器", es: "Administrador de tareas", de: "Task-Manager", fr: "Gestionnaire des tâches", tr: "Görev Yöneticisi", tw: "工作管理員");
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

/// pid -> родитель только для настоящих и не критичных потомков: Windows переиспользует PID, поэтому «родитель»,
/// стартовавший позже процесса (или с неизвестным временем), ему не родитель. Завершать csrss и т.п. нельзя (BSOD).
fn tree_parents<'a>(procs: impl Iterator<Item = (u32, u32, &'a str)>, start: impl Fn(u32) -> u64) -> HashMap<u32, u32> {
    procs
        .filter(|&(pid, ppid, name)| start(ppid) != 0 && start(pid) >= start(ppid) && !CRITICAL.contains(&name.to_lowercase().as_str()))
        .map(|(pid, ppid, _)| (pid, ppid))
        .collect()
}

/// pid + все его потомки (по таблице pid -> родитель).
pub fn descendants(parent_of: &HashMap<u32, u32>, roots: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = roots.to_vec();
    let mut i = 0;
    while i < out.len() {
        let cur = out[i];
        for (&pid, &par) in parent_of {
            if par == cur && !out.contains(&pid) {
                out.push(pid);
            }
        }
        i += 1;
    }
    out
}

fn build_menu(items: &[MI], acts: &mut Vec<Act>) -> HMENU {
    unsafe {
        let m = CreatePopupMenu();
        for it in items {
            match it {
                MI::Item(t, a) => {
                    acts.push(*a);
                    AppendMenuW(m, MF_STRING, acts.len(), wide(t).as_ptr());
                }
                MI::Check(t, a, on) => {
                    acts.push(*a);
                    AppendMenuW(m, MF_STRING | if *on { MF_CHECKED } else { 0 }, acts.len(), wide(t).as_ptr());
                }
                MI::Radio(t, a, on) => {
                    acts.push(*a);
                    let mut text = wide(t);
                    let mut mii: MENUITEMINFOW = std::mem::zeroed();
                    mii.cbSize = size_of::<MENUITEMINFOW>() as u32;
                    mii.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_STRING;
                    mii.fType = MFT_STRING | MFT_RADIOCHECK;
                    mii.fState = if *on { MFS_CHECKED } else { 0 };
                    mii.wID = acts.len() as u32;
                    mii.dwTypeData = text.as_mut_ptr();
                    InsertMenuItemW(m, GetMenuItemCount(m) as u32, 1, &mii);
                }
                MI::Dim(t) => {
                    AppendMenuW(m, MF_STRING | MF_GRAYED, 0, wide(t).as_ptr());
                }
                MI::Sep => {
                    AppendMenuW(m, MF_SEPARATOR, 0, null());
                }
                MI::Sub(t, sub) => {
                    let h = build_menu(sub, acts);
                    AppendMenuW(m, MF_POPUP, h as usize, wide(t).as_ptr());
                }
            }
        }
        m
    }
}

/// Тёмные/светлые системные меню (недокументированные функции uxtheme: 135 — SetPreferredAppMode, 136 — FlushMenuThemes).
pub fn set_menu_theme(dark: bool) {
    use winapi::um::libloaderapi::{FreeLibrary, GetProcAddress};
    unsafe {
        let lib = winrust_common::load_system_dll("uxtheme.dll") as winapi::shared::minwindef::HMODULE;
        if lib.is_null() {
            return;
        }
        let set = GetProcAddress(lib, 135 as *const i8);
        let flush = GetProcAddress(lib, 136 as *const i8);
        if !set.is_null() {
            let f: extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            f(if dark { 2 } else { 3 }); // ForceDark / ForceLight
        }
        if !flush.is_null() {
            let f: extern "system" fn() = std::mem::transmute(flush);
            f();
        }
        FreeLibrary(lib);
    }
}

fn follows_changed_theme(mode: u8, dark: bool, system_dark: impl FnOnce() -> bool) -> bool {
    mode == 2 && dark != system_dark()
}

thread_local! {
    static UIA_APP: RefCell<Option<std::rc::Rc<App>>> = const { std::cell::RefCell::new(None) };
}

/// Hands the tree provider's Invoke calls the app handle: a region id comes in as the message word and the
/// matching sidebar page opens — the same page switch a mouse click on the sidebar would run.
pub(crate) fn uia_bind(app: std::rc::Rc<App>) {
    UIA_APP.with(|s| *s.borrow_mut() = Some(app));
}

/// The app-side subclass, installed ABOVE the common::uia one: it carries the tree's Invoke message into
/// `go_page`, because nwg's own procedure drops a WM_APP id it never bound.
pub(crate) unsafe extern "system" fn uia_invoke_sub(
    h: HWND,
    m: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if m == winrust_common::uia::invoke_msg() {
        let i = wp;
        if i < NAV.len() {
            let page = NAV[i].0;
            UIA_APP.with(|s| s.borrow().as_ref().map(|app| app.go_page(page)));
        }
        return 0;
    }
    unsafe { DefSubclassProc(h, m, wp, lp) }
}

pub(crate) unsafe fn uia_invoke_subclass(h: winapi::shared::windef::HWND) {
    unsafe { SetWindowSubclass(h, Some(uia_invoke_sub), 0x5749_534A, 0) }; // 'WISJ'
}

/// "Save as" for a CSV export, starting on the Desktop; None when cancelled.
fn save_csv_as(owner: windows_sys::Win32::Foundation::HWND, dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::UI::Controls::Dialogs::{GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let mut file = [0u16; 1024];
    for (to, c) in file.iter_mut().zip(name.encode_utf16().take(1023)) {
        *to = c;
    }
    let (dir, filter, ext) = (wide(dir.as_os_str()), wide("CSV\0*.csv\0".as_ref()), wide("csv".as_ref()));
    let mut o: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    (o.hwndOwner, o.lpstrFile, o.nMaxFile) = (owner, file.as_mut_ptr(), file.len() as u32);
    (o.lpstrInitialDir, o.lpstrFilter, o.lpstrDefExt) = (dir.as_ptr(), filter.as_ptr(), ext.as_ptr());
    o.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetSaveFileNameW(&mut o) } == 0 {
        return None;
    }
    let n = file.iter().position(|&c| c == 0).unwrap_or(0);
    Some(std::ffi::OsString::from_wide(&file[..n]).into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn update_speed_matches_the_windows_choices() {
        use super::App;
        assert_eq!(App::speed_ms(0), Some(500)); // высокая
        assert_eq!(App::speed_ms(1), Some(1000)); // обычная
        assert_eq!(App::speed_ms(2), Some(4000)); // низкая
        assert_eq!(App::speed_ms(3), None); // приостановлено: такта нет вовсе
    }

    #[test]
    fn theme_changes_only_in_system_mode() {
        for dark in [true, false] {
            assert!(super::follows_changed_theme(2, dark, || !dark));
            assert!(!super::follows_changed_theme(2, dark, || dark));
            for manual in [0, 1] {
                assert!(!super::follows_changed_theme(manual, dark, || unreachable!()));
            }
        }
    }

    use super::*;

    #[test]
    fn end_tree_skips_critical_and_reused_parent_pids() {
        // 2 настоящий ребёнок 1; 3 старше «родителя» (PID переиспользован); 4 критичный, 5 под ним
        let procs = [(2, 1, "a.exe"), (3, 1, "old.exe"), (4, 1, "CSRSS.EXE"), (5, 4, "b.exe")];
        let start = |p: u32| match p { 1 => 100, 3 => 50, _ => 200 + p as u64 };
        let mut got = descendants(&tree_parents(procs.into_iter(), start), &[1]);
        got.sort();
        assert_eq!(got, vec![1, 2]);
    }

    #[test]
    fn descendants_collects_all_once() {
        let parents = HashMap::from([(2, 1), (3, 2), (4, 1), (9, 8)]);
        let mut got = descendants(&parents, &[1]);
        got.sort();
        assert_eq!(got, vec![1, 2, 3, 4]);
        assert_eq!(descendants(&parents, &[9]), vec![9]);
    }
}

