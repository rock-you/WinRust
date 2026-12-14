//! On-demand WinRust Productivity Center powered by `egui` / `eframe` (`MIT OR Apache-2.0`).
//! Only runs when `rust-settings.exe --productivity` is invoked.
use crate::backup;
use eframe::egui;
use std::{
    path::PathBuf,
    process::{Command, Stdio},
};
use winrust_common::config::{
    self, Config, GestureRule, KeyRemapRule, SnapLayout, SnapZoneRect, SnippetRule,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Modules,
    Hotkeys,
    SnapZones,
    Workspaces,
    Expander,
    Input,
    Backup,
}

impl Tab {
    fn all() -> &'static [Tab] {
        &[
            Tab::Modules,
            Tab::Hotkeys,
            Tab::SnapZones,
            Tab::Workspaces,
            Tab::Expander,
            Tab::Input,
            Tab::Backup,
        ]
    }

    fn label(self) -> &'static str {
        match self {
            Tab::Modules => t!("Модули и память", "Modules & Memory", zh: "模块与内存"),
            Tab::Hotkeys => t!("Клавиши", "Hotkey Matrix", zh: "快捷键矩阵"),
            Tab::SnapZones => t!("Зоны привязки", "SnapZones Canvas", zh: "分屏画布"),
            Tab::Workspaces => t!("Пространства", "Workspaces", zh: "工作区中心"),
            Tab::Expander => t!("Сниппеты", "Text Expander", zh: "文本扩展"),
            Tab::Input => t!("Жесты и ввод", "Gestures & Remap", zh: "手势与改键"),
            Tab::Backup => t!("Бэкап и отладка", "Backup & Diag", zh: "云备份与诊断"),
        }
    }
}

fn find_plugin_exe(name: &str, folder: &str) -> Option<PathBuf> {
    let candidates = [
        winrust_common::program_files().join(folder).join(name),
        std::env::var_os("LOCALAPPDATA")
            .map(|b| PathBuf::from(b).join(r"plugin-launcher\bin").join(name))
            .unwrap_or_default(),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(name)))
            .unwrap_or_default(),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn run_topbar_cmd(flag: &str, arg: &str) -> Result<(), String> {
    let Some(exe) = find_plugin_exe("topbar.exe", "topbar") else {
        return Err("topbar.exe not found".into());
    };
    let status = Command::new(exe)
        .args([flag, arg])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("topbar exited with {status}"))
    }
}

/// Evaluates basic built-in expander macros locally for the studio sandbox preview.
pub fn eval_sandbox_macros(template: &str) -> String {
    let mut out = template.to_string();
    unsafe {
        let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st);
        let date = format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay);
        let time = format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond);
        out = out.replace("{date}", &date);
        out = out.replace("{time}", &time);
        out = out.replace("{datetime}", &format!("{date} {time}"));
        out = out.replace("{year}", &format!("{:04}", st.wYear));
        out = out.replace("{month}", &format!("{:02}", st.wMonth));
        out = out.replace("{day}", &format!("{:02}", st.wDay));
    }
    if out.contains("{uuid}") {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let uuid = format!(
            "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
            (nanos >> 64) as u32,
            (nanos >> 48) as u16,
            ((nanos >> 36) as u16) & 0x0FFF,
            ((nanos >> 24) as u16) & 0x0FFF,
            (nanos as u64) & 0xFFFF_FFFF_FFFF
        );
        out = out.replace("{uuid}", &uuid);
    }
    out
}

pub struct ProductivityApp {
    tab: Tab,
    cfg: Config,
    dirty: bool,
    status: String,
    selected_zone: usize,
    ws_capture_name: String,
    sandbox_input: String,
    passphrase: String,
    backup_file_name: String,
    detected_syncs: Vec<(String, PathBuf)>,
    new_excluded_proc: String,
    new_remote_proc: String,
    new_bypass_proc: String,
}

impl ProductivityApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        apply_winrust_theme(&cc.egui_ctx);
        let cfg = config::load();
        let detected_syncs = backup::detect_sync_dirs();
        Self {
            tab: Tab::Modules,
            cfg,
            dirty: false,
            status: String::new(),
            selected_zone: 0,
            ws_capture_name: "Work".into(),
            sandbox_input: "Date: {date} | Time: {time} | ID: {uuid}".into(),
            passphrase: String::new(),
            backup_file_name: "winrust-settings.wrbak".into(),
            detected_syncs,
            new_excluded_proc: String::new(),
            new_remote_proc: String::new(),
            new_bypass_proc: String::new(),
        }
    }

    fn save_now(&mut self) {
        match config::save(&self.cfg) {
            Ok(()) => {
                self.dirty = false;
                self.status = t!("Сохранено и применено", "Saved & applied live", zh: "已保存并热生效").into();
            }
            Err(e) => {
                self.status = format!("Error: {e}");
            }
        }
    }
}

fn color32(c: u32) -> egui::Color32 {
    egui::Color32::from_rgb((c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8)
}

fn apply_winrust_theme(ctx: &egui::Context) {
    let light = winrust_common::style::style().light();
    let p = winrust_common::style::pal();
    let mut visuals = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    visuals.window_fill = color32(p.bg);
    visuals.panel_fill = color32(p.bg);
    visuals.faint_bg_color = color32(p.hover);
    visuals.selection.bg_fill = color32(p.accent);
    ctx.set_visuals(visuals);
}

fn setup_fonts(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyh.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
    ];
    let mut defs = egui::FontDefinitions::default();
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data.insert("win_cjk".to_owned(), egui::FontData::from_owned(bytes).into());
            defs.families.entry(egui::FontFamily::Proportional).or_default().push("win_cjk".to_owned());
            defs.families.entry(egui::FontFamily::Monospace).or_default().push("win_cjk".to_owned());
            break;
        }
    }
    ctx.set_fonts(defs);
}

impl eframe::App for ProductivityApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top_header").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading(t!("Центр продуктивности WinRust", "WinRust Productivity Center", zh: "WinRust 效率套件中心"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let save_label = if self.dirty {
                        t!("Сохранить *", "Save & Apply *", zh: "保存并应用 *")
                    } else {
                        t!("Применить", "Save & Apply", zh: "保存并应用")
                    };
                    if ui.button(save_label).clicked() {
                        self.save_now();
                    }
                    if ui.button(t!("Сбросить по умолч.", "Reset Defaults", zh: "恢复默认")).clicked() {
                        self.cfg = Config::default();
                        self.dirty = true;
                        self.status = t!("Сброшено (нажмите Сохранить)", "Reset pending save", zh: "已恢复默认（请点击保存）").into();
                    }
                    if !self.status.is_empty() {
                        ui.label(&self.status);
                    }
                });
            });
            ui.add_space(4.0);
        });

        egui::SidePanel::left("nav_panel").resizable(false).default_width(175.0).show(ctx, |ui| {
            ui.add_space(6.0);
            for &t in Tab::all() {
                if ui.selectable_label(self.tab == t, t.label()).clicked() {
                    self.tab = t;
                }
            }
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                match self.tab {
                    Tab::Modules => self.ui_modules(ui),
                    Tab::Hotkeys => self.ui_hotkeys(ui),
                    Tab::SnapZones => self.ui_snapzones(ui),
                    Tab::Workspaces => self.ui_workspaces(ui),
                    Tab::Expander => self.ui_expander(ui),
                    Tab::Input => self.ui_input(ui),
                    Tab::Backup => self.ui_backup(ui),
                }
            });
        });
    }
}

impl ProductivityApp {
    fn ui_modules(&mut self, ui: &mut egui::Ui) {
        ui.heading(t!("Модули и профиль памяти", "Modules & Memory Profile", zh: "功能模块与内存调度"));
        ui.separator();

        ui.label(t!("Буфер обмена", "Clipboard History", zh: "剪贴板历史"));
        self.dirty |= ui.checkbox(&mut self.cfg.clipboard.enabled, t!("Включить постоянный буфер", "Enable persistent clipboard history", zh: "启用持久化剪贴板历史")).changed();
        ui.horizontal(|ui| {
            ui.label(t!("Макс. записей:", "Max items:", zh: "最大条目数:"));
            self.dirty |= ui.add(egui::DragValue::new(&mut self.cfg.clipboard.max_items).range(50..=5000)).changed();
            ui.label(t!("Лимит MB:", "Max blob MB:", zh: "最大体积 MB:"));
            self.dirty |= ui.add(egui::DragValue::new(&mut self.cfg.clipboard.max_blob_mb).range(10..=2000)).changed();
            self.dirty |= ui.checkbox(&mut self.cfg.clipboard.dpapi_encrypt, "DPAPI").changed();
        });
        ui.horizontal(|ui| {
            ui.label(t!("Исключения:", "Excluded apps:", zh: "隐私排除进程:"));
            ui.text_edit_singleline(&mut self.new_excluded_proc);
            if ui.button("+").clicked() && !self.new_excluded_proc.trim().is_empty() {
                self.cfg.clipboard.excluded_processes.push(self.new_excluded_proc.trim().to_string());
                self.new_excluded_proc.clear();
                self.dirty = true;
            }
        });
        ui.label(self.cfg.clipboard.excluded_processes.join(", "));

        ui.separator();
        ui.label(t!("Захват экрана и OCR", "Screen Capture & OCR", zh: "截图、贴图与 OCR"));
        self.dirty |= ui.checkbox(&mut self.cfg.capture.enabled, t!("Включить rust-capture (F1 / F3)", "Enable rust-capture (F1 / Shift+F1 / F3)", zh: "启用截图/贴图 (F1 / Shift+F1 / F3)")).changed();
        ui.horizontal(|ui| {
            self.dirty |= ui.checkbox(&mut self.cfg.capture.auto_copy, t!("Автокопирование", "Auto copy", zh: "截图后自动复制")).changed();
            self.dirty |= ui.checkbox(&mut self.cfg.capture.auto_save, t!("Автосохранение", "Auto save", zh: "自动保存到磁盘")).changed();
            ui.label("OCR:");
            for backend in ["winrt", "rapidocr"] {
                if ui.selectable_label(self.cfg.capture.ocr_backend == backend, backend).clicked() {
                    self.cfg.capture.ocr_backend = backend.into();
                    self.dirty = true;
                }
            }
        });

        ui.separator();
        ui.label(t!("Поиск rust-search (режим памяти)", "rust-search Memory Tier", zh: "rust-search 三级内存档位"));
        ui.horizontal(|ui| {
            for (tier, desc) in [
                ("fast", t!("Быстрый (всё в RAM)", "Fast (keep in RAM)", zh: "极速常驻 (Fast)")),
                ("balanced", t!("Баланс (сброс простоя)", "Balanced (idle trim)", zh: "平衡模式 (Balanced)")),
                ("sleep", t!("Сон (мин. RAM)", "Sleep (suspend idle)", zh: "深度睡眠 (Sleep)")),
            ] {
                if ui.selectable_label(self.cfg.search.memory_tier == tier, desc).clicked() {
                    self.cfg.search.memory_tier = tier.into();
                    self.dirty = true;
                }
            }
        });
        ui.horizontal(|ui| {
            self.dirty |= ui.checkbox(&mut self.cfg.search.enable_pinyin, t!("Поиск по пиньинь", "Pinyin matching", zh: "拼音首字母匹配")).changed();
            self.dirty |= ui.checkbox(&mut self.cfg.search.enable_bookmarks, t!("Закладки браузера (bm:)", "Browser bookmarks (bm:)", zh: "浏览器书签搜索 (bm:)")).changed();
            self.dirty |= ui.checkbox(&mut self.cfg.search.mcp_enabled, t!("MCP сервер (только чтение)", "Read-only MCP server", zh: "启用只读 MCP 服务")).changed();
        });

        ui.separator();
        ui.label(t!("Проводник, QuickLook и разблокировка файлов", "Explorer, QuickLook & File Locksmith", zh: "文件预览、对话框与解除占用"));
        self.dirty |= ui.checkbox(&mut self.cfg.quicklook.enabled, t!("Быстрый просмотр QuickLook (Пробел)", "Enable QuickLook (Space)", zh: "启用空格快速预览 (QuickLook)")).changed();
        self.dirty |= ui.checkbox(&mut self.cfg.quicklook.hook_native_explorer, t!("Перехват Пробела в Проводнике Windows", "Hook Spacebar in native Windows Explorer", zh: "接管原生 Windows 资源管理器空格预览")).changed();
        self.dirty |= ui.checkbox(&mut self.cfg.dialog_assistant.enabled, t!("Панель перехода в диалогах (Ctrl+G)", "Dialog Jump Assistant (#32770 + Ctrl+G)", zh: "文件打开/保存对话框快速跳转 (Ctrl+G)")).changed();
        self.dirty |= ui.checkbox(&mut self.cfg.window_kit.enhanced_alt_tab, t!("Улучшенный Alt+Tab (поиск и 1-9)", "Enhanced Alt+Tab (search & 1-9 jump)", zh: "增强 Alt+Tab（键入筛选 + 拼音 + 1-9 直达）")).changed();
        self.dirty |= ui.checkbox(&mut self.cfg.window_kit.same_app_alt_tilde, t!("Alt+` окна одного приложения", "Alt+` same-app window switcher", zh: "Alt+` 同应用窗口切换")).changed();
        self.dirty |= ui.checkbox(&mut self.cfg.window_kit.focus_border_enabled, t!("Рамка фокуса (Win11)", "Focus border highlight (Win11)", zh: "活动窗口强调色边框高亮 (Win11)")).changed();

        ui.horizontal(|ui| {
            let registered = winrust_common::locksmith::explorer_context_menu_registered();
            let status_txt = if registered {
                t!("Меню «Разблокировать»: зарегистрировано", "Locksmith Context Menu: Registered", zh: "右键“解除文件占用”菜单：已注册")
            } else {
                t!("Меню «Разблокировать»: не зарегистрировано", "Locksmith Context Menu: Not registered", zh: "右键“解除文件占用”菜单：未注册")
            };
            ui.label(status_txt);
            if ui.button(if registered { t!("Убрать", "Unregister", zh: "卸载菜单") } else { t!("Добавить", "Register HKCU", zh: "注册菜单") }).clicked() {
                if registered {
                    winrust_common::locksmith::unregister_explorer_context_menu();
                } else if let Some(tm) = find_plugin_exe("rtaskmgr.exe", "rtaskmgr-win32") {
                    winrust_common::locksmith::register_explorer_context_menu(&tm);
                }
            }
        });
    }

    fn ui_hotkeys(&mut self, ui: &mut egui::Ui) {
        ui.heading(t!("Матрица горячих клавиш", "Hotkey Matrix & Conflict Detector", zh: "全局快捷键矩阵与冲突检测"));
        ui.separator();

        let conflicts = config::detect_hotkey_conflicts(&self.cfg.hotkeys);
        if !conflicts.is_empty() {
            let summary: Vec<String> = conflicts.iter().map(|(a, b, hk)| format!("{hk}: {a} <-> {b}")).collect();
            ui.colored_label(egui::Color32::from_rgb(235, 90, 80), format!("Conflicts: {}", summary.join(" | ")));
            ui.add_space(4.0);
        }

        ui.group(|ui| {
            ui.label(t!("Режим Express (замена системных сочетаний)", "Express Mode Takeovers", zh: "极速替代模式（可选接管系统快捷键）"));
            self.dirty |= ui.checkbox(&mut self.cfg.hotkeys.takeover_win_v_in_express, "Take over Win+V when Explorer runs").changed();
            self.dirty |= ui.checkbox(&mut self.cfg.hotkeys.takeover_win_shift_s_in_express, "Take over Win+Shift+S when Explorer runs").changed();
        });
        ui.add_space(6.0);

        let hk = &mut self.cfg.hotkeys;
        let rows: [(&str, &mut String); 10] = [
            (t!("Буфер обмена", "Clipboard History", zh: "剪贴板历史"), &mut hk.clipboard_open),
            (t!("Снимок области", "Capture Region", zh: "区域截图"), &mut hk.capture_region),
            (t!("Повтор снимка", "Capture Repeat Region", zh: "重复上次截图区域"), &mut hk.capture_repeat),
            (t!("Закрепить буфер", "Pin Clipboard (F3)", zh: "剪贴板贴图 (F3)"), &mut hk.pin_clipboard),
            (t!("Быстрый поиск", "Search Launcher", zh: "快速启动搜索"), &mut hk.search_open),
            (t!("Окна приложения", "Same-App Switch", zh: "同应用窗口切换"), &mut hk.same_app_switch),
            (t!("Плитка окон", "Tile Windows", zh: "平铺窗口"), &mut hk.tile_windows),
            (t!("Диспетчер задач", "TaskMgr Restore", zh: "唤醒任务管理器"), &mut hk.taskmgr_restore),
            (t!("Диалог перехода", "Dialog Quick Jump", zh: "对话框路径跳转"), &mut hk.dialog_jump),
            (t!("Сброс модификаторов", "Remote Unstick Keys", zh: "解除卡键重置"), &mut hk.remote_unstuck),
        ];

        egui::Grid::new("hk_grid").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
            for (lbl, val) in rows {
                ui.label(lbl);
                self.dirty |= ui.text_edit_singleline(val).changed();
                ui.end_row();
            }
        });
    }

    fn ui_snapzones(&mut self, ui: &mut egui::Ui) {
        ui.heading(t!("Визуальный редактор SnapZones (16:9)", "Visual SnapZones Canvas Editor (16:9)", zh: "SnapZones 1:1 可视化分屏画布"));
        ui.separator();

        self.dirty |= ui.checkbox(&mut self.cfg.window_kit.snap_zones_enabled, t!("Включить SnapZones (Shift + перетаскивание / Win+Alt+1..9)", "Enable SnapZones (Shift+Drag / Win+Alt+1..9)", zh: "启用 SnapZones（拖曳时按住 Shift 或 Win+Alt+1..9）")).changed();
        if self.cfg.window_kit.layouts.is_empty() {
            self.cfg.window_kit.layouts = config::default_snap_layouts();
        }
        let count = self.cfg.window_kit.layouts.len();
        if self.cfg.window_kit.active_layout >= count {
            self.cfg.window_kit.active_layout = 0;
        }

        ui.horizontal(|ui| {
            for i in 0..count {
                let name = self.cfg.window_kit.layouts[i].name.clone();
                if ui.selectable_label(self.cfg.window_kit.active_layout == i, &name).clicked() {
                    self.cfg.window_kit.active_layout = i;
                    self.selected_zone = 0;
                    self.dirty = true;
                }
            }
            if ui.button(t!("+ Макет", "+ Layout", zh: "+ 新建布局")).clicked() {
                self.cfg.window_kit.layouts.push(SnapLayout::default());
                self.cfg.window_kit.active_layout = self.cfg.window_kit.layouts.len() - 1;
                self.selected_zone = 0;
                self.dirty = true;
            }
        });

        let active = self.cfg.window_kit.active_layout;
        let layout = &mut self.cfg.window_kit.layouts[active];
        ui.horizontal(|ui| {
            ui.label(t!("Название:", "Layout Name:", zh: "布局名称:"));
            self.dirty |= ui.text_edit_singleline(&mut layout.name).changed();
            if ui.button(t!("+ Зона", "+ Add Zone", zh: "+ 添加分屏区")).clicked() {
                layout.zones.push(SnapZoneRect { x: 0.1, y: 0.1, w: 0.4, h: 0.8 });
                self.selected_zone = layout.zones.len() - 1;
                self.dirty = true;
            }
            if ui.button(t!("Разбить по верт.", "Split V", zh: "纵向一分为二")).clicked() {
                if let Some(z) = layout.zones.get_mut(self.selected_zone) {
                    let half_w = (z.w * 0.5).max(0.1);
                    z.w = half_w;
                    let right = SnapZoneRect { x: (z.x + half_w).min(0.95), y: z.y, w: half_w, h: z.h };
                    layout.zones.push(right);
                    self.dirty = true;
                }
            }
            if ui.button(t!("Разбить по гориз.", "Split H", zh: "横向一分为二")).clicked() {
                if let Some(z) = layout.zones.get_mut(self.selected_zone) {
                    let half_h = (z.h * 0.5).max(0.1);
                    z.h = half_h;
                    let bottom = SnapZoneRect { x: z.x, y: (z.y + half_h).min(0.95), w: z.w, h: half_h };
                    layout.zones.push(bottom);
                    self.dirty = true;
                }
            }
        });

        // 16:9 Interactive Preview Canvas
        let canvas_w = ui.available_width().min(560.0);
        let canvas_h = canvas_w * 9.0 / 16.0;
        let (canvas_rect, resp) = ui.allocate_exact_size(egui::vec2(canvas_w, canvas_h), egui::Sense::click_and_drag());
        let painter = ui.painter_at(canvas_rect);
        painter.rect_filled(canvas_rect, 6.0, egui::Color32::from_gray(24));
        painter.rect_stroke(canvas_rect, 6.0, egui::Stroke::new(1.0_f32, egui::Color32::from_gray(80)), egui::StrokeKind::Inside);

        let accent = color32(winrust_common::style::pal().accent);
        for (zi, z) in layout.zones.iter().enumerate() {
            let r = egui::Rect::from_min_size(
                egui::pos2(canvas_rect.left() + z.x * canvas_w, canvas_rect.top() + z.y * canvas_h),
                egui::vec2(z.w * canvas_w, z.h * canvas_h),
            )
            .shrink(3.0);
            let is_sel = zi == self.selected_zone;
            painter.rect_filled(r, 4.0, if is_sel { accent.gamma_multiply(0.35) } else { egui::Color32::from_gray(48) });
            painter.rect_stroke(r, 4.0, egui::Stroke::new(if is_sel { 2.0_f32 } else { 1.0_f32 }, if is_sel { accent } else { egui::Color32::from_gray(120) }), egui::StrokeKind::Inside);
            painter.text(r.center(), egui::Align2::CENTER_CENTER, format!("{}", zi + 1), egui::FontId::proportional(18.0), egui::Color32::WHITE);
            if resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    if r.contains(pos) {
                        self.selected_zone = zi;
                    }
                }
            }
        }
        if resp.dragged() {
            let delta = resp.drag_delta();
            if let Some(z) = layout.zones.get_mut(self.selected_zone) {
                z.x = (z.x + delta.x / canvas_w).clamp(0.0, (1.0 - z.w).max(0.0));
                z.y = (z.y + delta.y / canvas_h).clamp(0.0, (1.0 - z.h).max(0.0));
                self.dirty = true;
            }
        }

        let can_del = layout.zones.len() > 1;
        let mut do_del = false;
        if let Some(z) = layout.zones.get_mut(self.selected_zone) {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(format!("Zone #{}:", self.selected_zone + 1));
                self.dirty |= ui.add(egui::Slider::new(&mut z.x, 0.0..=0.95).text("X")).changed();
                self.dirty |= ui.add(egui::Slider::new(&mut z.y, 0.0..=0.95).text("Y")).changed();
            });
            ui.horizontal(|ui| {
                self.dirty |= ui.add(egui::Slider::new(&mut z.w, 0.05..=1.0).text("W")).changed();
                self.dirty |= ui.add(egui::Slider::new(&mut z.h, 0.05..=1.0).text("H")).changed();
                if can_del && ui.button(t!("Удалить зону", "Delete Zone", zh: "删除此区域")).clicked() {
                    do_del = true;
                }
            });
        }
        if do_del && layout.zones.len() > 1 {
            layout.zones.remove(self.selected_zone);
            self.selected_zone = self.selected_zone.min(layout.zones.len() - 1);
            self.dirty = true;
        }
    }

    fn ui_workspaces(&mut self, ui: &mut egui::Ui) {
        ui.heading(t!("Рабочие пространства", "Workspaces Hub", zh: "工作区快照与一键恢复"));
        ui.separator();

        ui.horizontal(|ui| {
            ui.label(t!("Имя:", "Name:", zh: "名称:"));
            ui.text_edit_singleline(&mut self.ws_capture_name);
            if ui.button(t!("Снять текущие окна", "Capture Current Windows", zh: "捕获当前桌面窗口布局")).clicked() {
                let name = self.ws_capture_name.trim().to_string();
                if !name.is_empty() {
                    match run_topbar_cmd("--capture-workspace", &name) {
                        Ok(()) => {
                            config::reload();
                            self.cfg = config::load();
                            self.status = format!("Captured workspace '{name}'");
                        }
                        Err(e) => self.status = e,
                    }
                }
            }
        });
        ui.separator();

        let mut remove_idx = None;
        for (i, ws) in self.cfg.window_kit.workspaces.iter().enumerate() {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.strong(&ws.name);
                    ui.label(format!("({} windows)", ws.windows.len()));
                    if ui.button(t!("Запустить", "Restore", zh: "一键恢复")).clicked() {
                        self.status = match run_topbar_cmd("--restore-workspace", &ws.name) {
                            Ok(()) => format!("Restored '{}'", ws.name),
                            Err(e) => e,
                        };
                    }
                    if ui.button(t!("Ярлык на рабочий стол", "Desktop Shortcut", zh: "生成桌面快捷方式")).clicked() {
                        self.status = match run_topbar_cmd("--shortcut-workspace", &ws.name) {
                            Ok(()) => format!("Desktop shortcut created for '{}'", ws.name),
                            Err(e) => e,
                        };
                    }
                    if ui.button(t!("Удалить", "Delete", zh: "删除")).clicked() {
                        remove_idx = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove_idx {
            self.cfg.window_kit.workspaces.remove(i);
            self.dirty = true;
        }
    }

    fn ui_expander(&mut self, ui: &mut egui::Ui) {
        ui.heading(t!("Расширение текста и макросы", "Text Expander Studio & Macro Sandbox", zh: "文本扩展工作室与宏沙盒"));
        ui.separator();

        ui.horizontal(|ui| {
            self.dirty |= ui.checkbox(&mut self.cfg.text_expander.enabled, t!("Включить (по умолчанию выкл.)", "Enable Text Expander", zh: "启用文本自动扩展")).changed();
            self.dirty |= ui.checkbox(&mut self.cfg.text_expander.pause_in_password_managers, t!("Пауза в менеджерах паролей", "Pause in password managers", zh: "密码管理器内自动暂停")).changed();
            self.dirty |= ui.checkbox(&mut self.cfg.text_expander.cjk_width_compat, t!("CJK ширина", "CJK width compat", zh: "中日韩全半角/空格兼容")).changed();
        });

        if ui.button(t!("+ Новый сниппет", "+ Add Snippet", zh: "+ 添加扩展规则")).clicked() {
            self.cfg.text_expander.snippets.push(SnippetRule {
                id: format!("snip_{}", self.cfg.text_expander.snippets.len() + 1),
                trigger: ";sig".into(),
                expansion: "Best regards,\n{date}".into(),
                ..SnippetRule::default()
            });
            self.dirty = true;
        }
        ui.add_space(4.0);

        let mut remove_idx = None;
        for (i, s) in self.cfg.text_expander.snippets.iter_mut().enumerate() {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    self.dirty |= ui.checkbox(&mut s.enabled, "").changed();
                    ui.label("Trigger:");
                    self.dirty |= ui.text_edit_singleline(&mut s.trigger).changed();
                    self.dirty |= ui.checkbox(&mut s.immediate, t!("Мгновенно", "Immediate", zh: "免分隔符即时触发")).changed();
                    if ui.button("X").clicked() {
                        remove_idx = Some(i);
                    }
                });
                self.dirty |= ui.text_edit_multiline(&mut s.expansion).changed();
            });
        }
        if let Some(i) = remove_idx {
            self.cfg.text_expander.snippets.remove(i);
            self.dirty = true;
        }

        ui.separator();
        ui.label(t!("Песочница макросов ({date}, {time}, {year}, {month}, {day}, {uuid}):", "Macro Sandbox ({date}, {time}, {datetime}, {uuid}):", zh: "宏实时预览沙盒（支持 {date}, {time}, {datetime}, {uuid}）："));
        ui.text_edit_singleline(&mut self.sandbox_input);
        ui.monospace(eval_sandbox_macros(&self.sandbox_input));
    }

    fn ui_input(&mut self, ui: &mut egui::Ui) {
        ui.heading(t!("Жесты мыши, переназначение и удалённый доступ", "Gestures, Key Remapper & Remote Guard", zh: "鼠标手势、键盘改键与远程桌面穿透"));
        ui.separator();

        ui.group(|ui| {
            self.dirty |= ui.checkbox(&mut self.cfg.input.remote_desktop_guard, t!("Автопропуск в удалённый рабочий стол", "Remote Desktop Passthrough Guard", zh: "远程桌面透传保护（自动放行全局热键）")).changed();
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut self.new_remote_proc);
                if ui.button("+").clicked() && !self.new_remote_proc.trim().is_empty() {
                    self.cfg.input.remote_processes.push(self.new_remote_proc.trim().to_string());
                    self.new_remote_proc.clear();
                    self.dirty = true;
                }
            });
            ui.label(self.cfg.input.remote_processes.join(", "));
        });
        ui.add_space(6.0);

        ui.group(|ui| {
            let hook_note = if self.cfg.input.mouse_gestures_enabled {
                t!("Статус: WH_MOUSE_LL активен", "Status: Mouse hook active", zh: "状态：已挂载低级鼠标手势钩子")
            } else {
                t!("Статус: 0 хуков (выкл.)", "Status: 0 hooks installed (off)", zh: "状态：0 钩子零开销（已关闭）")
            };
            self.dirty |= ui.checkbox(&mut self.cfg.input.mouse_gestures_enabled, t!("Включить жесты правой кнопкой (пкм)", "Enable Right-Drag Mouse Gestures", zh: "启用右键手势识别")).changed();
            ui.label(hook_note);
            self.dirty |= ui.checkbox(&mut self.cfg.input.edge_wheel_volume, t!("Колёсико у правого края = громкость", "Right-edge wheel adjusts volume", zh: "屏幕最右边缘滚轮调节音量")).changed();
            ui.horizontal(|ui| {
                ui.label(t!("Исключения (CAD/игры):", "Bypass CAD/Games:", zh: "手势豁免进程:"));
                ui.text_edit_singleline(&mut self.new_bypass_proc);
                if ui.button("+").clicked() && !self.new_bypass_proc.trim().is_empty() {
                    self.cfg.input.gesture_bypass_processes.push(self.new_bypass_proc.trim().to_string());
                    self.new_bypass_proc.clear();
                    self.dirty = true;
                }
            });
            ui.label(self.cfg.input.gesture_bypass_processes.join(", "));
            if ui.button(t!("+ Жест", "+ Add Gesture", zh: "+ 添加手势")).clicked() {
                self.cfg.input.gestures.push(GestureRule {
                    pattern: "UR".into(),
                    action: "close_window".into(),
                    label: "Close".into(),
                    enabled: true,
                });
                self.dirty = true;
            }
            let mut rem_g = None;
            for (i, g) in self.cfg.input.gestures.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    self.dirty |= ui.checkbox(&mut g.enabled, "").changed();
                    ui.label("Pat:");
                    self.dirty |= ui.add(egui::TextEdit::singleline(&mut g.pattern).desired_width(60.0)).changed();
                    ui.label("Act:");
                    self.dirty |= ui.add(egui::TextEdit::singleline(&mut g.action).desired_width(140.0)).changed();
                    if ui.button("X").clicked() {
                        rem_g = Some(i);
                    }
                });
            }
            if let Some(i) = rem_g {
                self.cfg.input.gestures.remove(i);
                self.dirty = true;
            }
        });
        ui.add_space(6.0);

        ui.group(|ui| {
            self.dirty |= ui.checkbox(&mut self.cfg.input.keyboard_remapper_enabled, t!("Включить переназначение клавиш", "Enable Keyboard Remapper", zh: "启用全局/分应用键盘改键")).changed();
            self.dirty |= ui.checkbox(&mut self.cfg.input.capslock_ijkl_layer, "CapsLock + I/J/K/L -> Arrows").changed();
            if ui.button(t!("+ Правило клавиши", "+ Add Key Remap", zh: "+ 添加改键规则")).clicked() {
                self.cfg.input.remaps.push(KeyRemapRule::default());
                self.dirty = true;
            }
            let mut rem_k = None;
            for (i, r) in self.cfg.input.remaps.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    self.dirty |= ui.checkbox(&mut r.enabled, "").changed();
                    ui.label("From:");
                    self.dirty |= ui.add(egui::TextEdit::singleline(&mut r.from).desired_width(110.0)).changed();
                    ui.label("To:");
                    self.dirty |= ui.add(egui::TextEdit::singleline(&mut r.to).desired_width(140.0)).changed();
                    ui.label("App:");
                    self.dirty |= ui.add(egui::TextEdit::singleline(&mut r.app_filter).desired_width(90.0)).changed();
                    if ui.button("X").clicked() {
                        rem_k = Some(i);
                    }
                });
            }
            if let Some(i) = rem_k {
                self.cfg.input.remaps.remove(i);
                self.dirty = true;
            }
        });
    }

    fn ui_backup(&mut self, ui: &mut egui::Ui) {
        ui.heading(t!("Шифрованный облачный бэкап и диагностика", "Encrypted Cloud Sync & Redacted Diagnostics", zh: "加密云端备份与隐私脱敏诊断包"));
        ui.separator();

        ui.label(t!("Обнаруженные облачные папки:", "Detected Cloud Sync Folders:", zh: "自动识别的本地云盘同步目录:"));
        for (name, path) in &self.detected_syncs {
            ui.horizontal(|ui| {
                ui.label(format!("{name}: {}", path.display()));
                if ui.button(t!("Выбрать", "Use Folder", zh: "设为目标目录")).clicked() {
                    self.cfg.backup.sync_dir = path.to_string_lossy().into_owned();
                    self.cfg.backup.provider = "sync_folder".into();
                    self.dirty = true;
                }
            });
        }
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.label(t!("Целевая папка:", "Target Sync Dir:", zh: "目标备份目录:"));
            self.dirty |= ui.text_edit_singleline(&mut self.cfg.backup.sync_dir).changed();
        });
        ui.horizontal(|ui| {
            ui.label(t!("Имя файла:", "Backup File:", zh: "备份文件名:"));
            ui.text_edit_singleline(&mut self.backup_file_name);
        });
        ui.horizontal(|ui| {
            ui.label(t!("Пароль AES-256-GCM:", "Passphrase (PBKDF2+AES-GCM):", zh: "加密口令 (PBKDF2 + AES-256-GCM):"));
            ui.add(egui::TextEdit::singleline(&mut self.passphrase).password(true));
        });
        ui.add_space(6.0);

        let target_dir = if self.cfg.backup.sync_dir.trim().is_empty() {
            config::data_dir().join("backups")
        } else {
            PathBuf::from(self.cfg.backup.sync_dir.trim())
        };
        let bak_path = target_dir.join(self.backup_file_name.trim());

        ui.horizontal(|ui| {
            if ui.button(t!("Экспорт .wrbak", "Export Encrypted .wrbak", zh: "导出加密备份 (.wrbak)")).clicked() {
                self.status = match backup::export_backup(&bak_path, &self.passphrase) {
                    Ok(sz) => format!("Exported {} bytes -> {}", sz, bak_path.display()),
                    Err(e) => format!("Export error: {e}"),
                };
            }
            if ui.button(t!("Импорт и восстановление .wrbak", "Import & Restore .wrbak", zh: "导入并还原 (.wrbak)")).clicked() {
                match backup::import_backup(&bak_path, &self.passphrase) {
                    Ok(snap) => {
                        self.cfg = config::load();
                        self.dirty = false;
                        self.status = format!("Restored cleanly! Pre-restore snapshot: {snap}");
                    }
                    Err(e) => self.status = format!("Import error: {e}"),
                }
            }
        });

        ui.separator();
        ui.label(t!("Пакет диагностики (.zip) — все токены, ключи API и пути пользователя скрыты:", "Diagnostic Bundle (.zip) — all API keys, tokens, emails, and usernames redacted:", zh: "一键导出故障诊断包 (.zip) —— 自动对所有 API 密钥、令牌与本机用户名脱敏:"));
        if ui.button(t!("Экспорт диаг. ZIP", "Export Redacted Diagnostic .zip", zh: "导出隐私脱敏诊断包 (.zip)")).clicked() {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let out = target_dir.join(format!("winrust-diagnostics-{ts}.zip"));
            self.status = match backup::export_diagnostics(&out) {
                Ok(p) => format!("Diagnostic zip written -> {}", p.display()),
                Err(e) => format!("Diagnostics error: {e}"),
            };
        }
    }
}

/// Launches the on-demand eframe Productivity Center window.
pub fn run() {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([920.0, 640.0])
            .with_min_inner_size([720.0, 480.0])
            .with_title("WinRust Productivity Center"),
        ..Default::default()
    };
    let _ = eframe::run_native("WinRust Productivity Center", opts, Box::new(|cc| Ok(Box::new(ProductivityApp::new(cc)))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_macros_replace_date_time_and_uuid() {
        let out = eval_sandbox_macros("D={date} T={time} U={uuid}");
        assert!(!out.contains("{date}"));
        assert!(!out.contains("{time}"));
        assert!(!out.contains("{uuid}"));
        assert!(out.starts_with("D=20"));
    }
}
