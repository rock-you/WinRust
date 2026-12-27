//! Win+. / Win+; Emoji & Symbol picker without Explorer (#65).
//! Floating themed grid with live keyword search (English & Chinese), category tabs, keyboard navigation,
//! session recents, and direct UTF-16 `KEYEVENTF_UNICODE` injection (so the user's clipboard is untouched).
#![allow(unsafe_op_in_unsafe_fn)]
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use winrust_common::t;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cat {
    All,
    Faces,
    Hands,
    Objects,
    Symbols,
}

pub struct EmojiItem {
    pub ch: &'static str,
    pub cat: Cat,
    pub tags: &'static str,
}

pub const CATALOG: &[EmojiItem] = &[
    // Faces
    EmojiItem { ch: "😀", cat: Cat::Faces, tags: "grin smile happy 笑 开心" },
    EmojiItem { ch: "😂", cat: Cat::Faces, tags: "joy laugh lol tears 笑哭 哈哈" },
    EmojiItem { ch: "🤣", cat: Cat::Faces, tags: "rofl laugh funny 笑翻 爆笑" },
    EmojiItem { ch: "😊", cat: Cat::Faces, tags: "blush smile warm 微笑 害羞" },
    EmojiItem { ch: "🥰", cat: Cat::Faces, tags: "love hearts adore 喜欢 爱" },
    EmojiItem { ch: "😍", cat: Cat::Faces, tags: "heart eyes love 花痴 爱" },
    EmojiItem { ch: "😎", cat: Cat::Faces, tags: "cool sunglasses 酷 墨镜" },
    EmojiItem { ch: "🤔", cat: Cat::Faces, tags: "think hmm wonder 思考 想" },
    EmojiItem { ch: "😅", cat: Cat::Faces, tags: "sweat awkward smile 汗 尴尬" },
    EmojiItem { ch: "😉", cat: Cat::Faces, tags: "wink flirt 眨眼" },
    EmojiItem { ch: "😌", cat: Cat::Faces, tags: "relieved calm 安心 轻松" },
    EmojiItem { ch: "🥳", cat: Cat::Faces, tags: "party celebrate birthday 派对 庆祝" },
    EmojiItem { ch: "😮", cat: Cat::Faces, tags: "wow surprised oh 惊讶" },
    EmojiItem { ch: "😢", cat: Cat::Faces, tags: "cry sad tear 哭 难过" },
    EmojiItem { ch: "😭", cat: Cat::Faces, tags: "sob crying tears 大哭 泪" },
    EmojiItem { ch: "😤", cat: Cat::Faces, tags: "angry huff steam 生气 哼" },
    EmojiItem { ch: "😡", cat: Cat::Faces, tags: "mad rage angry 愤怒 气" },
    EmojiItem { ch: "🤯", cat: Cat::Faces, tags: "mind blown shock 震惊 炸裂" },
    EmojiItem { ch: "😴", cat: Cat::Faces, tags: "sleep tired zzz 困 睡觉" },
    EmojiItem { ch: "🤓", cat: Cat::Faces, tags: "nerd glasses geek 极客 眼镜" },
    EmojiItem { ch: "🫠", cat: Cat::Faces, tags: "melt awkward 融化" },
    EmojiItem { ch: "🙃", cat: Cat::Faces, tags: "upside down sarcasm 倒笑 无语" },
    EmojiItem { ch: "😱", cat: Cat::Faces, tags: "scream fear shock 惊恐" },
    EmojiItem { ch: "🤐", cat: Cat::Faces, tags: "zip quiet secret 闭嘴 保密" },
    // Hands & People
    EmojiItem { ch: "👍", cat: Cat::Hands, tags: "thumbs up ok yes good 赞 好 同意" },
    EmojiItem { ch: "👎", cat: Cat::Hands, tags: "thumbs down no bad 踩 反对" },
    EmojiItem { ch: "👏", cat: Cat::Hands, tags: "clap applause bravo 鼓掌 赞" },
    EmojiItem { ch: "🙏", cat: Cat::Hands, tags: "pray thanks please 感谢 拜托 祈祷" },
    EmojiItem { ch: "🤝", cat: Cat::Hands, tags: "handshake deal agree 握手 合作" },
    EmojiItem { ch: "👌", cat: Cat::Hands, tags: "ok perfect nice 好的 没问题" },
    EmojiItem { ch: "✌️", cat: Cat::Hands, tags: "peace victory yeah 耶 胜利" },
    EmojiItem { ch: "🤞", cat: Cat::Hands, tags: "fingers crossed luck 祝好运" },
    EmojiItem { ch: "💪", cat: Cat::Hands, tags: "muscle strong power 加油 力量" },
    EmojiItem { ch: "👋", cat: Cat::Hands, tags: "wave hi hello bye 挥手 你好 再见" },
    EmojiItem { ch: "🫡", cat: Cat::Hands, tags: "salute respect 敬礼 收到" },
    EmojiItem { ch: "👀", cat: Cat::Hands, tags: "eyes look watch 看 围观" },
    EmojiItem { ch: "🧠", cat: Cat::Hands, tags: "brain smart idea 大脑 聪明" },
    EmojiItem { ch: "🫶", cat: Cat::Hands, tags: "heart hands love 比心" },
    EmojiItem { ch: "🤦", cat: Cat::Hands, tags: "facepalm doh 捂脸 无奈" },
    EmojiItem { ch: "🤷", cat: Cat::Hands, tags: "shrug dunno 摊手 无所谓" },
    // Objects & Tech
    EmojiItem { ch: "🔥", cat: Cat::Objects, tags: "fire hot lit flame 火 热门" },
    EmojiItem { ch: "✨", cat: Cat::Objects, tags: "sparkles magic shine 闪亮 星星" },
    EmojiItem { ch: "🎉", cat: Cat::Objects, tags: "tada party confetti 庆祝 礼花" },
    EmojiItem { ch: "🚀", cat: Cat::Objects, tags: "rocket launch fast ship 火箭 发布 快" },
    EmojiItem { ch: "💡", cat: Cat::Objects, tags: "idea bulb tip 想法 灵感 提示" },
    EmojiItem { ch: "⚡", cat: Cat::Objects, tags: "zap lightning fast electric 闪电 快" },
    EmojiItem { ch: "💻", cat: Cat::Objects, tags: "laptop computer code dev 电脑 编程" },
    EmojiItem { ch: "🖥️", cat: Cat::Objects, tags: "desktop monitor pc 台式机 显示器" },
    EmojiItem { ch: "🐛", cat: Cat::Objects, tags: "bug insect debug 虫子 漏洞" },
    EmojiItem { ch: "🔧", cat: Cat::Objects, tags: "wrench tool fix 扳手 修复 工具" },
    EmojiItem { ch: "⚙️", cat: Cat::Objects, tags: "gear settings config 设置 配置" },
    EmojiItem { ch: "📦", cat: Cat::Objects, tags: "package box build 打包 包裹" },
    EmojiItem { ch: "📌", cat: Cat::Objects, tags: "pin pushpin mark 置顶 固定 图钉" },
    EmojiItem { ch: "📝", cat: Cat::Objects, tags: "memo note edit write 笔记 编辑" },
    EmojiItem { ch: "📁", cat: Cat::Objects, tags: "folder dir file 文件夹 目录" },
    EmojiItem { ch: "🔒", cat: Cat::Objects, tags: "lock secure private 锁 安全" },
    EmojiItem { ch: "🔑", cat: Cat::Objects, tags: "key password auth 钥匙 密码" },
    EmojiItem { ch: "🔔", cat: Cat::Objects, tags: "bell alert notify 铃铛 通知" },
    EmojiItem { ch: "⏱️", cat: Cat::Objects, tags: "timer clock speed 计时 时钟" },
    EmojiItem { ch: "☕", cat: Cat::Objects, tags: "coffee cafe break 咖啡 休息" },
    EmojiItem { ch: "🏆", cat: Cat::Objects, tags: "trophy win award 奖杯 冠军" },
    EmojiItem { ch: "🎯", cat: Cat::Objects, tags: "target bullseye goal 目标 精准" },
    EmojiItem { ch: "🦀", cat: Cat::Objects, tags: "crab rust ferris 螃蟹" },
    EmojiItem { ch: "❤️", cat: Cat::Objects, tags: "red heart love 红心 爱心" },
    // Symbols & Punctuation
    EmojiItem { ch: "✅", cat: Cat::Symbols, tags: "check done ok yes 完成 对勾 通过" },
    EmojiItem { ch: "❌", cat: Cat::Symbols, tags: "cross error no wrong 错误 叉 取消" },
    EmojiItem { ch: "⚠️", cat: Cat::Symbols, tags: "warning caution alert 警告 注意" },
    EmojiItem { ch: "ℹ️", cat: Cat::Symbols, tags: "info help detail 信息 说明" },
    EmojiItem { ch: "❓", cat: Cat::Symbols, tags: "question ask 问号 疑问" },
    EmojiItem { ch: "❗", cat: Cat::Symbols, tags: "exclamation bang 感叹号 重要" },
    EmojiItem { ch: "⭐", cat: Cat::Symbols, tags: "star favorite rate 星星 收藏" },
    EmojiItem { ch: "💯", cat: Cat::Symbols, tags: "100 perfect score 满分" },
    EmojiItem { ch: "→", cat: Cat::Symbols, tags: "arrow right next 箭头 右" },
    EmojiItem { ch: "←", cat: Cat::Symbols, tags: "arrow left back 箭头 左" },
    EmojiItem { ch: "↑", cat: Cat::Symbols, tags: "arrow up 箭头 上" },
    EmojiItem { ch: "↓", cat: Cat::Symbols, tags: "arrow down 箭头 下" },
    EmojiItem { ch: "↔", cat: Cat::Symbols, tags: "arrow both swap 双向 箭头" },
    EmojiItem { ch: "•", cat: Cat::Symbols, tags: "bullet dot list 点 列表" },
    EmojiItem { ch: "—", cat: Cat::Symbols, tags: "em dash line 破折号" },
    EmojiItem { ch: "…", cat: Cat::Symbols, tags: "ellipsis dots 省略号" },
    EmojiItem { ch: "©", cat: Cat::Symbols, tags: "copyright 版权" },
    EmojiItem { ch: "™", cat: Cat::Symbols, tags: "trademark 商标" },
    EmojiItem { ch: "°", cat: Cat::Symbols, tags: "degree temp angle 度 温度" },
    EmojiItem { ch: "±", cat: Cat::Symbols, tags: "plus minus approx 正负" },
    EmojiItem { ch: "×", cat: Cat::Symbols, tags: "multiply times cross 乘" },
    EmojiItem { ch: "÷", cat: Cat::Symbols, tags: "divide 除" },
    EmojiItem { ch: "≠", cat: Cat::Symbols, tags: "not equal 不等于" },
    EmojiItem { ch: "≤", cat: Cat::Symbols, tags: "less equal 小于等于" },
    EmojiItem { ch: "≥", cat: Cat::Symbols, tags: "greater equal 大于等于" },
    EmojiItem { ch: "∞", cat: Cat::Symbols, tags: "infinity 无限 无穷" },
    EmojiItem { ch: "✓", cat: Cat::Symbols, tags: "check tick ok 勾" },
    EmojiItem { ch: "✗", cat: Cat::Symbols, tags: "cross x fail 叉" },
];

static OPEN: AtomicBool = AtomicBool::new(false);

const COLS: usize = 8;
const MAX_RECENTS: usize = 16;
const ID_SEARCH: i32 = 201;

struct Picker {
    hwnd: HWND,
    target: HWND,
    edit: HWND,
    cat: Cat,
    query: String,
    items: Vec<&'static str>,
    sel: usize,
    hot: Option<usize>,
    scroll: usize, // first visible row
    tab_rects: Vec<(RECT, Cat)>,
    cell_rects: Vec<(RECT, usize)>,
    font_ui: HFONT,
    font_emoji: HFONT,
    edit_old: isize,
}

thread_local! {
    static RECENTS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static STATE: RefCell<Option<Picker>> = const { RefCell::new(None) };
}

/// Filters emojis by keyword query (across all categories when non-empty) or by selected category (putting recents first in `All`).
pub fn filter_emojis(query: &str, cat: Cat, recents: &[&'static str]) -> Vec<&'static str> {
    let q = query.trim().to_lowercase();
    if !q.is_empty() {
        return CATALOG
            .iter()
            .filter(|e| e.ch.contains(&q) || e.tags.to_lowercase().contains(&q))
            .map(|e| e.ch)
            .collect();
    }
    if cat == Cat::All {
        let mut out: Vec<&'static str> = recents.to_vec();
        for e in CATALOG {
            if !out.contains(&e.ch) {
                out.push(e.ch);
            }
        }
        return out;
    }
    CATALOG.iter().filter(|e| e.cat == cat).map(|e| e.ch).collect()
}

pub fn record_recent(recents: &mut Vec<&'static str>, ch: &'static str) {
    recents.retain(|&x| x != ch);
    recents.insert(0, ch);
    recents.truncate(MAX_RECENTS);
}

/// Places a popup of size `(w, h)` near `anchor`, clamped inside `work`.
pub fn place_popup(anchor: POINT, w: i32, h: i32, work: RECT) -> (i32, i32) {
    let x = (anchor.x - w / 2).clamp(work.left + 8, (work.right - w - 8).max(work.left));
    let y = if anchor.y - h - 12 >= work.top {
        anchor.y - h - 12
    } else {
        (anchor.y + 12).clamp(work.top + 8, (work.bottom - h - 8).max(work.top))
    };
    (x, y)
}

/// Injects Unicode text directly into the active foreground window via `SendInput(KEYEVENTF_UNICODE)`
/// without touching the user's clipboard.
unsafe fn send_unicode(text: &str) {
    let mut inputs: Vec<INPUT> = Vec::new();
    for u in text.encode_utf16() {
        let mk = |flags: u32| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: u,
                    dwFlags: KEYEVENTF_UNICODE | flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        inputs.push(mk(0));
        inputs.push(mk(KEYEVENTF_KEYUP));
    }
    if !inputs.is_empty() {
        SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32);
    }
}

unsafe fn pick_selected() {
    let picked = STATE.with_borrow(|s| {
        let p = s.as_ref()?;
        let ch = *p.items.get(p.sel)?;
        Some((p.hwnd, p.target, ch))
    });
    let Some((hwnd, target, ch)) = picked else { return };
    RECENTS.with_borrow_mut(|r| record_recent(r, ch));
    DestroyWindow(hwnd);
    if !target.is_null() && IsWindow(target) != 0 {
        crate::force_fg(target);
        std::thread::sleep(std::time::Duration::from_millis(20));
        send_unicode(ch);
    }
}

unsafe fn refresh_items(hw: HWND) {
    let recents = RECENTS.with_borrow(|r| r.clone());
    STATE.with_borrow_mut(|s| {
        if let Some(p) = s.as_mut() {
            p.items = filter_emojis(&p.query, p.cat, &recents);
            p.sel = p.sel.min(p.items.len().saturating_sub(1));
            p.scroll = 0;
            p.hot = None;
        }
    });
    InvalidateRect(hw, null(), 0);
}

/// The flags every picker text is drawn with (the tabs and the grid cells are all centered in their cell).
const BATCH_FLAGS: u32 = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;

/// A row of the picker's texts as one DirectWrite batch (upstream draws its emoji grid this way): a single
/// BindDC/BeginDraw/EndDraw instead of a GDI DrawTextW per cell, which also gives color emoji their colors.
/// False = DirectWrite is not there: the caller falls back to the old per-cell GDI loop.
unsafe fn draw_batch(dc: HDC, bounds: RECT, face: &str, px: i32, draws: &[(&str, RECT, u32)]) -> bool {
    let batch: Vec<(&str, RECT, i32, u32)> = draws.iter().map(|&(s, r, col)| (s, r, px, col)).collect();
    winrust_common::dwrite::draw_text_batch(dc, bounds, face, 400, BATCH_FLAGS, &batch)
}

unsafe fn paint(hw: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hw, &mut cr);
    let (w, h) = (cr.right.max(1), cr.bottom.max(1));
    let dc = CreateCompatibleDC(wdc);
    let bmp = CreateCompatibleBitmap(wdc, w, h);
    let old = SelectObject(dc, bmp);
    let pal = winrust_common::style::pal();
    let fill = |r: &RECT, col: u32| {
        let b = CreateSolidBrush(col);
        FillRect(dc, r, b);
        DeleteObject(b);
    };
    fill(&cr, pal.bg);
    let border = CreateSolidBrush(pal.line);
    FrameRect(dc, &cr, border);
    DeleteObject(border);
    SetBkMode(dc, TRANSPARENT as i32);

    STATE.with_borrow_mut(|slot| {
        let Some(p) = slot.as_mut() else { return };
        p.tab_rects.clear();
        p.cell_rects.clear();

        // Category tabs row (y: 44..72) — the labels are collected for one DirectWrite batch below
        let cats = [
            (Cat::All, t!("Все", "All", ar: "الكل", ja: "すべて", pt: "Todos", zh: "全部", es: "Todos", de: "Alle", fr: "Tous", tr: "Tümü", tw: "全部", ko: "모두", uk: "Усі", pl: "Wszystkie")),
            (Cat::Faces, t!("Лица", "Faces", ar: "وجوه", ja: "顔", pt: "Rostos", zh: "表情", es: "Caras", de: "Gesichter", fr: "Visages", tr: "Yüzler", tw: "表情", ko: "얼굴", uk: "Обличчя", pl: "Twarze")),
            (Cat::Hands, t!("Жесты", "Hands", ar: "أيدي", ja: "手", pt: "Mãos", zh: "手势", es: "Manos", de: "Hände", fr: "Mains", tr: "Eller", tw: "手勢", ko: "손", uk: "Жести", pl: "Dłonie")),
            (Cat::Objects, t!("Вещи", "Objects", ar: "أشياء", ja: "物", pt: "Objetos", zh: "物品", es: "Objetos", de: "Objekte", fr: "Objets", tr: "Nesneler", tw: "物品", ko: "사물", uk: "Предмети", pl: "Obiekty")),
            (Cat::Symbols, t!("Знаки", "Symbols", ar: "رموز", ja: "記号", pt: "Símbolos", zh: "符号", es: "Símbolos", de: "Symbole", fr: "Symboles", tr: "Semboller", tw: "符號", ko: "기호", uk: "Символи", pl: "Symbole")),
        ];
        let mut tabs: Vec<(&str, RECT, u32)> = Vec::new();
        let tw = (w - 20) / cats.len() as i32;
        for (idx, (cat, label)) in cats.iter().enumerate() {
            let r = RECT { left: 10 + idx as i32 * tw, top: 44, right: 10 + (idx as i32 + 1) * tw - 4, bottom: 70 };
            let active = p.query.trim().is_empty() && p.cat == *cat;
            if active {
                fill(&r, pal.accent);
            }
            tabs.push((*label, r, if active { 0x00FF_FFFF } else { pal.text }));
            p.tab_rects.push((r, *cat));
        }

        // Emoji grid (y: 78..h-10) — the cells are collected for one DirectWrite batch below
        let grid_top = 78;
        let cell = (w - 20) / COLS as i32;
        let vis_rows = ((h - grid_top - 10) / cell).max(1) as usize;
        let start = p.scroll * COLS;
        let mut cells: Vec<(&'static str, RECT, u32)> = Vec::new();
        for row in 0..vis_rows {
            for col in 0..COLS {
                let idx = start + row * COLS + col;
                let Some(&ch) = p.items.get(idx) else { break };
                let r = RECT {
                    left: 10 + col as i32 * cell,
                    top: grid_top + row as i32 * cell,
                    right: 10 + (col as i32 + 1) * cell - 2,
                    bottom: grid_top + (row as i32 + 1) * cell - 2,
                };
                if p.sel == idx {
                    fill(&r, pal.active);
                    let ab = CreateSolidBrush(pal.accent);
                    FrameRect(dc, &r, ab);
                    DeleteObject(ab);
                } else if p.hot == Some(idx) {
                    fill(&r, pal.hover);
                }
                cells.push((ch, r, pal.text));
                p.cell_rects.push((r, idx));
            }
        }

        // the frame's texts in two DirectWrite batches (one per font; upstream draws its emoji grid this way), the old
        // per-cell GDI DrawTextW when DirectWrite is not there
        if !draw_batch(dc, cr, "Segoe UI", 14, &tabs) {
            SelectObject(dc, p.font_ui as _);
            for (label, r, col) in &tabs {
                SetTextColor(dc, *col);
                let mut rr = *r;
                let wlbl = super::wide(label);
                DrawTextW(dc, wlbl.as_ptr(), -1, &mut rr, BATCH_FLAGS);
            }
        }
        if !draw_batch(dc, cr, "Segoe UI Emoji", 22, &cells) {
            SelectObject(dc, p.font_emoji as _);
            for (ch, r, col) in &cells {
                SetTextColor(dc, *col);
                let mut rr = *r;
                let wch = super::wide(ch);
                DrawTextW(dc, wch.as_ptr(), -1, &mut rr, BATCH_FLAGS);
            }
        }
    });

    // the visible emoji cells as UIA regions (screen px): Narrator reads each emoji and Invoke inserts it
    STATE.with_borrow(|s| {
        let Some(p) = s.as_ref() else { return };
        let mut org = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(hw, &mut org) };
        let regions = p
            .cell_rects
            .iter()
            
            .map(|(r, idx)| winrust_common::uia::Region {
                id: *idx as i32,
                name: p.items.get(*idx).map(|ch| ch.to_string()).unwrap_or_default(),
                rect: ((org.x + r.left) as f64, (org.y + r.top) as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64),
            })
            .collect();
        winrust_common::uia::set_regions(hw, regions);
    });

    BitBlt(wdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hw, &ps);
}

unsafe extern "system" fn edit_sub_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { emoji_edit_body(hw, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hw, msg, wp, lp) })
}

unsafe fn emoji_edit_body(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (parent, old) = STATE.with_borrow(|s| s.as_ref().map_or((null_mut(), 0), |p| (p.hwnd, p.edit_old)));
    if msg == WM_KEYDOWN {
        match wp as u16 {
            VK_ESCAPE => {
                DestroyWindow(parent);
                return 0;
            }
            VK_RETURN => {
                pick_selected();
                return 0;
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                let moved = STATE.with_borrow_mut(|s| {
                    let p = s.as_mut()?;
                    if p.items.is_empty() { return Some(false); }
                    let n = p.items.len();
                    p.sel = match wp as u16 {
                        VK_LEFT => p.sel.saturating_sub(1),
                        VK_RIGHT => (p.sel + 1).min(n - 1),
                        VK_UP => p.sel.saturating_sub(COLS),
                        VK_DOWN => (p.sel + COLS).min(n - 1),
                        _ => p.sel,
                    };
                    let row = p.sel / COLS;
                    if row < p.scroll { p.scroll = row; }
                    if row >= p.scroll + 6 { p.scroll = row.saturating_sub(5); }
                    Some(true)
                }).unwrap_or(false);
                if moved {
                    InvalidateRect(parent, null(), 0);
                    return 0;
                }
            }
            _ => {}
        }
    }
    if msg == WM_CHAR && matches!(wp, 13 | 27) {
        return 0;
    }
    if old != 0 {
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(old), hw, msg, wp, lp)
    } else {
        DefWindowProcW(hw, msg, wp, lp)
    }
}

unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { emoji_body(hw, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hw, msg, wp, lp) })
}

unsafe fn emoji_body(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == winrust_common::uia::invoke_msg() {
        // a UIA Invoke on an emoji cell: select it and run the same insert path a mouse click would
        let idx = wp;
        STATE.with_borrow_mut(|s| {
            if let Some(p) = s.as_mut() {
                if idx < p.items.len() {
                    p.sel = idx;
                }
            }
        });
        pick_selected();
        return 0;
    }
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hw);
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as i32;
            let code = ((wp >> 16) & 0xFFFF) as u32;
            if id == ID_SEARCH && code == 0x0300 /* EN_CHANGE */ {
                let edit = STATE.with_borrow(|s| s.as_ref().map_or(null_mut(), |p| p.edit));
                let len = GetWindowTextLengthW(edit).max(0) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32) as usize;
                let q = String::from_utf16_lossy(&buf[..got]);
                STATE.with_borrow_mut(|s| if let Some(p) = s.as_mut() { p.query = q; });
                refresh_items(hw);
            }
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let changed = STATE.with_borrow_mut(|s| {
                let p = s.as_mut()?;
                let h = p.cell_rects.iter().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|&(_, i)| i);
                Some(std::mem::replace(&mut p.hot, h) != h)
            }).unwrap_or(false);
            if changed {
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        winrust_common::touch::WM_GESTURENOTIFY => {
            winrust_common::touch::allow_vertical_pan(hw);
            DefWindowProcW(hw, msg, wp, lp)
        }
        winrust_common::touch::WM_GESTURE => {
            // one row per step of about 28 px, like the mouse wheel
            if let Some(steps) = winrust_common::touch::vertical_pan_steps(hw, lp, 28) {
                if steps != 0 {
                    let changed = STATE.with_borrow_mut(|s| {
                        let p = s.as_mut()?;
                        let rows = p.items.len().div_ceil(COLS);
                        let max_scroll = rows.saturating_sub(6);
                        let next = if steps < 0 { p.scroll.saturating_sub(steps.unsigned_abs() as usize) } else { (p.scroll + steps as usize).min(max_scroll) };
                        Some(std::mem::replace(&mut p.scroll, next) != next)
                    }).unwrap_or(false);
                    if changed {
                        InvalidateRect(hw, null(), 0);
                    }
                }
                0
            } else {
                DefWindowProcW(hw, msg, wp, lp)
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as u16) as i16;
            let changed = STATE.with_borrow_mut(|s| {
                let p = s.as_mut()?;
                let rows = p.items.len().div_ceil(COLS);
                let max_scroll = rows.saturating_sub(6);
                let next = if delta > 0 { p.scroll.saturating_sub(1) } else { (p.scroll + 1).min(max_scroll) };
                Some(std::mem::replace(&mut p.scroll, next) != next)
            }).unwrap_or(false);
            if changed {
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let hit = STATE.with_borrow_mut(|s| {
                let p = s.as_mut()?;
                if let Some(&(_, cat)) = p.tab_rects.iter().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom) {
                    p.cat = cat;
                    p.query.clear();
                    return Some((true, false, p.edit));
                }
                if let Some(&(_, idx)) = p.cell_rects.iter().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom) {
                    p.sel = idx;
                    return Some((false, true, null_mut()));
                }
                None
            });
            if let Some((tab, picked, edit)) = hit {
                if tab {
                    SetWindowTextW(edit, super::wide("").as_ptr());
                    refresh_items(hw);
                    SetFocus(edit);
                } else if picked {
                    pick_selected();
                }
            }
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) == 0 /* WA_INACTIVE */ => {
            DestroyWindow(hw);
            0
        }
        WM_DESTROY => {
            winrust_common::uia::detach(hw);
            STATE.with_borrow_mut(|s| {
                if let Some(p) = s.take() {
                    if !p.font_ui.is_null() { DeleteObject(p.font_ui as _); }
                    if !p.font_emoji.is_null() { DeleteObject(p.font_emoji as _); }
                }
            });
            OPEN.store(false, Relaxed);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

/// Opens (or closes if already open) the Win+. emoji & symbol picker near the pointer.
pub unsafe fn show(_bar: HWND) {
    if OPEN.swap(true, Relaxed) {
        if let Some(hw) = STATE.with_borrow(|s| s.as_ref().map(|p| p.hwnd)) {
            DestroyWindow(hw);
        }
        return;
    }
    let target = GetForegroundWindow();
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let work = if GetMonitorInfoW(mon, &mut mi) != 0 {
        mi.rcWork
    } else {
        RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }
    };
    let (w, h) = (340, 344);
    let (x, y) = place_popup(pt, w, h, work);

    let inst = GetModuleHandleW(null());
    let cls = super::wide("WinRustEmoji");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: inst,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: cls.as_ptr(),
        ..std::mem::zeroed()
    };
    RegisterClassW(&wc);

    let hw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        cls.as_ptr(),
        null(),
        WS_POPUP | WS_VISIBLE,
        x, y, w, h,
        null_mut(), null_mut(), inst, null(),
    );
    winrust_common::uia::attach_tree(hw, "WinRust Emoji Picker");
    if hw.is_null() {
        OPEN.store(false, Relaxed);
        return;
    }
    let round = 2i32; // DWMWCP_ROUND
    DwmSetWindowAttribute(hw, 33, &round as *const _ as *const _, 4);

    let font_ui = CreateFontW(-14, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, super::wide("Segoe UI").as_ptr());
    let font_emoji = CreateFontW(-22, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, super::wide("Segoe UI Emoji").as_ptr());

    let edit = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        super::wide("EDIT").as_ptr(),
        null(),
        WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
        10, 10, w - 20, 26,
        hw, ID_SEARCH as isize as HMENU, inst, null(),
    );
    SendMessageW(edit, WM_SETFONT, font_ui as usize, 1);
    let cue = super::wide(t!("Поиск эмодзи (fire, smile, 火, 笑…)", "Search emoji (fire, smile, arrow…)", ja: "絵文字を検索 (fire, smile…)", pt: "Buscar emoji (fire, smile…)", zh: "搜索表情或符号（笑、火、箭头、fire…）"));
    SendMessageW(edit, 0x1501 /* EM_SETCUEBANNER */, 1, cue.as_ptr() as isize);
    let edit_old = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_sub_proc as *const () as isize);

    let recents = RECENTS.with_borrow(|r| r.clone());
    let items = filter_emojis("", Cat::All, &recents);
    STATE.set(Some(Picker {
        hwnd: hw,
        target,
        edit,
        cat: Cat::All,
        query: String::new(),
        items,
        sel: 0,
        hot: None,
        scroll: 0,
        tab_rects: vec![],
        cell_rects: vec![],
        font_ui,
        font_emoji,
        edit_old,
    }));
    crate::force_fg(hw);
    SetFocus(edit);
    InvalidateRect(hw, null(), 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_filter_matches_bilingual_keywords_and_recents_first() {
        let mut recents = vec![];
        record_recent(&mut recents, "🚀");
        record_recent(&mut recents, "🔥");
        record_recent(&mut recents, "🚀");
        assert_eq!(recents, ["🚀", "🔥"]);

        let all = filter_emojis("", Cat::All, &recents);
        assert_eq!(all[0], "🚀");
        assert_eq!(all[1], "🔥");
        assert_eq!(all.iter().filter(|&&c| c == "🚀").count(), 1);

        assert!(filter_emojis("fire", Cat::All, &[]).contains(&"🔥"));
        assert!(filter_emojis("箭头", Cat::All, &[]).contains(&"→"));
        assert!(filter_emojis("", Cat::Symbols, &[]).contains(&"✅"));
        assert!(!filter_emojis("", Cat::Symbols, &[]).contains(&"😀"));
    }

    #[test]
    fn popup_clamps_inside_monitor_work_area() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let (x, y) = place_popup(POINT { x: 10, y: 10 }, 340, 344, work);
        assert!(x >= 8 && y >= 8 && x + 340 <= 1920 && y + 344 <= 1040);
        let (x2, y2) = place_popup(POINT { x: 1910, y: 1030 }, 340, 344, work);
        assert!(x2 >= 8 && y2 >= 8 && x2 + 340 <= 1920 && y2 + 344 <= 1040);
    }
}
