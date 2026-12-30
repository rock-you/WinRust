//! Hover preview popup lifecycle, layout, and window procedure.

use super::*;
use super::preview_draw::{paint_pv, register_pv_cards, release_pv};
use super::preview_state::{DRAG_CARD, HoldInput, HoldStep, PV, PV_AWAY, PV_BAR, PV_BTN, PV_GEN, PV_HOLD, PVWND, PreviewCard, PreviewHold, PvState, layout_pv_rects, step_hold, strip_flags};
use super::thumbbar::{self, TbButton};
use super::preview_click::release;
use super::siblings::{holds_hot, initial_preview_sel, pair_with_button, prepare_preview_pairs, sibling_group, single_button_pairs};

thread_local! {
    // the app button of the preview card under the pointer: the bar animates it while the previews are open
    static PV_HOT: Cell<i32> = const { Cell::new(NONE) };
}

/// The app button a hovered preview card stands for, while previews are open over `bar`: the bar draws its
/// hover animation for it, and NONE clears it again.
pub(crate) fn pv_hot_on(bar: HWND) -> i32 {
    if PV_BAR.get() == bar { PV_HOT.get() } else { NONE }
}
/// Shows the windows (and any snap groups containing them) of app button `btn` as live previews above it.
/// In the split modes the previews cover the run of adjacent same-program buttons, each card mapped to its
/// button. False when it has no windows (the caller shows the tip).
pub(crate) unsafe fn show_preview(btn: i32, cx: i32) -> bool {
    let pairs = if uncombine() { sibling_group(btn, None) } else { single_button_pairs(btn) };
    show_preview_inner(null_mut(), btn, cx, false, pairs)
}

/// `show_preview` over the bar `bar` of another monitor, of the windows that button stands for there (#2550).
pub(crate) unsafe fn show_preview_on(bar: HWND, btn: i32, cx: i32, wins: Vec<HWND>) -> bool {
    let pairs = if uncombine() { sibling_group(btn, Some(bar)) } else { pair_with_button(wins, btn) };
    show_preview_inner(bar, btn, cx, false, pairs)
}

/// Same as `show_preview`, but waits for the pointer to reach it (instead of hiding after 300 ms) so triggering from a tall menu header works (#713).
pub(crate) unsafe fn show_preview_pinned(btn: i32, cx: i32) -> bool {
    let pairs = if uncombine() { sibling_group(btn, None) } else { single_button_pairs(btn) };
    show_preview_inner(null_mut(), btn, cx, true, pairs)
}

unsafe fn show_preview_inner(bar: HWND, btn: i32, cx: i32, pinned: bool, pairs: Vec<(HWND, i32)>) -> bool {
    // every card must stay mapped to its own button while dead windows drop and the seen order re-sorts them
    let pairs = prepare_preview_pairs(pairs, |w| IsWindow(w) != 0);
    let pv = PVWND.get();
    if pairs.is_empty() || pv.is_null() || btn <= 0 {
        return false;
    }
    let wins: Vec<HWND> = pairs.iter().map(|&(w, _)| w).collect();
    let win_btn: HashMap<isize, i32> = pairs.iter().map(|&(w, b)| (w as isize, b)).collect();
    let groups = snap_group::groups_for_windows(&wins);
    let mut cards: Vec<PreviewCard> = Vec::with_capacity(groups.len() + wins.len());
    let mut card_btns: Vec<i32> = Vec::with_capacity(cards.capacity());
    for g in groups {
        let Some(first) = g.members.first().map(|m| m.hwnd) else { continue; };
        let focus = g.members.iter().map(|m| m.hwnd).find(|w| wins.contains(w)).unwrap_or(first);
        let members = g.members.into_iter().map(|m| (m.hwnd, m.rect)).collect();
        cards.push(PreviewCard::Group { members, work: g.work, focus });
        card_btns.push(win_btn.get(&(focus as isize)).copied().unwrap_or(btn));
    }
    for (w, b) in pairs {
        cards.push(PreviewCard::Window(w));
        card_btns.push(b);
    }
    // the cards line up left to right like the buttons they stand for (a stable sort keeps the classic
    // preview's seen order, all of whose cards share the one button)
    let mut laid: Vec<(PreviewCard, i32)> = cards.into_iter().zip(card_btns).collect();
    laid.sort_by_key(|(_, b)| *b);
    let (cards, card_btns): (Vec<PreviewCard>, Vec<i32>) = laid.into_iter().unzip();
    let hold = if pinned {
        if mouse_down() { PreviewHold::WaitingRelease } else { PreviewHold::Pinned(GetForegroundWindow() as isize) }
    } else {
        PreviewHold::Hover
    };
    PV_BAR.set(bar);
    PV_BTN.set(btn);
    PV_AWAY.set(0);
    PV_HOLD.set(hold);
    if bar.is_null() { crate::fullscreen::keep_bar_awake(); } else { crate::second::keep_bar_awake(bar); }
    layout_cards(pv, cards, cx, card_btns);
    SetTimer(pv, 1, if pinned { 50 } else { 150 }, None); // hides it once the pointer has left (or the user clicks away when pinned)
    // Refresh SMTC in the background so media controls work even when Dynamic Island / Quick Settings haven't polled yet.
    let pv_raw = pv as usize;
    crate::shared::spawn(move || {
        crate::quick::read_media();
        unsafe { PostMessageW(pv_raw as HWND, PV_MEDIA_REFRESH, 0, 0); }
    });
    true
}

pub(super) unsafe fn layout_cards(pv: HWND, cards: Vec<PreviewCard>, cx: i32, btns: Vec<i32>) {
    let tb = thumbbar::for_cards(&cards);
    let media = strip_flags(&cards, &tb);
    layout_with_media(pv, cards, cx, media, tb, btns);
}

unsafe fn layout_with_media(pv: HWND, cards: Vec<PreviewCard>, cx: i32, media: Vec<bool>, tb: Vec<Vec<TbButton>>, btns: Vec<i32>) {
    let group_n = cards.iter().filter(|c| c.is_group()).count();
    let win_n = cards.len() - group_n;
    let pad = sc(GAP);
    // shortcut: over another monitor's bar the cards keep the main bar's scale; scale them per monitor if asked
    let other = crate::second::bar_and_monitor(PV_BAR.get());
    let (ml, mt, scw, sch) = match other {
        Some((_, m)) => (m[0], m[1], m[2] - m[0], m[3] - m[1]),
        None => (crate::barmon::left(), crate::barmon::top(), crate::barmon::width(), crate::barmon::height()),
    };
    let group_ch = sc(CARD_H);
    let win_ch = sc(CARD_H + if media.iter().any(|&b| b) { MEDIA_H } else { 0 });
    let (rects, sep_y, w, h) = layout_pv_rects(group_n, win_n, scw - sc(16) - 2 * pad, sch / 2, sc(CARD_W), group_ch, win_ch, sc(GAP), pad);
    let mut old = PV.take();
    let epoch = PV_GEN.get().wrapping_add(1);
    PV_GEN.set(epoch);
    release_pv(&mut old);
    SetWindowRgn(pv, CreateRoundRectRgn(0, 0, w + 1, h + 1, rr(18), rr(18)), 1);
    if let Some((bar, _)) = other {
        let (x, y) = crate::second::preview_pos([ml, mt, ml + scw, mt + sch], [bar.left, bar.top, bar.right, bar.bottom], w, h, cx, sc(6), sc(4), crate::second::edge_of(PV_BAR.get()));
        SetWindowPos(pv, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    } else if vert() {
        let y = (cx - h / 2).min(mt + sch - h - sc(4)).max(mt + sc(4));
        SetWindowPos(pv, HWND_TOPMOST, side_x(w), y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    } else {
        let x = (cx - w / 2).min(ml + scw - w - sc(4)).max(ml + sc(4));
        SetWindowPos(pv, HWND_TOPMOST, x, if at_top() { mt + bar_h() - bar_off() + sc(6) } else { bar_top() + bar_off() - h - sc(6) }, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    let (thumbs, icons) = register_pv_cards(pv, &cards, &rects, &media);
    if PV_GEN.get() == epoch {
        let sel = initial_preview_sel(&btns, PV_BTN.get());
        PV.set(PvState { cards, rects, thumbs, icons, sep_y, sel, media, media_hot: None, tb, btns, cx });
        InvalidateRect(pv, null(), 0);
    } else {
        let mut stale = PvState { thumbs, icons, ..PvState::default() };
        release_pv(&mut stale);
    }
}

/// The app button whose previews are open (NONE: none are).
pub(crate) fn preview_of() -> i32 {
    PV_BTN.get()
}

/// True while taskbar window previews are open over the primary bar.
pub(crate) unsafe fn preview_open_on_primary() -> bool {
    let pv = PVWND.get();
    PV_BAR.get().is_null() && (PV_BTN.get() != NONE || (!pv.is_null() && IsWindowVisible(pv) != 0))
}

/// True while taskbar window previews are open over the secondary bar `bar`.
pub(crate) unsafe fn preview_open_on_bar(bar: HWND) -> bool {
    let pv = PVWND.get();
    !bar.is_null() && PV_BAR.get() == bar && (PV_BTN.get() != NONE || (!pv.is_null() && IsWindowVisible(pv) != 0))
}

pub(crate) unsafe fn hide_preview() {
    let prev_bar = PV_BAR.get();
    let was_open = PV_BTN.get() != NONE || (!PVWND.get().is_null() && IsWindowVisible(PVWND.get()) != 0);
    if DRAG_CARD.take().is_some() && GetCapture() == PVWND.get() { ReleaseCapture(); }
    let pv = PVWND.get();
    if !pv.is_null() && IsWindowVisible(pv) != 0 {
        KillTimer(pv, 1);
        ShowWindow(pv, SW_HIDE);
    }
    preview_material::release(pv);
    let mut old = PV.take();
    PV_GEN.set(PV_GEN.get().wrapping_add(1));
    release_pv(&mut old);
    PV_BTN.set(NONE);
    PV_BAR.set(null_mut());
    PV_AWAY.set(0);
    PV_HOLD.set(PreviewHold::Hover);
    if was_open {
        if prev_bar.is_null() { crate::fullscreen::keep_bar_awake(); } else { crate::second::keep_bar_awake(prev_bar); }
        // the bar animates the pointer's card's button while the previews are open: stop that
        let bar = if prev_bar.is_null() { BAR.load(Relaxed) as HWND } else { prev_bar };
        PV_HOT.set(NONE);
        if !bar.is_null() { InvalidateRect(bar, null(), 0); }
    }
}

pub(crate) unsafe extern "system" fn pv_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
    match msg {
        WM_PAINT => {
            let epoch = PV_GEN.get();
            let mut state = PV.take();
            paint_pv(hwnd, &state);
            if PV_GEN.get() == epoch {
                PV.set(state);
            } else {
                release_pv(&mut state);
            }
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        CARD_ICON_READY => take_exe_icons(),
        PV_MEDIA_REFRESH => {
            if IsWindowVisible(hwnd) == 0 { return 0; }
            let (cards, had_media, cx, btns) = PV.with_borrow(|p| (p.cards.clone(), p.media.clone(), p.cx, p.btns.clone()));
            if cards.is_empty() { return 0; }
            let tb = thumbbar::for_cards(&cards);
            let media = strip_flags(&cards, &tb);
            if media != had_media {
                layout_with_media(hwnd, cards, cx, media, tb, btns);
            } else if had_media.iter().any(|&b| b) {
                PV.with_borrow_mut(|p| {
                    p.tb = tb;
                    if let Some((k, j)) = p.media_hot {
                        let btns = p.tb.get(k).map_or(&[][..], Vec::as_slice);
                        if !btns.is_empty() && !btns.get(j as usize).is_some_and(TbButton::interactive) {
                            p.media_hot = None;
                        }
                    }
                });
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_LBUTTONDOWN => super::preview_state::begin_drag(hwnd, x, y),
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            DRAG_CARD.set(None);
            if msg == WM_CANCELMODE && GetCapture() == hwnd { ReleaseCapture(); }
        }
        WM_MOUSEMOVE => {
            let (old_sel, new_sel, old_mh, new_mh) = PV.with_borrow_mut(|p| {
                let (old_sel, old_mh) = (p.sel, p.media_hot);
                let k = card_at(&p.rects, x, y);
                let mh = k.filter(|&idx| p.media.get(idx).copied().unwrap_or(false)).and_then(|idx| {
                    let n = p.tb.get(idx).map_or(0, Vec::len); // the app's own buttons replace the media glyphs
                    let hit = if n > 0 { tb_hit(&p.rects[idx], n, x, y).filter(|&j| p.tb[idx][j as usize].interactive()) } else { media_hit(&p.rects[idx], x, y) };
                    hit.map(|b| (idx, b))
                });
                p.sel = k;
                p.media_hot = mh;
                (old_sel, k, old_mh, mh)
            });
            thread_local!(static ON_X: Cell<bool> = const { Cell::new(false) });
            let on_x = PV.with_borrow(|p| new_sel.is_some_and(|k| close_hot(hwnd, &p.rects[k])));
            if ON_X.replace(on_x) != on_x || old_sel != new_sel || old_mh != new_mh {
                PV.with_borrow(|p| invalidate_cards(hwnd, &p.rects, &[old_sel, new_sel, old_mh.map(|m| m.0), new_mh.map(|m| m.0)]));
            }
            // the bar animates the button of the card under the pointer
            let link = new_sel.and_then(|k| PV.with_borrow(|p| p.btns.get(k).copied())).unwrap_or(NONE);
            if PV_HOT.replace(link) != link {
                let bar = if PV_BAR.get().is_null() { BAR.load(Relaxed) as HWND } else { PV_BAR.get() };
                if !bar.is_null() { InvalidateRect(bar, null(), 0); }
            }
        }
        WM_LBUTTONUP | WM_MBUTTONUP => release(hwnd, msg, x, y),
        WM_TIMER if wp == 1 => {
            if DRAG_CARD.get().is_some() && GetCapture() == hwnd { return 0; }
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            let mut wr: RECT = zeroed();
            GetWindowRect(hwnd, &mut wr);
            let inside = pt.x >= wr.left && pt.x < wr.right && pt.y >= wr.top && pt.y < wr.bottom;
            let hold = PV_HOLD.get();
            let input = HoldInput {
                inside,
                on_btn: if PV_BAR.get().is_null() {
                    PV.with_borrow(|p| holds_hot(&p.btns, PV_BTN.get(), HOT.get()))
                } else {
                    let (bar, h) = crate::second::hovered();
                    bar == PV_BAR.get() && PV.with_borrow(|p| holds_hot(&p.btns, PV_BTN.get(), h))
                },
                down: hold != PreviewHold::Hover && mouse_down(),
                esc: hold != PreviewHold::Hover && GetAsyncKeyState(VK_ESCAPE as i32) < 0,
                fly_open: fly::any_open(),
                fg: if hold != PreviewHold::Hover { GetForegroundWindow() as isize } else { 0 },
            };
            match step_hold(hold, PV_AWAY.get(), now_ms(), input) {
                HoldStep::Keep(next, away) => {
                    PV_HOLD.set(next);
                    PV_AWAY.set(away);
                    if hold != PreviewHold::Hover && next == PreviewHold::Hover {
                        SetTimer(hwnd, 1, 150, None);
                    }
                }
                HoldStep::Hide => hide_preview(),
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
