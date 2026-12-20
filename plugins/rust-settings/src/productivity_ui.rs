//! On-demand WinRust Productivity Center powered by `egui` / `eframe` (`MIT OR Apache-2.0`).
//! Designed in WinRust's native Fluent / Win11 aesthetic with calm layering, generous spacing,
//! tactile custom controls, and live config hot-reload. Only runs on `--productivity`.
use crate::backup;
use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, Rect, RichText, Stroke, Vec2};
use std::{
    collections::HashSet,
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
            Tab::Hotkeys => t!("Горячие клавиши", "Hotkey Matrix", zh: "快捷键矩阵"),
            Tab::SnapZones => t!("Зоны привязки", "SnapZones", zh: "分屏画布"),
            Tab::Workspaces => t!("Пространства", "Workspaces", zh: "工作区中心"),
            Tab::Expander => t!("Сниппеты", "Text Expander", zh: "文本扩展"),
            Tab::Input => t!("Жесты и ввод", "Gestures & Input", zh: "手势与改键"),
            Tab::Backup => t!("Бэкап и отладка", "Backup & Diagnostics", zh: "云备份与诊断"),
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Tab::Modules => t!(
                "Включение функций, профиль памяти поиска и системная интеграция",
                "Feature switches, search memory schedule, and shell hooks",
                zh: "按需开关核心生产力组件、设置搜索内存档位及右键菜单集成"
            ),
            Tab::Hotkeys => t!(
                "Единая карта глобальных сочетаний и проверка конфликтов в реальном времени",
                "Global shortcut bindings, Express takeovers, and live conflict detection",
                zh: "集中管理全局快捷键与系统接管选项，实时检测冲突绑定"
            ),
            Tab::SnapZones => t!(
                "Настройка пользовательских макетов привязки окон (Shift + перетаскивание)",
                "Visual 16:9 layout designer for Shift+Drag and Win+Alt+1..9 snapping",
                zh: "拖拽按住 Shift 或按下 Win+Alt+1..9 时生效的可视化分屏区域编辑器"
            ),
            Tab::Workspaces => t!(
                "Снимки открытых окон, восстановление одним нажатием и ярлыки на рабочий стол",
                "Capture open window layouts, restore whole setups, and create desktop shortcuts",
                zh: "捕获当前桌面应用布局快照，随时一键恢复工作环境或生成桌面快捷方式"
            ),
            Tab::Expander => t!(
                "Автозамена текста на базе Rhai с защитой от паролей и песочницей макросов",
                "Trigger-based text expansion with password manager safety and live macro preview",
                zh: "在日常输入中自动展开常用片段，内置密码管理器保护与宏实时测试沙盒"
            ),
            Tab::Input => t!(
                "Защита удалённого рабочего стола, опциональные жесты мыши и переназначение клавиш",
                "Remote desktop passthrough, opt-in mouse gestures (0 hooks when off), and key remaps",
                zh: "远程桌面防误触保护，以及未启用时零钩子、零开销的鼠标手势与分应用改键"
            ),
            Tab::Backup => t!(
                "Шифрованная синхронизация с облаком (.wrbak) и диагностика с удалением секретов",
                "AES-256-GCM cloud backups (.wrbak) and secret-redacted diagnostic bundles",
                zh: "基于 PBKDF2 + AES-256-GCM 的加密云盘同步与隐私脱敏诊断包导出"
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct ThemeTokens {
    light: bool,
    canvas_bg: Color32,
    sidebar_bg: Color32,
    card_bg: Color32,
    card_border: Color32,
    divider: Color32,
    control_bg: Color32,
    control_hover: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    accent_hover: Color32,
    on_accent: Color32,
    success: Color32,
    danger: Color32,
}

impl ThemeTokens {
    fn current() -> Self {
        let light = winrust_common::style::style().light();
        let p = winrust_common::style::pal();
        let mix = winrust_common::style::mix;
        let canvas_bg = color32(p.bg);
        let sidebar_bg = color32(mix(p.bg, p.text, if light { 0.03 } else { 0.025 }));
        let card_bg = if light {
            Color32::from_rgb(252, 252, 253)
        } else {
            color32(mix(p.bg, p.text, 0.05))
        };
        let card_border = color32(mix(p.bg, p.text, if light { 0.11 } else { 0.095 }));
        let divider = color32(mix(p.bg, p.text, 0.075));
        let control_bg = color32(mix(p.bg, p.text, if light { 0.06 } else { 0.085 }));
        let control_hover = color32(mix(p.bg, p.text, if light { 0.11 } else { 0.14 }));
        let accent = color32(p.accent);
        let accent_hover = color32(mix(p.accent, p.text, 0.14));
        Self {
            light,
            canvas_bg,
            sidebar_bg,
            card_bg,
            card_border,
            divider,
            control_bg,
            control_hover,
            text: color32(p.text),
            muted: color32(p.dim),
            accent,
            accent_hover,
            on_accent: color32(winrust_common::style::on_accent()),
            success: if light {
                Color32::from_rgb(22, 130, 68)
            } else {
                Color32::from_rgb(86, 204, 132)
            },
            danger: if light {
                Color32::from_rgb(192, 48, 56)
            } else {
                Color32::from_rgb(238, 104, 108)
            },
        }
    }
}

fn color32(c: u32) -> Color32 {
    Color32::from_rgb((c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8)
}

fn apply_winrust_theme(ctx: &egui::Context) {
    let t = ThemeTokens::current();
    let mut style = if t.light {
        egui::Style {
            visuals: egui::Visuals::light(),
            ..Default::default()
        }
    } else {
        egui::Style {
            visuals: egui::Visuals::dark(),
            ..Default::default()
        }
    };

    style.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(21.0));
    style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.5));
    style.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
    style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.8));
    style.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(12.5));

    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(40.0, 28.0);
    style.spacing.indent = 16.0;
    style.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 6.0,
        handle_min_length: 28.0,
        ..Default::default()
    };

    let v = &mut style.visuals;
    v.window_fill = t.canvas_bg;
    v.panel_fill = t.canvas_bg;
    v.extreme_bg_color = if t.light {
        Color32::from_rgb(245, 246, 248)
    } else {
        Color32::from_rgb(20, 22, 26)
    };
    v.faint_bg_color = t.control_bg;
    v.code_bg_color = t.control_bg;
    v.selection.bg_fill = t.accent.gamma_multiply(0.32);
    v.selection.stroke = Stroke::new(1.0_f32, t.accent);
    v.widgets.noninteractive.bg_fill = t.card_bg;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.divider);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    v.widgets.inactive.bg_fill = if t.light {
        Color32::from_rgb(246, 247, 250)
    } else {
        Color32::from_rgb(26, 29, 36)
    };
    v.widgets.inactive.weak_bg_fill = t.control_bg;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, color32(winrust_common::style::mix(
        winrust_common::style::pal().bg,
        winrust_common::style::pal().text,
        if t.light { 0.22 } else { 0.18 },
    )));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, t.text);
    v.widgets.inactive.corner_radius = CornerRadius::same(6);

    v.widgets.hovered.bg_fill = t.control_hover;
    v.widgets.hovered.weak_bg_fill = t.control_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, t.accent.gamma_multiply(0.55));
    v.widgets.hovered.fg_stroke = Stroke::new(1.2_f32, t.text);
    v.widgets.hovered.corner_radius = CornerRadius::same(6);

    v.widgets.active.bg_fill = t.accent.gamma_multiply(0.22);
    v.widgets.active.weak_bg_fill = t.accent.gamma_multiply(0.22);
    v.widgets.active.bg_stroke = Stroke::new(1.2_f32, t.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.2_f32, t.text);
    v.widgets.active.corner_radius = CornerRadius::same(6);

    ctx.set_style(style);
}

fn setup_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let prop_candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyh.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
    ];
    for path in prop_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data
                .insert("win_ui".to_owned(), egui::FontData::from_owned(bytes).into());
            defs.families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "win_ui".to_owned());
            defs.families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("win_ui".to_owned());
            break;
        }
    }
    if let Ok(mono) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        defs.font_data
            .insert("win_mono".to_owned(), egui::FontData::from_owned(mono).into());
        defs.families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "win_mono".to_owned());
    }
    ctx.set_fonts(defs);
}

// ---------- Reusable Fluent-native UI primitives ----------

fn section_caption(ui: &mut egui::Ui, t: ThemeTokens, title: &str) {
    ui.add_space(16.0);
    ui.label(RichText::new(title).size(12.5).strong().color(t.muted));
    ui.add_space(6.0);
}

fn card(ui: &mut egui::Ui, t: ThemeTokens, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(t.card_bg)
        .stroke(Stroke::new(1.0_f32, t.card_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(18, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui);
        });
}

fn row_divider(ui: &mut egui::Ui, t: ThemeTokens) {
    ui.add_space(4.0);
    let rect = ui.allocate_space(Vec2::new(ui.available_width(), 1.0)).1;
    ui.painter().rect_filled(rect, 0.0, t.divider);
    ui.add_space(4.0);
}

fn toggle_switch(ui: &mut egui::Ui, t: ThemeTokens, on: &mut bool) -> egui::Response {
    let desired = Vec2::new(40.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let how_on = ui.ctx().animate_bool_with_time(resp.id, *on, 0.14);
    let bg = if *on {
        if resp.hovered() { t.accent_hover } else { t.accent }
    } else if resp.hovered() {
        t.control_hover
    } else {
        t.control_bg
    };
    let border = if *on {
        Stroke::NONE
    } else {
        Stroke::new(1.0_f32, t.card_border)
    };
    ui.painter()
        .rect(rect, CornerRadius::same(11), bg, border, egui::StrokeKind::Inside);

    let r = 7.5;
    let cx = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), how_on);
    let knob_col = if *on { t.on_accent } else { t.muted };
    ui.painter()
        .circle_filled(egui::pos2(cx, rect.center().y), r, knob_col);
    resp
}

fn setting_row(
    ui: &mut egui::Ui,
    t: ThemeTokens,
    title: &str,
    subtitle: &str,
    right_w: f32,
    right_ui: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.set_min_height(38.0);
        let left_w = (ui.available_width() - right_w - 16.0).max(160.0);
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 0.0),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.add(egui::Label::new(RichText::new(title).size(13.5).color(t.text)).wrap());
                if !subtitle.is_empty() {
                    ui.add_space(1.0);
                    ui.add(egui::Label::new(RichText::new(subtitle).size(11.8).color(t.muted)).wrap());
                }
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            right_ui(ui);
        });
    });
}

fn toggle_row(ui: &mut egui::Ui, t: ThemeTokens, dirty: &mut bool, val: &mut bool, title: &str, subtitle: &str) {
    setting_row(ui, t, title, subtitle, 48.0, |ui| {
        if toggle_switch(ui, t, val).changed() {
            *dirty = true;
        }
    });
}

fn primary_button(ui: &mut egui::Ui, t: ThemeTokens, label: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).color(t.on_accent).strong())
        .fill(t.accent)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(0.0, 30.0));
    ui.add(btn)
}

fn subtle_button(ui: &mut egui::Ui, t: ThemeTokens, label: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).color(t.text))
        .fill(t.control_bg)
        .stroke(Stroke::new(1.0_f32, t.card_border))
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(0.0, 28.0));
    ui.add(btn)
}

fn danger_button(ui: &mut egui::Ui, t: ThemeTokens, label: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).color(t.danger))
        .fill(t.danger.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0_f32, t.danger.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(0.0, 28.0));
    ui.add(btn)
}

fn status_pill(ui: &mut egui::Ui, col: Color32, text: &str) {
    egui::Frame::new()
        .fill(col.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0_f32, col.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(col).strong());
        });
}

fn segmented_choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    t: ThemeTokens,
    cur: &mut T,
    opts: &[(T, &str)],
) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(t.control_bg)
        .stroke(Stroke::new(1.0_f32, t.card_border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &(val, lbl) in opts {
                    let on = *cur == val;
                    let fill = if on { t.accent } else { Color32::TRANSPARENT };
                    let fg = if on { t.on_accent } else { t.text };
                    let btn = egui::Button::new(RichText::new(lbl).size(12.2).color(fg))
                        .fill(fill)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::new(0.0, 24.0));
                    if ui.add(btn).clicked() && !on {
                        *cur = val;
                        changed = true;
                    }
                }
            });
        });
    changed
}

fn tag_chips(
    ui: &mut egui::Ui,
    t: ThemeTokens,
    items: &mut Vec<String>,
    draft: &mut String,
    hint: &str,
) -> bool {
    let mut changed = false;
    let mut remove_idx = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for (i, item) in items.iter().enumerate() {
            egui::Frame::new()
                .fill(t.control_bg)
                .stroke(Stroke::new(1.0_f32, t.card_border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(item).size(12.0).color(t.text));
                        if ui
                            .add(
                                egui::Button::new(RichText::new("×").size(12.0).color(t.muted))
                                    .frame(false)
                                    .min_size(Vec2::new(14.0, 14.0)),
                            )
                            .clicked()
                        {
                            remove_idx = Some(i);
                        }
                    });
                });
        }
    });
    if let Some(i) = remove_idx {
        items.remove(i);
        changed = true;
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(draft)
                .desired_width(210.0)
                .hint_text(hint),
        );
        let add_clicked = subtle_button(ui, t, t!("+ 添加", "+ Add", zh: "+ 添加")).clicked();
        let enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (add_clicked || enter_pressed) && !draft.trim().is_empty() {
            let val = draft.trim().to_string();
            if !items.iter().any(|x| x.eq_ignore_ascii_case(&val)) {
                items.push(val);
                changed = true;
            }
            draft.clear();
        }
    });
    changed
}

fn empty_state(ui: &mut egui::Ui, t: ThemeTokens, title: &str, desc: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(16.0);
        ui.label(RichText::new(title).size(14.0).strong().color(t.text));
        ui.add_space(4.0);
        ui.label(RichText::new(desc).size(12.2).color(t.muted));
        ui.add_space(16.0);
    });
}

fn nav_item(ui: &mut egui::Ui, t: ThemeTokens, selected: bool, label: &str, badge: Option<Color32>) -> egui::Response {
    let desired = Vec2::new(ui.available_width(), 36.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let bg = if selected {
        t.control_bg
    } else if resp.hovered() {
        t.control_bg.gamma_multiply(0.55)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    if selected {
        let ind = Rect::from_min_max(
            egui::pos2(rect.left() + 2.0, rect.top() + 8.0),
            egui::pos2(rect.left() + 5.0, rect.bottom() - 8.0),
        );
        ui.painter().rect_filled(ind, CornerRadius::same(2), t.accent);
    }
    let text_col = if selected { t.text } else { t.muted };
    ui.painter().text(
        egui::pos2(rect.left() + 16.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        text_col,
    );
    if let Some(bc) = badge {
        ui.painter()
            .circle_filled(egui::pos2(rect.right() - 14.0, rect.center().y), 4.0, bc);
    }
    resp
}

// ---------- Helpers & Sandbox ----------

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

// ---------- App State ----------

pub struct ProductivityApp {
    tab: Tab,
    cfg: Config,
    dirty: bool,
    frame_styled: bool,
    status: String,
    status_err: bool,
    selected_zone: usize,
    ws_capture_name: String,
    sandbox_input: String,
    passphrase: String,
    backup_file_name: String,
    detected_syncs: Vec<(String, PathBuf)>,
    new_excluded_proc: String,
    new_remote_proc: String,
    new_bypass_proc: String,
    new_search_pin: String,
    search_pins: Vec<String>,
}

impl ProductivityApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        apply_winrust_theme(&cc.egui_ctx);
        let cfg = config::load();
        let detected_syncs = backup::detect_sync_dirs();
        let search_pins = winrust_common::search::pins();
        Self {
            tab: Tab::Modules,
            cfg,
            dirty: false,
            frame_styled: false,
            status: String::new(),
            status_err: false,
            selected_zone: 0,
            ws_capture_name: "Work".into(),
            sandbox_input: "Date: {date} | Time: {time} | ID: {uuid}".into(),
            passphrase: String::new(),
            backup_file_name: "winrust-settings.wrbak".into(),
            detected_syncs,
            new_excluded_proc: String::new(),
            new_remote_proc: String::new(),
            new_bypass_proc: String::new(),
            new_search_pin: String::new(),
            search_pins,
        }
    }

    fn set_ok(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_err = false;
    }

    fn set_err(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_err = true;
    }

    fn save_now(&mut self) {
        match config::save(&self.cfg) {
            Ok(()) => {
                self.dirty = false;
                self.set_ok(t!("已保存并热生效", "Saved & applied live", zh: "已保存并热生效"));
            }
            Err(e) => self.set_err(format!("Error: {e}")),
        }
    }
}

fn apply_native_win11_frame(title: &str) {
    unsafe {
        use windows_sys::Win32::{
            Graphics::Dwm::DwmSetWindowAttribute,
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::{FindWindowW, ICON_BIG, ICON_SMALL, LoadIconW, SendMessageW, WM_SETICON},
        };
        let wtitle: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = FindWindowW(std::ptr::null(), wtitle.as_ptr());
        if hwnd.is_null() {
            return;
        }
        let p = winrust_common::style::pal();
        let set = |attr: u32, v: u32| {
            let _ = DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as _, 4);
        };
        set(20, !winrust_common::style::style().light() as u32);
        set(35, winrust_common::style::mix(p.bg, p.text, 0.03));
        set(36, p.text);
        set(34, winrust_common::style::mix(p.bg, p.text, 0.1));
        set(33, if winrust_common::style::style().square() { 1 } else { 2 });

        let hi = GetModuleHandleW(std::ptr::null());
        let ic = LoadIconW(hi, 1 as _);
        if !ic.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, ic as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, ic as isize);
        }
    }
}

impl eframe::App for ProductivityApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.frame_styled {
            self.frame_styled = true;
            apply_native_win11_frame("WinRust Productivity Center");
        }
        let t = ThemeTokens::current();
        let conflicts = config::detect_hotkey_conflicts(&self.cfg.hotkeys);

        egui::SidePanel::left("nav_sidebar")
            .resizable(false)
            .exact_width(228.0)
            .frame(
                egui::Frame::new()
                    .fill(t.sidebar_bg)
                    .stroke(Stroke::NONE)
                    .inner_margin(Margin::symmetric(14, 18)),
            )
            .show(ctx, |ui| {
                // Brand title
                ui.add_space(4.0);
                ui.label(RichText::new("WinRust").size(18.0).strong().color(t.text));
                ui.label(
                    RichText::new(t!("Центр продуктивности", "Productivity Center", zh: "效率套件中心"))
                        .size(12.0)
                        .color(t.muted),
                );
                ui.add_space(18.0);

                // Navigation list
                for &tab in Tab::all() {
                    let badge = if tab == Tab::Hotkeys && !conflicts.is_empty() {
                        Some(t.danger)
                    } else {
                        None
                    };
                    if nav_item(ui, t, self.tab == tab, tab.label(), badge).clicked() {
                        self.tab = tab;
                    }
                    ui.add_space(3.0);
                }

                // Bottom pinned footer
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.set_min_width(ui.available_width());
                    if !self.status.is_empty() {
                        ui.add_space(6.0);
                        let col = if self.status_err { t.danger } else { t.success };
                        ui.add(egui::Label::new(RichText::new(&self.status).size(11.5).color(col)).wrap());
                    }
                    if subtle_button(ui, t, t!("Сбросить по умолчанию", "Reset Defaults", zh: "恢复默认设置"))
                        .on_hover_text(t!("Восстановить исходную конфигурацию", "Restore factory defaults", zh: "恢复所有默认配置项（需点击保存生效）"))
                        .clicked()
                    {
                        self.cfg = Config::default();
                        self.dirty = true;
                        self.set_ok(t!("Сброшено (нажмите Сохранить)", "Reset pending save", zh: "已恢复默认，请点击保存生效"));
                    }
                    ui.add_space(6.0);
                    let save_txt = if self.dirty {
                        t!("Сохранить изменения *", "Save & Apply *", zh: "保存并应用 *")
                    } else {
                        t!("Сохранить и применить", "Save & Apply", zh: "保存并应用")
                    };
                    let save_btn = egui::Button::new(RichText::new(save_txt).color(t.on_accent).strong())
                        .fill(if self.dirty { t.accent } else { t.accent.gamma_multiply(0.85) })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(ui.available_width(), 34.0));
                    if ui.add(save_btn).clicked() {
                        self.save_now();
                    }
                    ui.add_space(10.0);
                    let div = ui.allocate_space(Vec2::new(ui.available_width(), 1.0)).1;
                    ui.painter().rect_filled(div, 0.0, t.divider);
                });
            });

        // Right edge subtle separator next to sidebar
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(t.canvas_bg)
                    .inner_margin(Margin::symmetric(24, 20)),
            )
            .show(ctx, |ui| {
                // Draw hairline separating sidebar and canvas
                let sr = ui.max_rect();
                ui.painter().line_segment(
                    [egui::pos2(sr.left() - 24.0, sr.top() - 20.0), egui::pos2(sr.left() - 24.0, sr.bottom() + 20.0)],
                    Stroke::new(1.0_f32, t.divider),
                );

                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let content_w = ui.available_width().min(860.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(content_w, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            // Consistent page header across all tabs
                            ui.label(RichText::new(self.tab.label()).size(21.0).strong().color(t.text));
                            ui.add_space(3.0);
                            ui.add(egui::Label::new(RichText::new(self.tab.subtitle()).size(12.5).color(t.muted)).wrap());
                            ui.add_space(6.0);

                            match self.tab {
                                Tab::Modules => self.ui_modules(ui, t),
                                Tab::Hotkeys => self.ui_hotkeys(ui, t, &conflicts),
                                Tab::SnapZones => self.ui_snapzones(ui, t),
                                Tab::Workspaces => self.ui_workspaces(ui, t),
                                Tab::Expander => self.ui_expander(ui, t),
                                Tab::Input => self.ui_input(ui, t),
                                Tab::Backup => self.ui_backup(ui, t),
                            }
                            ui.add_space(28.0);
                        },
                    );
                });
            });
    }
}

// ---------- Individual Tabs ----------

impl ProductivityApp {
    fn ui_modules(&mut self, ui: &mut egui::Ui, t: ThemeTokens) {
        section_caption(ui, t, t!("Буфер обмена", "Clipboard History", zh: "剪贴板历史"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.clipboard.enabled,
                t!("Постоянный журнал буфера", "Persistent clipboard history", zh: "启用持久化剪贴板历史"),
                t!(
                    "Сохраняет текст, изображения PNG, RTF, HTML и цветовые коды (#HEX)",
                    "Records text, PNG images, RTF, HTML, and #HEX color swatches",
                    zh: "自动保存文本、PNG 图片、RTF/HTML 富文本、文件路径与颜色卡片"
                ),
            );
            row_divider(ui, t);
            setting_row(
                ui,
                t,
                t!("Ёмкость хранилища и шифрование", "Retention limits & encryption", zh: "容量上限与本地加密"),
                t!(
                    "Ограничение количества записей, объёма блобов и защиты DPAPI",
                    "Cap stored entries, total disk size, and protect blobs with Windows DPAPI",
                    zh: "控制历史条目与磁盘占用上限，可选通过 Windows DPAPI 加密保护"
                ),
                330.0,
                |ui| {
                    let dpapi_on = self.cfg.clipboard.dpapi_encrypt;
                    let dpapi_btn = egui::Button::new(RichText::new("DPAPI").size(12.0).color(if dpapi_on { t.on_accent } else { t.muted }))
                        .fill(if dpapi_on { t.accent } else { t.control_bg })
                        .stroke(if dpapi_on { Stroke::NONE } else { Stroke::new(1.0_f32, t.card_border) })
                        .corner_radius(CornerRadius::same(12))
                        .min_size(Vec2::new(56.0, 24.0));
                    if ui.add(dpapi_btn).clicked() {
                        self.cfg.clipboard.dpapi_encrypt = !self.cfg.clipboard.dpapi_encrypt;
                        self.dirty = true;
                    }
                    ui.label(RichText::new("MB").size(12.0).color(t.muted));
                    self.dirty |= ui
                        .add(egui::DragValue::new(&mut self.cfg.clipboard.max_blob_mb).range(10..=2000))
                        .changed();
                    ui.label(RichText::new(t!("Зап.", "Max", zh: "条")).size(12.0).color(t.muted));
                    self.dirty |= ui
                        .add(egui::DragValue::new(&mut self.cfg.clipboard.max_items).range(50..=5000))
                        .changed();
                },
            );
            row_divider(ui, t);
            ui.add_space(4.0);
            ui.label(RichText::new(t!("Исключённые процессы (не записываются):", "Privacy exclusions (skipped processes):", zh: "隐私屏蔽进程（以下进程内容不会被剪贴板记录）：")).size(12.5).color(t.muted));
            ui.add_space(6.0);
            self.dirty |= tag_chips(
                ui,
                t,
                &mut self.cfg.clipboard.excluded_processes,
                &mut self.new_excluded_proc,
                t!("напр. keepassxc.exe", "e.g. keepassxc.exe", zh: "例如 keepassxc.exe"),
            );
        });

        section_caption(ui, t, t!("Снимки экрана и OCR", "Screen Capture & OCR", zh: "截图、贴图与离线 OCR"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.capture.enabled,
                t!("Модуль rust-capture (F1 / Shift+F1 / F3)", "Enable rust-capture (F1 / Shift+F1 / F3)", zh: "启用独立按需截图与贴图 (F1 / Shift+F1 / F3)"),
                t!("Скриншот области, аннотации, закрепление окна F3 и OCR", "Region capture, markup tools, F3 pins, scrolling capture, and offline OCR", zh: "支持区域截图、矢量标注、置顶缩放贴图及长截图"),
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.capture.auto_copy,
                t!("Автокопирование в буфер", "Copy captures automatically", zh: "截图确认后自动复制到剪贴板"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.capture.auto_save,
                t!("Автосохранение файлов", "Auto-save captures to disk", zh: "同时自动保存到本地图片文件夹"),
                "",
            );
            row_divider(ui, t);
            setting_row(
                ui,
                t,
                t!("Движок распознавания текста", "OCR recognition backend", zh: "离线 OCR 识别引擎"),
                t!("WinRT работает из коробки без загрузки доп. моделей", "WinRT uses built-in Windows OCR without extra downloads", zh: "WinRT 直接调用系统内置离线组件，无需额外下载模型"),
                170.0,
                |ui| {
                    let mut cur = if self.cfg.capture.ocr_backend == "rapidocr" { 1 } else { 0 };
                    if segmented_choice(ui, t, &mut cur, &[(0, "WinRT"), (1, "RapidOCR")]) {
                        self.cfg.capture.ocr_backend = if cur == 1 { "rapidocr" } else { "winrt" }.into();
                        self.dirty = true;
                    }
                },
            );
        });

        section_caption(ui, t, t!("Поиск rust-search", "Search Engine (rust-search)", zh: "极速文件搜索 (rust-search)"));
        card(ui, t, |ui| {
            setting_row(
                ui,
                t,
                t!("Профиль памяти", "Memory profile", zh: "三级内存调度档位"),
                t!(
                    "Выберите баланс между мгновенным откликом и экономией RAM при простое",
                    "Trade off instant response against standby memory usage",
                    zh: "极速档常驻内存；平衡档闲置自动收缩工作集；睡眠档空闲释放资源"
                ),
                290.0,
                |ui| {
                    let mut tier = match self.cfg.search.memory_tier.as_str() {
                        "fast" => 0,
                        "sleep" => 2,
                        _ => 1,
                    };
                    if segmented_choice(
                        ui,
                        t,
                        &mut tier,
                        &[
                            (0, t!("Быстрый", "Fast", zh: "极速常驻")),
                            (1, t!("Баланс", "Balanced", zh: "平衡模式")),
                            (2, t!("Сон", "Sleep", zh: "深度睡眠")),
                        ],
                    ) {
                        self.cfg.search.memory_tier = ["fast", "balanced", "sleep"][tier].into();
                        self.dirty = true;
                    }
                },
            );
            row_divider(ui, t);
            setting_row(
                ui,
                t,
                t!("Порог сжатия памяти при простое", "Idle working-set trim delay", zh: "空闲自动压缩工作集阈值"),
                t!("Через сколько секунд простоя сжимать память индекса (Balanced/Sleep)", "Seconds of idle before trimming search working set", zh: "闲置多少秒后自动释放非活跃索引内存"),
                110.0,
                |ui| {
                    self.dirty |= ui
                        .add(egui::DragValue::new(&mut self.cfg.search.idle_trim_sec).range(30..=3600).suffix(" s"))
                        .changed();
                },
            );
            row_divider(ui, t);
            setting_row(
                ui,
                t,
                t!("Порог перехода в глубокий сон", "Deep-sleep eviction delay", zh: "深度睡眠释放阈值"),
                t!("Через сколько секунд простоя выгружать индекс в режиме «Сон»", "Seconds of idle before dropping in-memory index in Sleep mode", zh: "“深度睡眠”模式下闲置多少秒后卸载内存索引"),
                110.0,
                |ui| {
                    self.dirty |= ui
                        .add(egui::DragValue::new(&mut self.cfg.search.idle_sleep_sec).range(60..=7200).suffix(" s"))
                        .changed();
                },
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.search.enable_pinyin,
                t!("Поиск по инициалам пиньинь", "Pinyin initials matching", zh: "中文汉字拼音首字母模糊匹配"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.search.enable_bookmarks,
                t!("Закладки браузера и пространства (bm: / ws:)", "Browser bookmarks & workspaces (bm: / ws:)", zh: "整合浏览器书签 (bm:) 与工作区检索 (ws:)"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.search.mcp_enabled,
                t!("MCP сервер только для чтения (--mcp)", "Read-only MCP stdio server (--mcp)", zh: "允许通过只读 MCP 接口供 AI 客户端检索文件"),
                "",
            );
            row_divider(ui, t);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Закреплённые результаты поиска", "Pinned Search Results", zh: "置顶搜索结果 (search-pins.txt)")).size(13.0).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if subtle_button(ui, t, t!("+ Закрепить", "+ Pin", zh: "+ 添加置顶")).clicked() {
                        let candidate = self.new_search_pin.trim().to_string();
                        if !candidate.is_empty() {
                            if !winrust_common::search::is_pinned(&self.search_pins, &candidate) {
                                match winrust_common::search::toggle_pin(&candidate) {
                                    Ok(_) => {
                                        self.search_pins = winrust_common::search::pins();
                                        self.new_search_pin.clear();
                                        self.set_ok(t!("Путь закреплён в поиске", "Pinned to search results", zh: "已添加到搜索置顶列表"));
                                    }
                                    Err(e) => self.set_err(format!("Pin error: {e}")),
                                }
                            } else {
                                self.new_search_pin.clear();
                            }
                        }
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_search_pin)
                            .desired_width(240.0)
                            .hint_text(t!("Путь к файлу / папке", "C:\\Path\\To\\AppOrFolder", zh: "输入程序/文件/目录完整路径")),
                    );
                });
            });
            ui.add_space(6.0);
            if self.search_pins.is_empty() {
                ui.label(RichText::new(t!("Закреплённых путей пока нет.", "No pinned search paths yet.", zh: "暂无置顶搜索结果，可在搜索框右键置顶或在此处添加。")).size(12.0).color(t.muted));
            } else {
                let mut unpin_target = None;
                for pin in &self.search_pins {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(pin).size(12.0).monospace().color(t.muted));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, t, "×").clicked() {
                                unpin_target = Some(pin.clone());
                            }
                        });
                    });
                }
                if let Some(target) = unpin_target {
                    match winrust_common::search::toggle_pin(&target) {
                        Ok(_) => {
                            self.search_pins = winrust_common::search::pins();
                            self.set_ok(t!("Закрепление снято", "Unpinned search path", zh: "已取消该路径置顶"));
                        }
                        Err(e) => self.set_err(format!("Unpin error: {e}")),
                    }
                }
            }
        });

        section_caption(ui, t, t!("Быстрый просмотр, окна и разблокировка", "QuickLook, Window Suite & Locksmith", zh: "快速预览、窗口增强与文件解锁"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.quicklook.enabled,
                t!("Быстрый просмотр QuickLook (Пробел)", "QuickLook preview (Space)", zh: "启用空格秒开文件预览 (QuickLook)"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.quicklook.hook_native_explorer,
                t!("Пробел в стандартном Проводнике и на рабочем столе", "Hook Spacebar in Windows Explorer & Desktop", zh: "接管原生 Windows 资源管理器与桌面的空格键预览"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.dialog_assistant.enabled,
                t!("Помощник диалогов сохранения / открытия (Ctrl+G)", "Dialog Jump Bar (#32770 + Ctrl+G)", zh: "打开/保存对话框路径跳转助手（自动保存文件名防覆盖）"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.window_kit.enhanced_alt_tab,
                t!("Поиск и переход 1-9 в Alt+Tab", "Searchable Alt+Tab with 1-9 jump", zh: "增强 Alt+Tab（直接打字拼音筛选、1-9 直达、W 关闭、Ctrl+Tab 跨桌面）"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.window_kit.same_app_alt_tilde,
                t!("Переключение окон одного приложения (Alt+`)", "Same-app switcher (Alt+`)", zh: "独立 Alt+` 同应用窗口切换（支持 UWP/AUMID 识别）"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.window_kit.focus_border_enabled,
                t!("Акцентная рамка активного окна (Win11)", "Focus border highlight (Win11)", zh: "为当前活动窗口绘制系统强调色边框（Win11）"),
                "",
            );
            row_divider(ui, t);
            let registered = winrust_common::locksmith::explorer_context_menu_registered();
            setting_row(
                ui,
                t,
                t!("Меню «Разблокировать файл» (File Locksmith)", "Explorer 'Unlock with WinRust' menu", zh: "右键“解除文件占用 (File Locksmith)”菜单"),
                t!(
                    "Добавляет пункт в контекстное меню HKCU (без прав администратора)",
                    "Registered under HKCU context menu cleanly and reversibly",
                    zh: "注册到当前用户 HKCU 右键菜单，可随时一键卸载清理"
                ),
                210.0,
                |ui| {
                    let act_lbl = if registered {
                        t!("Убрать меню", "Unregister", zh: "卸载菜单")
                    } else {
                        t!("Добавить в меню", "Register", zh: "注册菜单")
                    };
                    if subtle_button(ui, t, act_lbl).clicked() {
                        if registered {
                            winrust_common::locksmith::unregister_explorer_context_menu();
                            self.set_ok(t!("Пункт меню удалён", "Context menu removed", zh: "已移除右键文件解锁菜单"));
                        } else if let Some(tm) = find_plugin_exe("rtaskmgr.exe", "rtaskmgr-win32") {
                            if winrust_common::locksmith::register_explorer_context_menu(&tm) {
                                self.set_ok(t!("Пункт меню добавлен", "Context menu registered", zh: "已注册右键文件解锁菜单"));
                            }
                        } else {
                            self.set_err("rtaskmgr.exe not found");
                        }
                    }
                    if registered {
                        status_pill(ui, t.success, t!("Вкл.", "Registered", zh: "已注册"));
                    } else {
                        status_pill(ui, t.muted, t!("Откл.", "Not set", zh: "未注册"));
                    }
                },
            );
        });

        section_caption(ui, t, t!("Набор утилит WinTools Suite", "WinTools Suite (Lightweight Accessories)", zh: "WinTools 轻量化系统配件套件"));
        card(ui, t, |ui| {
            let wintools_exe = find_plugin_exe("wintools.exe", "wintools");
            setting_row(
                ui,
                t,
                t!("Модуль WinTools (wintools.exe)", "WinTools binary status", zh: "WinTools 集成组件状态"),
                t!(
                    "Быстрая замена блокнота, калькулятора, реестра, журналов, устройств, дисков и плеера",
                    "Fast native Win32 replacements for Notepad, Calc, Regedit, Events, Devices, Disks & Media Player",
                    zh: "纯原生 Win32 轻量工具组（支持独立启动：记事本、计算器、注册表、事件、设备、磁盘、播放器）"
                ),
                120.0,
                |ui| {
                    if wintools_exe.is_some() {
                        status_pill(ui, t.success, t!("Установлен", "Installed", zh: "已就绪"));
                    } else {
                        status_pill(ui, t.muted, t!("Не найден", "Not found", zh: "未检测到"));
                    }
                },
            );
            row_divider(ui, t);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                let tools: [(&str, &str); 7] = [
                    ("notepad", t!("Блокнот", "Notepad", zh: "记事本")),
                    ("calc", t!("Калькулятор", "Calc", zh: "计算器")),
                    ("regedit", t!("Реестр", "Regedit", zh: "注册表")),
                    ("events", t!("События", "Events", zh: "事件查看")),
                    ("devices", t!("Устройства", "Devices", zh: "设备管理")),
                    ("disks", t!("Диски", "Disks", zh: "磁盘分析")),
                    ("player", t!("Плеер", "Player", zh: "播放器")),
                ];
                for (arg, label) in tools {
                    if ui
                        .add_enabled(
                            wintools_exe.is_some(),
                            egui::Button::new(RichText::new(label).color(t.text))
                                .fill(t.control_bg)
                                .stroke(Stroke::new(1.0_f32, t.card_border))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(Vec2::new(0.0, 28.0)),
                        )
                        .clicked()
                    {
                        if let Some(ref exe) = wintools_exe {
                            match Command::new(exe)
                                .arg(arg)
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .spawn()
                            {
                                Ok(_) => self.set_ok(format!("Launched wintools {arg}")),
                                Err(e) => self.set_err(format!("Launch wintools {arg} failed: {e}")),
                            }
                        }
                    }
                }
            });
        });
    }

    fn ui_hotkeys(&mut self, ui: &mut egui::Ui, t: ThemeTokens, conflicts: &[(String, String, String)]) {
        if !conflicts.is_empty() {
            ui.add_space(12.0);
            egui::Frame::new()
                .fill(t.danger.gamma_multiply(0.12))
                .stroke(Stroke::new(1.0_f32, t.danger.gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new(t!(
                            "Обнаружены конфликты горячих клавиш:",
                            "Hotkey conflicts detected:",
                            zh: "检测到重复或冲突的快捷键绑定："
                        ))
                        .strong()
                        .color(t.danger),
                    );
                    for (a, b, hk) in conflicts {
                        ui.label(RichText::new(format!("• {hk}  ({a} / {b})")).size(12.2).color(t.text));
                    }
                });
        }

        let conflict_names: HashSet<&str> = conflicts
            .iter()
            .flat_map(|(a, b, _)| [a.as_str(), b.as_str()])
            .collect();

        section_caption(ui, t, t!("Режим Express (замена системных сочетаний)", "Express Mode Takeovers", zh: "极速替代模式（可选接管系统快捷键）"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.hotkeys.takeover_win_v_in_express,
                t!("Перехватывать Win+V вместо панели Windows", "Take over Win+V when Explorer runs", zh: "即使原生资源管理器正在运行，也由 WinRust 接管 Win+V"),
                t!("Иначе по умолчанию используется Alt+V, не конфликтующий с системой", "Default keeps system Win+V untouched and binds Alt+V", zh: "默认不开启时保留系统快捷键，使用 Alt+V 打开剪贴板历史"),
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.hotkeys.takeover_win_shift_s_in_express,
                t!("Перехватывать Win+Shift+S вместо Ножниц", "Take over Win+Shift+S when Explorer runs", zh: "即使原生资源管理器正在运行，也由 rust-capture 接管 Win+Shift+S"),
                t!("Иначе по умолчанию используется F1 и Shift+F1", "Default keeps system Snipping Tool untouched and binds F1", zh: "默认不开启时保留系统截图工具，使用 F1 触发截图"),
            );
        });

        section_caption(ui, t, t!("Привязка горячих клавиш", "Global Shortcut Bindings", zh: "全局功能快捷键映射"));
        card(ui, t, |ui| {
            let hk = &mut self.cfg.hotkeys;
            let mut rows: [(&str, &str, &str, &mut String); 11] = [
                ("clipboard_open", t!("Открыть буфер обмена", "Open Clipboard History", zh: "打开剪贴板历史"), t!("Показывает окно поиска и истории", "Opens searchable clipboard history popup", zh: "唤出支持搜索与色卡的剪贴板历史窗口"), &mut hk.clipboard_open),
                ("open_terminal", t!("Открыть терминал", "Open Terminal", zh: "打开终端"), t!("Запускает Windows Terminal или консоль в папке", "Launches Windows Terminal or the console", zh: "唤出 Windows Terminal 或控制台终端"), &mut hk.open_terminal),
                ("capture_region", t!("Снимок области", "Capture Region", zh: "区域截图"), t!("Выбор окна или области на экране", "Interactive screen capture and annotations", zh: "开始框选区域并支持矢量标注"), &mut hk.capture_region),
                ("capture_repeat", t!("Повторить область снимка", "Repeat Last Capture", zh: "重复上次区域截图"), t!("Сразу снимает последнюю сохранённую область", "Captures previous coordinates immediately", zh: "按上一次截取的屏幕坐标快速截屏"), &mut hk.capture_repeat),
                ("pin_clipboard", t!("Закрепить буфер (F3)", "Pin Clipboard on Screen", zh: "剪贴板贴图 (F3)"), t!("Превращает текст/картинку из буфера в окно поверх всех", "Floats current clipboard image or text on top", zh: "将当前剪贴板中的图片或文本置顶悬浮显示"), &mut hk.pin_clipboard),
                ("search_open", t!("Быстрый запуск и поиск", "Open Search Launcher", zh: "打开极速启动搜索"), t!("Поиск файлов, закладок bm: и контента", "Files, bm: bookmarks, content:, calculator", zh: "检索文件、书签 bm:、内容 content: 及工作区 ws:"), &mut hk.search_open),
                ("same_app_switch", t!("Окна одного приложения", "Same-App Window Switch", zh: "同应用窗口切换"), t!("Циклический выбор только среди окон активного ПО", "Cycle windows belonging to current app", zh: "仅在当前前台应用的多开窗口间快速切换"), &mut hk.same_app_switch),
                ("tile_windows", t!("Разложить окна плиткой", "Tile Open Windows", zh: "一键平铺所有窗口"), t!("Упорядочивает видимые окна на экране", "Arranges visible windows side by side", zh: "自动将当前桌面窗口整齐平铺排布"), &mut hk.tile_windows),
                ("taskmgr_restore", t!("Восстановить Диспетчер задач", "Restore Task Manager", zh: "唤醒任务管理器"), t!("Аварийный вызов rtaskmgr поверх зависших окон", "Emergency shortcut to bring up Task Manager", zh: "全局紧急调出 WinRust 任务管理器"), &mut hk.taskmgr_restore),
                ("dialog_jump", t!("Переход в диалоге файлов", "File Dialog Quick Jump", zh: "文件对话框目录跳"), t!("Поиск папок в стандартных окнах Открыть/Сохранить", "Opens DIR_ONLY jump inside #32770 dialogs", zh: "在打开/保存对话框中呼出文件夹极速搜索"), &mut hk.dialog_jump),
                ("remote_unstuck", t!("Сброс залипших модификаторов", "Unstick Modifier Keys", zh: "一键重置卡键状态"), t!("Также срабатывает при двойном нажатии правого Ctrl", "Force-releases Shift/Ctrl/Alt/Win keys", zh: "强制抬起卡死的 Ctrl/Alt/Shift/Win（也支持双击右 Ctrl）"), &mut hk.remote_unstuck),
            ];
            let len = rows.len();
            for (idx, (key_id, title, sub, val)) in rows.iter_mut().enumerate() {
                let is_conflict = conflict_names.contains(*key_id);
                setting_row(ui, t, title, sub, 190.0, |ui| {
                    let mut edit = egui::TextEdit::singleline(*val)
                        .desired_width(160.0)
                        .font(egui::TextStyle::Monospace);
                    if is_conflict {
                        edit = edit.text_color(t.danger);
                    }
                    if ui.add(edit).changed() {
                        self.dirty = true;
                    }
                });
                if idx + 1 < len {
                    row_divider(ui, t);
                }
            }
        });
    }

    fn ui_snapzones(&mut self, ui: &mut egui::Ui, t: ThemeTokens) {
        if self.cfg.window_kit.layouts.is_empty() {
            self.cfg.window_kit.layouts = config::default_snap_layouts();
        }
        let count = self.cfg.window_kit.layouts.len();
        if self.cfg.window_kit.active_layout >= count {
            self.cfg.window_kit.active_layout = 0;
        }

        section_caption(ui, t, t!("Режим SnapZones", "SnapZones Behavior", zh: "SnapZones 分屏开关"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.window_kit.snap_zones_enabled,
                t!("Включить зоны привязки (Shift + перетаскивание)", "Enable SnapZones (Shift+Drag / Win+Alt+1..9)", zh: "启用自定义分屏布局（拖动窗口时按住 Shift 或按下 Win+Alt+1..9）"),
                t!("Удерживайте Ctrl, чтобы объединить несколько зон при перетаскивании", "Hold Ctrl while dragging across zones to span multiple regions", zh: "拖动时同时按住 Ctrl 可跨越并合并多个相邻分屏区域"),
            );
        });

        section_caption(ui, t, t!("Макет и визуальный редактор 16:9", "Layout Picker & 16:9 Canvas", zh: "布局选择与 1:1 可视化编辑器"));
        card(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for i in 0..count {
                    let on = self.cfg.window_kit.active_layout == i;
                    let name = &self.cfg.window_kit.layouts[i].name;
                    let btn = egui::Button::new(RichText::new(name).size(12.5).color(if on { t.on_accent } else { t.text }))
                        .fill(if on { t.accent } else { t.control_bg })
                        .stroke(if on { Stroke::NONE } else { Stroke::new(1.0_f32, t.card_border) })
                        .corner_radius(CornerRadius::same(14))
                        .min_size(Vec2::new(0.0, 28.0));
                    if ui.add(btn).clicked() {
                        self.cfg.window_kit.active_layout = i;
                        self.selected_zone = 0;
                        self.dirty = true;
                    }
                }
                if subtle_button(ui, t, t!("+ Новый макет", "+ New Layout", zh: "+ 新建布局")).clicked() {
                    self.cfg.window_kit.layouts.push(SnapLayout::default());
                    self.cfg.window_kit.active_layout = self.cfg.window_kit.layouts.len() - 1;
                    self.selected_zone = 0;
                    self.dirty = true;
                }
            });

            ui.add_space(12.0);

            let active = self.cfg.window_kit.active_layout;
            let layout = &mut self.cfg.window_kit.layouts[active];
            if self.selected_zone >= layout.zones.len() {
                self.selected_zone = 0;
            }

            // 16:9 Interactive Monitor Canvas
            let canvas_w = ui.available_width().min(660.0);
            let canvas_h = canvas_w * 9.0 / 16.0;
            let (canvas_rect, resp) =
                ui.allocate_exact_size(Vec2::new(canvas_w, canvas_h), egui::Sense::click_and_drag());
            let painter = ui.painter_at(canvas_rect);
            let monitor_bg = if t.light {
                Color32::from_rgb(232, 236, 242)
            } else {
                Color32::from_rgb(16, 19, 24)
            };
            painter.rect(
                canvas_rect,
                CornerRadius::same(10),
                monitor_bg,
                Stroke::new(1.5_f32, t.card_border),
                egui::StrokeKind::Inside,
            );
            // Subtle simulated taskbar strip at bottom edge
            let tb_h = 10.0;
            let tb_rect = Rect::from_min_max(
                egui::pos2(canvas_rect.left() + 8.0, canvas_rect.bottom() - tb_h - 4.0),
                egui::pos2(canvas_rect.right() - 8.0, canvas_rect.bottom() - 4.0),
            );
            painter.rect_filled(tb_rect, CornerRadius::same(4), t.divider);

            let work_rect = Rect::from_min_max(
                egui::pos2(canvas_rect.left() + 8.0, canvas_rect.top() + 8.0),
                egui::pos2(canvas_rect.right() - 8.0, canvas_rect.bottom() - tb_h - 8.0),
            );
            let work_w = work_rect.width();
            let work_h = work_rect.height();

            for (zi, z) in layout.zones.iter().enumerate() {
                let r = Rect::from_min_size(
                    egui::pos2(work_rect.left() + z.x * work_w, work_rect.top() + z.y * work_h),
                    Vec2::new(z.w * work_w, z.h * work_h),
                )
                .shrink(4.0);
                let is_sel = zi == self.selected_zone;
                let fill = if is_sel {
                    t.accent.gamma_multiply(0.28)
                } else {
                    t.control_bg.gamma_multiply(0.85)
                };
                let stroke = Stroke::new(
                    if is_sel { 2.0_f32 } else { 1.0_f32 },
                    if is_sel { t.accent } else { t.card_border },
                );
                painter.rect(r, CornerRadius::same(6), fill, stroke, egui::StrokeKind::Inside);
                painter.text(
                    egui::pos2(r.center().x, r.center().y - 7.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{}", zi + 1),
                    FontId::proportional(19.0),
                    if is_sel { t.accent } else { t.text },
                );
                painter.text(
                    egui::pos2(r.center().x, r.center().y + 11.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{}% × {}%", (z.w * 100.0).round() as i32, (z.h * 100.0).round() as i32),
                    FontId::proportional(11.0),
                    t.muted,
                );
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
                    z.x = (z.x + delta.x / work_w).clamp(0.0, (1.0 - z.w).max(0.0));
                    z.y = (z.y + delta.y / work_h).clamp(0.0, (1.0 - z.h).max(0.0));
                    self.dirty = true;
                }
            }

            ui.add_space(12.0);
            row_divider(ui, t);

            // Clean Zone Inspector Controls
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t!("Название макета:", "Layout name:", zh: "布局名称:")).color(t.muted));
                self.dirty |= ui.add(egui::TextEdit::singleline(&mut layout.name).desired_width(170.0)).changed();
                if subtle_button(ui, t, t!("+ Зона", "+ Add Zone", zh: "+ 添加区域")).clicked() {
                    layout.zones.push(SnapZoneRect { x: 0.1, y: 0.1, w: 0.4, h: 0.8 });
                    self.selected_zone = layout.zones.len() - 1;
                    self.dirty = true;
                }
                if subtle_button(ui, t, t!("Разбить ⬌", "Split V", zh: "左右拆分")).clicked() {
                    if let Some(z) = layout.zones.get_mut(self.selected_zone) {
                        let half_w = (z.w * 0.5).max(0.1);
                        z.w = half_w;
                        let right = SnapZoneRect { x: (z.x + half_w).min(0.95), y: z.y, w: half_w, h: z.h };
                        layout.zones.push(right);
                        self.dirty = true;
                    }
                }
                if subtle_button(ui, t, t!("Разбить ⬍", "Split H", zh: "上下拆分")).clicked() {
                    if let Some(z) = layout.zones.get_mut(self.selected_zone) {
                        let half_h = (z.h * 0.5).max(0.1);
                        z.h = half_h;
                        let bottom = SnapZoneRect { x: z.x, y: (z.y + half_h).min(0.95), w: z.w, h: half_h };
                        layout.zones.push(bottom);
                        self.dirty = true;
                    }
                }
            });

            let can_del_zone = layout.zones.len() > 1;
            let mut do_del_zone = false;
            if let Some(z) = layout.zones.get_mut(self.selected_zone) {
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    status_pill(ui, t.accent, &format!("#{}", self.selected_zone + 1));
                    self.dirty |= ui.add(egui::Slider::new(&mut z.x, 0.0..=0.95).text("X")).changed();
                    self.dirty |= ui.add(egui::Slider::new(&mut z.y, 0.0..=0.95).text("Y")).changed();
                    self.dirty |= ui.add(egui::Slider::new(&mut z.w, 0.05..=1.0).text("W")).changed();
                    self.dirty |= ui.add(egui::Slider::new(&mut z.h, 0.05..=1.0).text("H")).changed();
                    if can_del_zone && danger_button(ui, t, t!("Удалить зону", "Delete Zone", zh: "删除此区域")).clicked() {
                        do_del_zone = true;
                    }
                });
            }
            if do_del_zone && layout.zones.len() > 1 {
                layout.zones.remove(self.selected_zone);
                self.selected_zone = self.selected_zone.min(layout.zones.len() - 1);
                self.dirty = true;
            }
        });
    }

    fn ui_workspaces(&mut self, ui: &mut egui::Ui, t: ThemeTokens) {
        section_caption(ui, t, t!("Захват нового снимка", "Capture New Snapshot", zh: "创建桌面窗口快照"));
        card(ui, t, |ui| {
            setting_row(
                ui,
                t,
                t!("Сохранить текущие открытые окна", "Save current desktop windows", zh: "捕获当前所有可见窗口位置与状态"),
                t!(
                    "Фиксирует пути программ, координаты и состояние разворачивания",
                    "Records executable paths, window coordinates, and maximize states",
                    zh: "记录每个程序路径、屏幕位置坐标以及最大化状态"
                ),
                310.0,
                |ui| {
                    if primary_button(ui, t, t!("Снять снимок", "Capture Now", zh: "捕获布局")).clicked() {
                        let name = self.ws_capture_name.trim().to_string();
                        if !name.is_empty() {
                            match run_topbar_cmd("--capture-workspace", &name) {
                                Ok(()) => {
                                    config::reload();
                                    self.cfg = config::load();
                                    self.set_ok(format!("Captured workspace '{name}'"));
                                }
                                Err(e) => self.set_err(e),
                            }
                        }
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.ws_capture_name)
                            .desired_width(170.0)
                            .hint_text(t!("Имя профиля", "Workspace name", zh: "工作区名称")),
                    );
                },
            );
        });

        section_caption(ui, t, t!("Сохранённые рабочие пространства", "Saved Workspaces", zh: "已保存的工作区"));
        card(ui, t, |ui| {
            if self.cfg.window_kit.workspaces.is_empty() {
                empty_state(
                    ui,
                    t,
                    t!("Нет сохранённых пространств", "No saved workspaces yet", zh: "暂无已保存的工作区"),
                    t!(
                        "Откройте нужные программы и нажмите «Снять снимок» выше.",
                        "Arrange your apps and click 'Capture Now' above to save your first setup.",
                        zh: "排布好常用软件窗口后，在上方输入名称并点击“捕获布局”即可保存。"
                    ),
                );
                return;
            }
            let len = self.cfg.window_kit.workspaces.len();
            let mut remove_idx = None;
            let mut status_msg: Option<Result<String, String>> = None;
            for (i, ws) in self.cfg.window_kit.workspaces.iter().enumerate() {
                let apps: String = ws
                    .windows
                    .iter()
                    .take(4)
                    .map(|w| w.exe.rsplit(['\\', '/']).next().unwrap_or(&w.exe))
                    .collect::<Vec<_>>()
                    .join(" · ");
                let sub = if apps.is_empty() {
                    format!("{} windows", ws.windows.len())
                } else {
                    format!("{} windows — {apps}", ws.windows.len())
                };
                setting_row(ui, t, &ws.name, &sub, 290.0, |ui| {
                    if danger_button(ui, t, t!("Удалить", "Delete", zh: "删除")).clicked() {
                        remove_idx = Some(i);
                    }
                    if subtle_button(ui, t, t!("Ярлык", "Shortcut", zh: "桌面快捷方式")).clicked() {
                        status_msg = Some(
                            run_topbar_cmd("--shortcut-workspace", &ws.name)
                                .map(|()| format!("Shortcut created: '{}'", ws.name)),
                        );
                    }
                    if primary_button(ui, t, t!("Запустить", "Restore", zh: "一键恢复")).clicked() {
                        status_msg = Some(
                            run_topbar_cmd("--restore-workspace", &ws.name)
                                .map(|()| format!("Restored '{}'", ws.name)),
                        );
                    }
                });
                if i + 1 < len {
                    row_divider(ui, t);
                }
            }
            if let Some(res) = status_msg {
                match res {
                    Ok(m) => self.set_ok(m),
                    Err(e) => self.set_err(e),
                }
            }
            if let Some(i) = remove_idx {
                self.cfg.window_kit.workspaces.remove(i);
                self.dirty = true;
            }
        });
    }

    fn ui_expander(&mut self, ui: &mut egui::Ui, t: ThemeTokens) {
        section_caption(ui, t, t!("Общие параметры расширения текста", "Text Expander Settings", zh: "扩展触发设置"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.text_expander.enabled,
                t!("Включить расширение текста (по умолчанию выкл.)", "Enable Text Expander", zh: "启用文本自动扩展引擎"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.text_expander.pause_in_password_managers,
                t!("Пауза в менеджерах паролей и полях ввода пароля", "Pause automatically in password managers", zh: "检测到密码管理器进程时自动暂停扩展"),
                "",
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.text_expander.cjk_width_compat,
                t!("Совместимость ширины CJK / разделителей", "CJK full/half-width compatibility", zh: "兼容中文输入法全半角及标点分隔符"),
                "",
            );
        });

        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t!("Список сниппетов", "Snippet Rules", zh: "文本扩展规则")).size(12.5).strong().color(t.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if subtle_button(ui, t, t!("+ Добавить сниппет", "+ Add Snippet", zh: "+ 添加规则")).clicked() {
                    self.cfg.text_expander.snippets.push(SnippetRule {
                        id: format!("snip_{}", self.cfg.text_expander.snippets.len() + 1),
                        trigger: ";sig".into(),
                        expansion: "Best regards,\n{date}".into(),
                        ..SnippetRule::default()
                    });
                    self.dirty = true;
                }
            });
        });
        ui.add_space(6.0);

        card(ui, t, |ui| {
            if self.cfg.text_expander.snippets.is_empty() {
                empty_state(
                    ui,
                    t,
                    t!("Нет правил автозамены", "No snippet rules configured", zh: "暂无文本扩展规则"),
                    t!(
                        "Нажмите «+ Добавить сниппет» справа сверху, чтобы создать шаблон.",
                        "Click '+ Add Snippet' above to create your first trigger and template.",
                        zh: "点击右上角“+ 添加规则”即可新增触发词（如 ;sig、;addr）。"
                    ),
                );
            } else {
                let len = self.cfg.text_expander.snippets.len();
                let mut remove_idx = None;
                for (i, s) in self.cfg.text_expander.snippets.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        self.dirty |= toggle_switch(ui, t, &mut s.enabled).changed();
                        ui.label(RichText::new(t!("Триггер:", "Trigger:", zh: "触发词:")).color(t.muted));
                        self.dirty |= ui
                            .add(
                                egui::TextEdit::singleline(&mut s.trigger)
                                    .desired_width(120.0)
                                    .font(egui::TextStyle::Monospace),
                            )
                            .changed();
                        self.dirty |= ui
                            .checkbox(
                                &mut s.immediate,
                                t!("Сразу", "Immediate", zh: "免空格即时触发"),
                            )
                            .changed();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, t, t!("Удалить", "Delete", zh: "删除")).clicked() {
                                remove_idx = Some(i);
                            }
                        });
                    });
                    ui.add_space(6.0);
                    self.dirty |= ui
                        .add(
                            egui::TextEdit::multiline(&mut s.expansion)
                                .desired_width(ui.available_width())
                                .desired_rows(2),
                        )
                        .changed();
                    if i + 1 < len {
                        row_divider(ui, t);
                    }
                }
                if let Some(i) = remove_idx {
                    self.cfg.text_expander.snippets.remove(i);
                    self.dirty = true;
                }
            }
        });

        section_caption(ui, t, t!("Песочница макросов", "Live Macro Sandbox", zh: "宏实时预览沙盒"));
        card(ui, t, |ui| {
            ui.label(
                RichText::new(t!(
                    "Поддерживаемые переменные: {date} {time} {datetime} {year} {month} {day} {uuid}",
                    "Available macros: {date} {time} {datetime} {year} {month} {day} {uuid}",
                    zh: "支持内置宏：{date} {time} {datetime} {year} {month} {day} {uuid}"
                ))
                .size(12.0)
                .color(t.muted),
            );
            ui.add_space(6.0);
            ui.add(egui::TextEdit::singleline(&mut self.sandbox_input).desired_width(ui.available_width()));
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(t.control_bg)
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new(eval_sandbox_macros(&self.sandbox_input)).monospace().color(t.text));
                });
        });
    }

    fn ui_input(&mut self, ui: &mut egui::Ui, t: ThemeTokens) {
        section_caption(ui, t, t!("Удалённый рабочий стол", "Remote Desktop Protection", zh: "远程桌面透传保护"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.input.remote_desktop_guard,
                t!("Автопропуск горячих клавиш в удалённые клиенты", "Pass hotkeys straight through in remote desktop", zh: "远程桌面客户端获得焦点时自动放行全局热键"),
                t!("Предотвращает перехват Alt+Tab и сочетаний на удалённой машине", "Avoids hijacking keys inside RDP, RustDesk, ToDesk, Parsec, or Moonlight", zh: "避免在远程桌面、RustDesk、ToDesk、Parsec、Moonlight 中冲突；双击右 Ctrl 可立即复位卡键"),
            );
            row_divider(ui, t);
            ui.label(RichText::new(t!("Отслеживаемые процессы:", "Protected remote apps:", zh: "受保护的远程桌面进程：")).size(12.2).color(t.muted));
            ui.add_space(6.0);
            self.dirty |= tag_chips(
                ui,
                t,
                &mut self.cfg.input.remote_processes,
                &mut self.new_remote_proc,
                t!("напр. vncviewer.exe", "e.g. vncviewer.exe", zh: "例如 vncviewer.exe"),
            );
        });

        section_caption(ui, t, t!("Жесты мыши (правая кнопка)", "Mouse Gestures (Right-Button Drag)", zh: "鼠标手势与边缘滚轮"));
        card(ui, t, |ui| {
            let active = self.cfg.input.mouse_gestures_enabled;
            setting_row(
                ui,
                t,
                t!("Включить распознавание жестов ПКМ", "Enable Right-Drag Mouse Gestures", zh: "启用右键手势识别"),
                t!("Пауза >550мс отменяет жест; полноэкранные игры пропускаются", "Pausing >550ms cancels cleanly; fullscreen apps are bypassed", zh: "按住右键拖动超过一定距离触发；停顿 >550ms 自动取消，全屏应用自动让行"),
                210.0,
                |ui| {
                    if toggle_switch(ui, t, &mut self.cfg.input.mouse_gestures_enabled).changed() {
                        self.dirty = true;
                    }
                    if active {
                        status_pill(ui, t.success, t!("WH_MOUSE_LL активен", "Mouse hook active", zh: "钩子运行中"));
                    } else {
                        status_pill(ui, t.muted, t!("0 хуков (выкл.)", "0 hooks (off)", zh: "0 钩子零开销"));
                    }
                },
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.input.edge_wheel_volume,
                t!("Колёсико у правого края экрана меняет громкость", "Right-edge scroll wheel adjusts volume", zh: "鼠标位于屏幕最右边缘时滚轮直接调节系统音量"),
                "",
            );
            row_divider(ui, t);
            ui.label(RichText::new(t!("Исключения (3D / CAD / графические редакторы):", "Bypass processes (CAD / 3D / creative):", zh: "手势豁免进程（3D 建模、CAD、画图软件内自动跳过）：")).size(12.2).color(t.muted));
            ui.add_space(6.0);
            self.dirty |= tag_chips(
                ui,
                t,
                &mut self.cfg.input.gesture_bypass_processes,
                &mut self.new_bypass_proc,
                t!("напр. blender.exe", "e.g. blender.exe", zh: "例如 blender.exe"),
            );
            row_divider(ui, t);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Правила жестов (U/D/L/R)", "Gesture Bindings (U/D/L/R)", zh: "手势映射规则（方向 U 上 / D 下 / L 左 / R 右）")).size(12.5).color(t.muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if subtle_button(ui, t, t!("+ Жест", "+ Add Gesture", zh: "+ 添加手势")).clicked() {
                        self.cfg.input.gestures.push(GestureRule {
                            pattern: "UR".into(),
                            action: "close_window".into(),
                            label: "Close".into(),
                            enabled: true,
                        });
                        self.dirty = true;
                    }
                });
            });
            ui.add_space(6.0);
            let mut rem_g = None;
            for (i, g) in self.cfg.input.gestures.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    self.dirty |= toggle_switch(ui, t, &mut g.enabled).changed();
                    ui.label(RichText::new(t!("Путь:", "Path:", zh: "轨迹:")).color(t.muted));
                    self.dirty |= ui
                        .add(egui::TextEdit::singleline(&mut g.pattern).desired_width(64.0).font(egui::TextStyle::Monospace))
                        .changed();
                    ui.label(RichText::new(t!("Действие:", "Action:", zh: "动作:")).color(t.muted));
                    self.dirty |= ui.add(egui::TextEdit::singleline(&mut g.action).desired_width(180.0)).changed();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(ui, t, "×").clicked() {
                            rem_g = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = rem_g {
                self.cfg.input.gestures.remove(i);
                self.dirty = true;
            }
        });

        section_caption(ui, t, t!("Переназначение клавиш", "Keyboard Remapper", zh: "全局与分应用键盘改键"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.input.keyboard_remapper_enabled,
                t!("Включить переназначение клавиш", "Enable Keyboard Remapper", zh: "启用键盘改键与自定义快捷方式"),
                t!("Ctrl+Alt+Del, Win+L и Alt+F4 всегда защищены от блокировки", "Ctrl+Alt+Del, Win+L, and Alt+F4 are always system-protected", zh: "内置系统安全护栏，永不屏蔽 Ctrl+Alt+Del、Win+L 与 Alt+F4"),
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.input.capslock_ijkl_layer,
                "CapsLock + I / J / K / L → ↑ / ← / ↓ / →",
                t!("Удобная навигация стрелками без переноса правой руки", "Cursor navigation layer while holding CapsLock", zh: "按住 CapsLock 时将 IJKL 临时映射为方向键"),
            );
            row_divider(ui, t);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Пользовательские правила", "Remap Rules", zh: "自定义改键规则（支持目标填 launch:程序路径）")).size(12.5).color(t.muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if subtle_button(ui, t, t!("+ Правило", "+ Add Rule", zh: "+ 添加改键")).clicked() {
                        self.cfg.input.remaps.push(KeyRemapRule::default());
                        self.dirty = true;
                    }
                });
            });
            ui.add_space(6.0);
            if self.cfg.input.remaps.is_empty() {
                ui.label(RichText::new(t!("Правила не добавлены.", "No custom remap rules yet.", zh: "暂未添加改键规则。")).size(12.0).color(t.muted));
            } else {
                let mut rem_k = None;
                for (i, r) in self.cfg.input.remaps.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        self.dirty |= toggle_switch(ui, t, &mut r.enabled).changed();
                        self.dirty |= ui
                            .add(egui::TextEdit::singleline(&mut r.from).desired_width(115.0).hint_text(t!("Откуда", "From key", zh: "原按键")).font(egui::TextStyle::Monospace))
                            .changed();
                        ui.label("→");
                        self.dirty |= ui
                            .add(egui::TextEdit::singleline(&mut r.to).desired_width(155.0).hint_text(t!("Куда / launch:", "To / launch:", zh: "目标按键/程序")).font(egui::TextStyle::Monospace))
                            .changed();
                        self.dirty |= ui
                            .add(egui::TextEdit::singleline(&mut r.app_filter).desired_width(105.0).hint_text(t!("Процесс (все)", "App (global)", zh: "限定进程(留空全局)")))
                            .changed();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, t, "×").clicked() {
                                rem_k = Some(i);
                            }
                        });
                    });
                }
                if let Some(i) = rem_k {
                    self.cfg.input.remaps.remove(i);
                    self.dirty = true;
                }
            }
        });

        section_caption(ui, t, t!("Режим презентации (Прожектор и Keycast)", "Presentation Mode (Spotlight & Keycast)", zh: "演示模式（聚光放大镜 & 屏幕按键回显）"));
        card(ui, t, |ui| {
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.presentation.spotlight_enabled,
                t!("Прожектор экрана (двойной Left Ctrl)", "Presentation Spotlight (Double-tap Left Ctrl)", zh: "演示聚光放大镜（连按两次左 Ctrl 激活/关闭）"),
                t!(
                    "Затемняет фон, увеличивает область вокруг курсора; колёсико — зум, Shift+колёсико — радиус",
                    "Dims desktop & magnifies under cursor; Wheel adjusts zoom, Shift+Wheel adjusts radius, Esc exits",
                    zh: "冻结并压暗周围桌面，仅高亮放大鼠标圆环区域（滚轮缩放，Shift+滚轮调半径，Esc 退出）"
                ),
            );
            row_divider(ui, t);
            setting_row(
                ui,
                t,
                t!("Параметры прожектора", "Spotlight Lens Parameters", zh: "聚光灯半径 / 放大倍率 / 暗度"),
                t!("Радиус (80–360 px), зум (1.25–4.0×), альфа фона (40–230)", "Radius (80–360 px), zoom (1.25–4.0×), backdrop dim alpha (40–230)", zh: "分别调整高亮圆半径、放大倍率与背景压暗透明度"),
                330.0,
                |ui| {
                    ui.horizontal(|ui| {
                        self.dirty |= ui
                            .add(egui::DragValue::new(&mut self.cfg.presentation.spotlight_dim_alpha).range(40..=230).prefix("Dim "))
                            .changed();
                        self.dirty |= ui
                            .add(egui::DragValue::new(&mut self.cfg.presentation.spotlight_zoom).range(1.25..=4.0).speed(0.05).suffix("×"))
                            .changed();
                        self.dirty |= ui
                            .add(egui::DragValue::new(&mut self.cfg.presentation.spotlight_radius).range(80..=360).suffix(" px"))
                            .changed();
                    });
                },
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.presentation.keycast_enabled,
                t!("Экранный Keycast нажатий", "On-screen Keycast Pill", zh: "启用屏幕按键回显浮窗 (Keycast)"),
                t!(
                    "Показывает нажатые клавиши внизу экрана; скрыт в менеджерах паролей и RDP",
                    "Shows translucent keystrokes near screen bottom; auto-suppressed in password managers & remote desktop",
                    zh: "在屏幕下方半透明展示按下的快捷键，自动屏蔽密码管理器与远程桌面窗口"
                ),
            );
            row_divider(ui, t);
            setting_row(
                ui,
                t,
                t!("Длительность показа Keycast", "Keycast Display Duration", zh: "按键浮窗停留时长"),
                t!("Через сколько миллисекунд скрывать пилюлю", "Milliseconds before Keycast pill fades out", zh: "无新按键后自动隐藏的毫秒数"),
                120.0,
                |ui| {
                    self.dirty |= ui
                        .add(egui::DragValue::new(&mut self.cfg.presentation.keycast_duration_ms).range(400..=4000).speed(50.0).suffix(" ms"))
                        .changed();
                },
            );
            row_divider(ui, t);
            toggle_row(
                ui,
                t,
                &mut self.dirty,
                &mut self.cfg.presentation.keycast_modifiers_only,
                t!("Показывать только комбинации с модификаторами", "Show modifier chords only", zh: "仅显示带 Ctrl / Alt / Shift / Win 的组合快捷键"),
                t!("Скрывает одиночный ввод текста во время демонстрации", "Hides regular single-character typing during demos", zh: "演示时只显示快捷键，不回显普通字母打字"),
            );
        });
    }

    fn ui_backup(&mut self, ui: &mut egui::Ui, t: ThemeTokens) {
        section_caption(ui, t, t!("Шифрованный облачный бэкап (.wrbak)", "Encrypted Cloud Sync (.wrbak)", zh: "加密云盘备份与还原 (.wrbak)"));
        card(ui, t, |ui| {
            if !self.detected_syncs.is_empty() {
                ui.label(RichText::new(t!("Обнаруженные облачные папки:", "Detected local cloud folders:", zh: "已自动探测到本地云盘目录（点击快速选用）：")).size(12.2).color(t.muted));
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (name, path) in &self.detected_syncs {
                        let is_cur = self.cfg.backup.sync_dir.eq_ignore_ascii_case(&path.to_string_lossy());
                        let label = format!("{name}: {}", path.display());
                        let btn = egui::Button::new(RichText::new(label).size(12.0).color(if is_cur { t.on_accent } else { t.text }))
                            .fill(if is_cur { t.accent } else { t.control_bg })
                            .stroke(Stroke::new(1.0_f32, t.card_border))
                            .corner_radius(CornerRadius::same(12));
                        if ui.add(btn).clicked() {
                            self.cfg.backup.sync_dir = path.to_string_lossy().into_owned();
                            self.cfg.backup.provider = "sync_folder".into();
                            self.dirty = true;
                        }
                    }
                });
                row_divider(ui, t);
            }

            setting_row(
                ui,
                t,
                t!("Папка синхронизации", "Target backup folder", zh: "目标备份目录"),
                t!("По умолчанию используется %LOCALAPPDATA%\\WinRust\\backups", "Leave empty to use %LOCALAPPDATA%\\WinRust\\backups", zh: "留空时默认保存至 %LOCALAPPDATA%\\WinRust\\backups"),
                290.0,
                |ui| {
                    self.dirty |= ui.add(egui::TextEdit::singleline(&mut self.cfg.backup.sync_dir).desired_width(270.0)).changed();
                },
            );
            row_divider(ui, t);
            setting_row(
                ui,
                t,
                t!("Имя файла резервной копии", "Backup file name", zh: "备份文件名"),
                "",
                290.0,
                |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.backup_file_name).desired_width(270.0));
                },
            );
            row_divider(ui, t);
            setting_row(
                ui,
                t,
                t!("Мастер-пароль (AES-256-GCM)", "Encryption passphrase", zh: "加密口令 (PBKDF2 + AES-256-GCM)"),
                t!("При импорте сначала создаётся локальный снимок pre-restore", "Creates a pre-restore local snapshot before applying changes", zh: "还原配置前会自动保留本地 pre-restore 安全快照"),
                290.0,
                |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.passphrase).password(true).desired_width(270.0));
                },
            );
            ui.add_space(10.0);

            let target_dir = if self.cfg.backup.sync_dir.trim().is_empty() {
                config::data_dir().join("backups")
            } else {
                PathBuf::from(self.cfg.backup.sync_dir.trim())
            };
            let bak_path = target_dir.join(self.backup_file_name.trim());

            ui.horizontal(|ui| {
                if primary_button(ui, t, t!("Экспортировать .wrbak", "Export Encrypted .wrbak", zh: "导出加密备份 (.wrbak)")).clicked() {
                    match backup::export_backup(&bak_path, &self.passphrase) {
                        Ok(sz) => self.set_ok(format!("Exported {sz} bytes -> {}", bak_path.display())),
                        Err(e) => self.set_err(format!("Export error: {e}")),
                    }
                }
                if subtle_button(ui, t, t!("Импортировать и восстановить .wrbak", "Import & Restore .wrbak", zh: "导入并还原 (.wrbak)")).clicked() {
                    match backup::import_backup(&bak_path, &self.passphrase) {
                        Ok(snap) => {
                            self.cfg = config::load();
                            self.dirty = false;
                            self.set_ok(format!("Restored cleanly (snapshot: {snap})"));
                        }
                        Err(e) => self.set_err(format!("Import error: {e}")),
                    }
                }
            });
        });

        section_caption(ui, t, t!("Диагностика с защитой приватности (.zip)", "Redacted Diagnostic Bundle (.zip)", zh: "隐私脱敏故障诊断包 (.zip)"));
        card(ui, t, |ui| {
            let target_dir = if self.cfg.backup.sync_dir.trim().is_empty() {
                config::data_dir().join("backups")
            } else {
                PathBuf::from(self.cfg.backup.sync_dir.trim())
            };
            setting_row(
                ui,
                t,
                t!("Экспорт отладочного архива ZIP", "Export diagnostic archive", zh: "导出隐私脱敏诊断 ZIP"),
                t!(
                    "Автоматически маскирует API-ключи, токены Bearer, email и имя пользователя Windows",
                    "Automatically redacts API keys, tokens, emails, and your Windows username",
                    zh: "内置自动脱敏引擎：自动擦除配置与日志中的 API 密钥、Bearer 令牌、邮箱和本机用户名"
                ),
                190.0,
                |ui| {
                    if subtle_button(ui, t, t!("Создать диагностику .zip", "Export Diagnostic .zip", zh: "生成诊断包 (.zip)")).clicked() {
                        let ts = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        let out = target_dir.join(format!("winrust-diagnostics-{ts}.zip"));
                        match backup::export_diagnostics(&out) {
                            Ok(p) => self.set_ok(format!("Diagnostic zip -> {}", p.display())),
                            Err(e) => self.set_err(format!("Diagnostics error: {e}")),
                        }
                    }
                },
            );
        });
    }
}

/// Launches the on-demand eframe Productivity Center window.
pub fn run() {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1040.0, 700.0])
            .with_min_inner_size([820.0, 560.0])
            .with_title("WinRust Productivity Center"),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "WinRust Productivity Center",
        opts,
        Box::new(|cc| Ok(Box::new(ProductivityApp::new(cc)))),
    ) {
        let log_dir = config::data_dir().join("logs");
        let _ = std::fs::create_dir_all(&log_dir);
        let _ = std::fs::write(log_dir.join("productivity.log"), format!("eframe startup error: {e}\n"));
        let msg: Vec<u16> = format!("Failed to start WinRust Productivity Center:\n\n{e}\0")
            .encode_utf16()
            .collect();
        let title: Vec<u16> = "WinRust Productivity Center\0".encode_utf16().collect();
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                msg.as_ptr(),
                title.as_ptr(),
                0x0000_0030, // MB_ICONWARNING
            );
        }
    }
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
