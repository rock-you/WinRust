use crate::{
    APP, DECODING, GEN, SCALE_GEN, TIMER_HQ, WM_IMG, WM_SCALED, start_decode,
    buttons, cache, decode, frame, go, load, open, title, view, wide,
};
use crate::render::{cancel_hq, paint, spawn_hq_scale, wanted_scale, wheel_zoom_factor, zoomed};
use std::{
    path::Path,
    ptr::null,
    sync::{Arc, atomic::Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        HiDpi::GetDpiForSystem,
        Input::KeyboardAndMouse::*,
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, FOF_ALLOWUNDO, FO_DELETE, HDROP, SHFileOperationW, SHFILEOPSTRUCTW},
        WindowsAndMessaging::*,
    },
};

/// Moves the current file to the Recycle Bin (Explorer asks first) and shows the next picture.
fn delete_current(hwnd: HWND) {
    // the previous picture stays on screen while the next one decodes: never delete what was not shown yet
    let Some(p) = APP.with_borrow(|a| a.files.get(a.idx).filter(|_| a.note != "...").cloned()) else { return };
    let mut from = wide(&p.to_string_lossy());
    from.push(0); // the list ends with a double NUL
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    (op.hwnd, op.wFunc, op.pFrom, op.fFlags) = (hwnd, FO_DELETE, from.as_ptr(), FOF_ALLOWUNDO as u16);
    if unsafe { SHFileOperationW(&mut op) } == 0 && op.fAnyOperationsAborted == 0 {
        APP.with_borrow_mut(|a| {
            a.files.remove(a.idx);
            a.idx = a.idx.min(a.files.len().saturating_sub(1));
            a.img = None;
        });
        load(hwnd);
    }
}

/// Does what a key or an on-screen button asks for.
pub(crate) fn run(hwnd: HWND, act: KeyAction) {
    match act {
        KeyAction::Close => unsafe { DestroyWindow(hwnd); },
        KeyAction::Next => go(hwnd, |i, n| (i + 1).min(n.saturating_sub(1))),
        KeyAction::Prev => go(hwnd, |i, _| i.saturating_sub(1)),
        KeyAction::First => go(hwnd, |_, _| 0),
        KeyAction::Last => go(hwnd, |_, n| n.saturating_sub(1)),
        KeyAction::Delete => delete_current(hwnd),
        KeyAction::ActualSize | KeyAction::Fit => {
            let one = act == KeyAction::ActualSize;
            cancel_hq(hwnd);
            APP.with_borrow_mut(|a| {
                a.immediate_hq = !one;
                (a.zoom, a.off) = (if one { Some(1.0) } else { None }, (0.0, 0.0));
            });
            unsafe { InvalidateRect(hwnd, null(), 0) };
            title(hwnd);
        }
        KeyAction::Rotate(cw) => {
            // R: a quarter turn right (Shift: left); the view fits again
            cancel_hq(hwnd);
            APP.with_borrow_mut(|a| {
                if let Some(i) = a.img.as_ref() {
                    a.img = Some(Arc::new(decode::turned(i, cw)));
                    a.img_gen = a.img_gen.wrapping_add(1);
                    (a.zoom, a.off) = (None, (0.0, 0.0));
                    a.small.clear();
                    a.immediate_hq = true;
                }
            });
            unsafe { InvalidateRect(hwnd, null(), 0) };
            title(hwnd);
        }
    }
}

pub(crate) unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == winrust_common::style::msg() {
            frame::refresh(hwnd);
            winrust_common::icons::apply(hwnd, 1);
            return 0;
        }
        if let Some(r) = buttons::message(hwnd, msg, wp, lp) {
            return r;
        }
        let client = || {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            (rc.right as f64, rc.bottom as f64)
        };
        match msg {
            WM_CREATE => {
                let dpi = GetDpiForSystem() as i32;
                let f = CreateFontW(-(18 * dpi / 96), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::sans_face()).as_ptr());
                APP.with_borrow_mut(|a| (a.dpi, a.font) = (dpi, f as isize));
                DragAcceptFiles(hwnd, 1);
                0
            }
            WM_THEMECHANGED | WM_SETTINGCHANGE => {
                let result = DefWindowProcW(hwnd, msg, wp, lp);
                frame::refresh(hwnd);
                result
            }
            WM_PAINT => {
                paint(hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_SIZE => {
                InvalidateRect(hwnd, null(), 0);
                title(hwnd); // a fitted picture changes its zoom with the window
                0
            }
            WM_DROPFILES => {
                let d = wp as HDROP;
                let mut buf = [0u16; 1024];
                let n = DragQueryFileW(d, 0, buf.as_mut_ptr(), buf.len() as u32) as usize;
                DragFinish(d);
                open(hwnd, Path::new(&String::from_utf16_lossy(&buf[..n])));
                0
            }
            WM_IMG => {
                let (g, r) = *Box::from_raw(lp as *mut (u32, Result<decode::Img, String>));
                DECODING.fetch_sub(1, Relaxed);
                if g != GEN.load(Relaxed) {
                    start_decode(hwnd); // skipped while the decoders were busy
                } else {
                    cancel_hq(hwnd);
                    APP.with_borrow_mut(|a| match r {
                        Ok(i) => {
                            a.img_gen = a.img_gen.wrapping_add(1); // new pixels: the scaled copy is stale even at the same size (#510)
                            a.small.clear();
                            a.immediate_hq = true;
                            (a.img, a.note) = (Some(Arc::new(i)), String::new())
                        }
                        Err(e) => (a.img, a.note) = (None, winrust_common::tf!("Не удалось открыть это изображение: {}", "Cannot open this picture: {}", ja: "この画像を開けません: {}", pt: "Não foi possível abrir esta imagem: {}", zh: "无法打开这张图片：{}", es: "No se puede abrir esta imagen: {}", de: "Dieses Bild kann nicht geöffnet werden: {}", fr: "Impossible d’ouvrir cette image : {}", tr: "Bu resim açılamadı: {}", tw: "無法開啟此圖片：{}", uk: "Не вдалося відкрити це зображення: {}", e)),
                    });
                    InvalidateRect(hwnd, null(), 0);
                    title(hwnd);
                }
                0
            }
            WM_SCALED => {
                let (g, key, px) = *Box::from_raw(lp as *mut (u32, cache::ScaleKey, Vec<u8>));
                if g == SCALE_GEN.load(Relaxed) {
                    let applied = APP.with_borrow_mut(|a| {
                        if a.img_gen == key.shot {
                            a.small.set(key, px);
                            a.pending_scale = None;
                            true
                        } else {
                            false
                        }
                    });
                    if applied {
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                0
            }
            WM_TIMER => {
                if wp == TIMER_HQ {
                    KillTimer(hwnd, TIMER_HQ);
                    let (cw, ch) = client();
                    let job = APP.with_borrow_mut(|a| {
                        let (key, _, _) = wanted_scale(a, cw as i32, ch as i32)?;
                        if a.small.get(key).is_some() || a.pending_scale == Some(key) {
                            return None;
                        }
                        let img = a.img.clone()?;
                        a.pending_scale = Some(key);
                        Some((img, key))
                    });
                    if let Some((img, key)) = job {
                        spawn_hq_scale(hwnd, img, key);
                    }
                }
                0
            }
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: (lp & 0xFFFF) as i16 as i32, y: (lp >> 16) as i16 as i32 };
                ScreenToClient(hwnd, &mut p);
                let (cw, ch) = client();
                let k = wheel_zoom_factor((wp >> 16) as i16);
                cancel_hq(hwnd);
                APP.with_borrow_mut(|a| {
                    a.immediate_hq = false;
                    if let (Some(i), Some((z, x, y))) = (&a.img, view(a, cw, ch)) {
                        let z2 = zoomed(z, k, (cw / i.w as f64).min(ch / i.h as f64));
                        // keep the image point under the cursor where it is
                        let (u, v) = ((p.x as f64 - x) / z, (p.y as f64 - y) / z);
                        a.off = (p.x as f64 - u * z2 - (cw - i.w as f64 * z2) / 2.0, p.y as f64 - v * z2 - (ch - i.h as f64 * z2) / 2.0);
                        a.zoom = Some(z2);
                    }
                });
                InvalidateRect(hwnd, null(), 0);
                title(hwnd);
                0
            }
            WM_LBUTTONDOWN => {
                SetCapture(hwnd);
                APP.with_borrow_mut(|a| a.drag = Some(((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32)));
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                let moved = APP.with_borrow_mut(|a| {
                    let Some((px, py)) = a.drag else { return false };
                    a.immediate_hq = false;
                    a.off = (a.off.0 + (x - px) as f64, a.off.1 + (y - py) as f64);
                    a.drag = Some((x, y));
                    true
                });
                if moved {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                APP.with_borrow_mut(|a| a.drag = None);
                0
            }
            WM_LBUTTONDBLCLK => {
                cancel_hq(hwnd);
                APP.with_borrow_mut(|a| {
                    a.immediate_hq = a.zoom.is_some();
                    (a.zoom, a.off) = (a.zoom.is_none().then_some(1.0), (0.0, 0.0));
                });
                InvalidateRect(hwnd, null(), 0);
                title(hwnd);
                0
            }
            m if m == winrust_common::shortcuts::msg() => {
                winrust_common::shortcuts::reload();
                0
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                use winrust_common::shortcuts::{current_mods, snapshot};
                if let Some(act) = photo_key_action(&snapshot(), wp as u32, current_mods()) {
                    run(hwnd, act);
                }
                0
            }
            WM_DESTROY => {
                cancel_hq(hwnd);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}


#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum KeyAction { Close, Next, Prev, First, Last, Delete, ActualSize, Fit, Rotate(bool) }

/// Maps a key press in PhotoView to its action, keeping navigation alternatives free from other tools' shortcuts.
pub(crate) fn photo_key_action(table: &winrust_common::shortcuts::Table, vk: u32, mods: u32) -> Option<KeyAction> {
    use winrust_common::shortcuts::{ALL, Action, Tool};
    let is = |a: Action| table[a as usize].matches(mods, vk);
    if vk == VK_ESCAPE as u32 && mods == 0 {
        return Some(KeyAction::Close);
    }
    if is(Action::PhotoNext) { return Some(KeyAction::Next); }
    if is(Action::PhotoPrev) { return Some(KeyAction::Prev); }
    if is(Action::PhotoFirst) { return Some(KeyAction::First); }
    if is(Action::PhotoLast) { return Some(KeyAction::Last); }
    if is(Action::PhotoDelete) { return Some(KeyAction::Delete); }
    if is(Action::PhotoActualSize) { return Some(KeyAction::ActualSize); }
    if is(Action::PhotoFit) { return Some(KeyAction::Fit); }
    if is(Action::PhotoRotateCw) { return Some(KeyAction::Rotate(true)); }
    if is(Action::PhotoRotateCcw) { return Some(KeyAction::Rotate(false)); }
    let taken = |m: u32, k: u32| ALL.iter().any(|&a| a.tool() == Tool::PhotoView && table[a as usize].matches(m, k));
    if mods == 0 {
        return match vk as u16 {
            VK_SPACE | VK_NEXT if !taken(0, vk) => Some(KeyAction::Next),
            VK_BACK | VK_PRIOR if !taken(0, vk) => Some(KeyAction::Prev),
            k if k == b'0' as u16 && !taken(0, vk) => Some(KeyAction::Fit),
            _ => None,
        };
    }
    None
}

