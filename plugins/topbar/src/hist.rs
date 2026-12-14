//! Win+V without Explorer (#171): the bar listens to the clipboard and keeps the last texts copied; Win+V lists them in a menu
//! and the picked one is put back on the clipboard and pasted into the window that had the focus. Supports pinning items
//! (Shift+click or "Pin latest", pinned entries stay on top and survive Clear) and single-entry removal (hover × / middle-click).
//! Text only, in memory only: nothing is written to disk, and copies a password manager marks as private are not kept.
use std::{cell::RefCell, sync::OnceLock, time::Duration};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const MAX: usize = 25;
const CF_UNICODETEXT: u32 = 13;

static PRIVATE_FORMATS: OnceLock<[u32; 3]> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub text: String,
    pub pinned: bool,
}

thread_local! {
    static HIST: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

/// Starts listening (WM_CLIPBOARDUPDATE comes to `bar`).
pub unsafe fn init(bar: HWND) {
    AddClipboardFormatListener(bar);
}

/// Keeps pinned entries at the top, moves newly copied unpinned text to the top of the unpinned section,
/// and caps unpinned entries at `MAX` (pinned entries are never evicted).
pub fn push_entry(v: &mut Vec<Entry>, s: String) {
    if s.trim().is_empty() {
        return;
    }
    if let Some(pos) = v.iter().position(|e| e.text == s) {
        if v[pos].pinned {
            return;
        }
        v.remove(pos);
    }
    let first_unpinned = v.iter().position(|e| !e.pinned).unwrap_or(v.len());
    v.insert(first_unpinned, Entry { text: s, pinned: false });
    let mut unpinned = 0usize;
    v.retain(|e| {
        if e.pinned {
            true
        } else {
            unpinned += 1;
            unpinned <= MAX
        }
    });
}

/// Toggles the pinned state of entry `idx` and keeps pinned items grouped at the top.
pub fn toggle_pin(v: &mut Vec<Entry>, idx: usize) {
    if idx >= v.len() {
        return;
    }
    let mut item = v.remove(idx);
    item.pinned = !item.pinned;
    if item.pinned {
        v.insert(0, item);
    } else {
        let first_unpinned = v.iter().position(|e| !e.pinned).unwrap_or(v.len());
        v.insert(first_unpinned, item);
    }
}

/// Removes all unpinned entries while preserving pinned ones.
pub fn clear_unpinned(v: &mut Vec<Entry>) {
    v.retain(|e| e.pinned);
}

fn format(name: &str) -> u32 {
    let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe { RegisterClipboardFormatW(w.as_ptr()) }
}

fn private_formats() -> &'static [u32; 3] {
    PRIVATE_FORMATS.get_or_init(|| [
        format("ExcludeClipboardContentFromMonitorProcessing"),
        format("CanIncludeInClipboardHistory"),
        format("Clipboard Viewer Ignore"),
    ])
}

/// Opens the clipboard with a short retry when the source application still briefly holds the lock.
unsafe fn open_clipboard_retry(bar: HWND) -> bool {
    for attempt in 0..4 {
        if OpenClipboard(bar) != 0 {
            return true;
        }
        if attempt < 3 {
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    false
}

/// WM_CLIPBOARDUPDATE: keeps the new text, unless the copying app asked clipboard history not to keep it.
pub unsafe fn on_update(bar: HWND) {
    let private = private_formats().iter().any(|&f| f != 0 && IsClipboardFormatAvailable(f) != 0);
    if private || IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 || !open_clipboard_retry(bar) {
        return;
    }
    let h = GetClipboardData(CF_UNICODETEXT);
    let mut s = None;
    if !h.is_null() {
        let p = GlobalLock(h as _) as *const u16;
        if !p.is_null() {
            let n = (0..GlobalSize(h as _) / 2).take_while(|&i| *p.add(i) != 0).count();
            s = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
            GlobalUnlock(h as _);
        }
    }
    CloseClipboard();
    if let Some(s) = s {
        HIST.with_borrow_mut(|v| push_entry(v, s));
    }
}

unsafe fn set_text(bar: HWND, s: &str) -> bool {
    let w: Vec<u16> = s.encode_utf16().chain([0]).collect();
    let g = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
    if g.is_null() {
        return false;
    }
    let p = GlobalLock(g) as *mut u16;
    std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
    GlobalUnlock(g);
    if !open_clipboard_retry(bar) {
        GlobalFree(g);
        return false;
    }
    EmptyClipboard();
    let ok = !SetClipboardData(CF_UNICODETEXT, g as _).is_null(); // the clipboard owns the memory from here on
    CloseClipboard();
    if !ok {
        GlobalFree(g);
    }
    ok
}

/// One line of the menu: the text on one line, cut to a readable length.
fn label(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 60 { format!("{}…", one.chars().take(60).collect::<String>()) } else { one }
}

/// Win+V: the history as a menu at the middle of the bar; the pick is pasted into the window that was in front.
/// Hover × (or middle-click) deletes a single entry; Shift+click toggles pin on any entry.
pub unsafe fn show(bar: HWND, cx: i32) {
    let target = GetForegroundWindow();
    let v = HIST.with_borrow(|v| v.clone());
    if v.is_empty() {
        let items = vec![crate::fly::MItem::new(winrust_common::t!("Буфер обмена пуст: скопируйте текст", "The clipboard history is empty: copy some text", ja: "クリップボードの履歴は空です。テキストをコピーしてください", pt: "O histórico da área de transferência está vazio: copie um texto", zh: "剪贴板历史为空：请复制一些文本"))];
        return crate::fly::menu(cx, None, items, |_| {});
    }
    let pin_hint = winrust_common::t!("Закреплено", "Pinned", ja: "ピン留め", pt: "Fixado", zh: "已固定");
    let mut items: Vec<crate::fly::MItem> = v
        .iter()
        .map(|e| {
            let mut m = crate::fly::MItem::new(label(&e.text)).closable();
            if e.pinned {
                m = m.on(true).hint(pin_hint);
            }
            m
        })
        .collect();
    let count = v.len();
    let top_pinned = v[0].pinned;
    items.push(
        crate::fly::MItem::new(if top_pinned {
            winrust_common::t!("Открепить верхнюю запись", "Unpin top item", ja: "先頭のピン留めを解除", pt: "Desafixar item do topo", zh: "取消固定首条")
        } else {
            winrust_common::t!("Закрепить последнюю запись (Shift+клик — любую)", "Pin latest item (Shift+click any)", ja: "最新をピン留め (Shift+クリックで任意)", pt: "Fixar último item (Shift+clique qualquer)", zh: "固定最新一条（Shift+点击固定任意条）")
        })
        .sep(),
    );
    let has_pinned = v.iter().any(|e| e.pinned);
    items.push(crate::fly::MItem::new(if has_pinned {
        winrust_common::t!("Очистить незакреплённые", "Clear unpinned", ja: "未固定をクリア", pt: "Limpar não fixados", zh: "清除未固定项")
    } else {
        winrust_common::t!("Очистить всё", "Clear all", ja: "すべてクリア", pt: "Limpar tudo", zh: "全部清除")
    }));
    let bar_id = bar as usize;
    crate::fly::menu(cx, None, items, move |i| {
        if i == count {
            HIST.with_borrow_mut(|h| toggle_pin(h, 0));
            return;
        }
        if i > count {
            HIST.with_borrow_mut(|h| clear_unpinned(h));
            return;
        }
        if GetKeyState(VK_SHIFT as i32) < 0 {
            HIST.with_borrow_mut(|h| toggle_pin(h, i));
            return;
        }
        let Some(e) = v.get(i) else { return };
        if set_text(bar_id as HWND, &e.text) && !target.is_null() {
            crate::force_fg(target);
            crate::keys(&[VK_CONTROL, b'V' as u16]);
        }
    });
    crate::fly::menu_closer(move |i| {
        HIST.with_borrow_mut(|h| {
            if i < h.len() {
                h.remove(i);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_newest_first_without_repeats() {
        let mut v = vec![];
        for s in ["a", "b", "a", " ", "c"] {
            push_entry(&mut v, s.to_string());
        }
        let texts: Vec<&str> = v.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, ["c", "a", "b"]);
        for i in 0..40 {
            push_entry(&mut v, i.to_string());
        }
        assert_eq!((v.len(), v[0].text.as_str()), (25, "39"));
        assert_eq!(label("x\n  y\tz"), "x y z");
        assert!(label(&"й".repeat(100)).ends_with('…'));
    }

    #[test]
    fn pinned_entries_stay_on_top_and_survive_clear_and_eviction() {
        let mut v = vec![];
        push_entry(&mut v, "keep".into());
        toggle_pin(&mut v, 0);
        for i in 0..30 {
            push_entry(&mut v, format!("item-{i}"));
        }
        assert!(v[0].pinned && v[0].text == "keep");
        assert_eq!(v.iter().filter(|e| !e.pinned).count(), MAX);
        clear_unpinned(&mut v);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].text, "keep");
    }
}
