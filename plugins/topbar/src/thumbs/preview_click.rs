//! A button released over the previews: drop a dragged card, a media or thumbnail button, close, or bring forward.

use super::*;
use super::preview_state::{DRAG_CARD, PV, PV_AWAY, PV_BAR, PV_HOLD, PreviewCard, PreviewHold, move_card};
use super::preview_wnd::layout_cards;
use super::thumbbar;

pub(super) unsafe fn release(hwnd: HWND, msg: u32, x: i32, y: i32) {
    if msg == WM_LBUTTONUP && let Some((source, sx, sy)) = DRAG_CARD.take() {
        if GetCapture() == hwnd { ReleaseCapture(); }
        if (sx - x).abs() >= sc(4) || (sy - y).abs() >= sc(4) {
            let (mut cards, mut btns, cx, to) = PV.with_borrow(|p| (p.cards.clone(), p.btns.clone(), p.cx, card_at(&p.rects, x, y)));
            let from = cards.iter().position(|c| c.window_hwnd() == Some(source));
            if to.is_some_and(|k| move_card(&mut cards, source, k)) && let Some(f) = from {
                let b = btns.remove(f);
                btns.insert(to.unwrap().min(btns.len()), b);
                crate::buttons::order_previews(&cards.iter().filter_map(PreviewCard::window_hwnd).collect::<Vec<_>>());
                layout_cards(hwnd, cards, cx, btns);
            }
            return;
        }
    }
    if msg == WM_LBUTTONUP && PV_HOLD.get() == PreviewHold::WaitingRelease {
        // a header click released over a card (e.g. top bar or multi-row grid) must not pick or close that window
        PV_HOLD.set(PreviewHold::Hover);
        PV_AWAY.set(0);
        SetTimer(hwnd, 1, 150, None);
        return;
    }
    let Some((k, card, r, media)) = PV.with_borrow(|p| card_at(&p.rects, x, y).map(|k| (k, p.cards[k].clone(), p.rects[k], p.media.get(k).copied().unwrap_or(false)))) else { return };
    if msg == WM_LBUTTONUP && media {
        let tb = PV.with_borrow(|p| p.tb.get(k).cloned().unwrap_or_default());
        if tb.is_empty() {
            if let Some(j) = media_hit(&r, x, y) {
                crate::quick::media(j);
                InvalidateRect(hwnd, null(), 0);
                return;
            }
        } else if let Some(j) = tb_hit(&r, tb.len(), x, y) {
            let btn = &tb[j as usize];
            if !btn.interactive() {
                return;
            }
            if let Some(w) = card.window_hwnd() {
                thumbbar::click(w, btn.id);
            }
            if btn.dismiss_on_click() {
                hide_preview();
            } else {
                InvalidateRect(hwnd, null(), 0);
            }
            return;
        }
    }
    let c = close_rect(&r);
    let is_close = msg == WM_MBUTTONUP || (x >= c.left && x < c.right && y >= c.top && y < c.bottom);
    match card {
        PreviewCard::Group { members, focus, .. } => {
            let member_hwnds: Vec<HWND> = members.iter().map(|&(w, _)| w).collect();
            if is_close {
                for &w in &member_hwnds {
                    close_window(w);
                }
                let (mut rest, mut rest_btns, anchor) = PV.with_borrow(|p| (p.cards.clone(), p.btns.clone(), p.cx));
                if k < rest.len() && rest[k].is_group() {
                    rest.remove(k);
                    if k < rest_btns.len() { rest_btns.remove(k); }
                }
                let mut pruned = Vec::new();
                let mut pruned_btns = Vec::new();
                for (card, b) in rest.drain(..).zip(rest_btns.drain(..)) {
                    let keep = match &card { PreviewCard::Window(w) => !member_hwnds.contains(w), PreviewCard::Group { .. } => true };
                    if keep { pruned.push(card); pruned_btns.push(b); }
                }
                if pruned.is_empty() {
                    hide_preview();
                } else {
                    layout_cards(hwnd, pruned, anchor, pruned_btns);
                }
            } else {
                hide_preview();
                bring_group(&member_hwnds, Some(focus));
            }
        }
        PreviewCard::Window(w) => {
            if is_close {
                close_window(w);
                let (mut rest, mut rest_btns, anchor) = PV.with_borrow(|p| (p.cards.clone(), p.btns.clone(), p.cx));
                if rest.is_empty() {
                    return;
                }
                if k < rest.len() && rest[k].window_hwnd() == Some(w) {
                    rest.remove(k);
                    if k < rest_btns.len() { rest_btns.remove(k); }
                }
                let mut pruned = Vec::new();
                let mut pruned_btns = Vec::new();
                for (card, b) in rest.drain(..).zip(rest_btns.drain(..)) {
                    match card {
                        PreviewCard::Group { mut members, work, focus } => {
                            members.retain(|&(mw, _)| mw != w);
                            if members.len() >= 2 {
                                let next_focus = if members.iter().any(|&(mw, _)| mw == focus) { focus } else { members[0].0 };
                                pruned.push(PreviewCard::Group { members, work, focus: next_focus });
                                pruned_btns.push(b);
                            }
                        }
                        other => if other.window_hwnd() != Some(w) { pruned.push(other); pruned_btns.push(b); },
                    }
                }
                if pruned.is_empty() {
                    hide_preview();
                } else {
                    layout_cards(hwnd, pruned, anchor, pruned_btns);
                }
            } else {
                let bar = PV_BAR.get();
                hide_preview();
                crate::here::pressed(if bar.is_null() { BAR.load(Relaxed) as HWND } else { bar });
                crate::here::bring_here(w);
            }
        }
    }
}
