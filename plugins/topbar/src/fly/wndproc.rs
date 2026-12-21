//! Flyout window procedure (split out of fly.rs).
use super::*;

// ---------- window proc ----------

pub(super) unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { fly_panel_body(hw, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hw, msg, wp, lp) })
}

pub(super) unsafe fn fly_panel_body(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TIMER && wp == 3 {
        anim_step(hw); // also for the fading-out ghost window
        return 0;
    }
    if hw != FH.get() {
        return DefWindowProcW(hw, msg, wp, lp); // ghost or a window still being created
    }
    let Some(k) = FLY.get() else { return DefWindowProcW(hw, msg, wp, lp) };
    if msg == winrust_common::uia::invoke_msg() {
        // a UIA Invoke on a flyout panel element (word = the rects(k) index, lParam = the center in client
        // px): synthesize a real mouse click there so the existing act_at handler runs the action unchanged
        let (cx, cy) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
        SendMessageW(hw, WM_LBUTTONDOWN, 1 /* MK_LBUTTON */, ((cx as i16 as isize) & 0xFFFF) | (((cy as i16 as isize) & 0xFFFF) << 16));
        SendMessageW(hw, WM_LBUTTONUP, 0, ((cx as i16 as isize) & 0xFFFF) | (((cy as i16 as isize) & 0xFFFF) << 16));
        return 0;
    }
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16 & 0xffff) as i16 as i32);
    match msg {
        READS_READY => deliver_reads(hw, k),
        WIFI_CHANGED if matches!(k, Kind::Quick | Kind::Wifi) => networks_changed(),
        BT_CHANGED if k == Kind::Bt => bt_devices_changed(),
        BRIGHTNESS_CHANGED if k == Kind::Quick => {
            BRIGHT_READ.with_borrow_mut(|slot| {
                slot.invalidate();
                slot.requested = true;
            });
            deliver_reads(hw, k);
        }
        WM_PAINT => {
            super::paint::paint(hw, k);
            fly_uia_regions(hw, k);
        }
        WM_ERASEBKGND => return 1,
        WM_APP_ICON => {
            ICON_POSTED.store(false, Release);
            if drain_ready_icons() {
                InvalidateRect(hw, null(), 0);
            }
        }
        WM_APP_APPS => {
            InvalidateRect(hw, null(), 0);
        }
        msg if msg == winrust_common::fg::WM_FORCE => {
            winrust_common::fg::take_foreground(hw);
            if k == Kind::Cal {
                focus_rem_edit();
            }
            return 0;
        }
        WM_MOUSEACTIVATE => return MA_ACTIVATE as LRESULT,
        WM_ACTIVATE if wp & 0xffff != 0 => {
            if k == Kind::Cal {
                focus_rem_edit();
            }
        }
        WM_ACTIVATE if wp & 0xffff == 0 && !PREVIEW.load(Relaxed) => {
            let other = lp as HWND;
            if !other.is_null() && IsChild(hw, other) != 0 {
                return 0;
            }
            // A file drag that began elsewhere (desktop icon, folder window) deactivates this panel with the button still
            // down: keep Start open so the drop can land on it, and close once the button is up (timer 6).
            if k == Kind::Start && GetAsyncKeyState(VK_LBUTTON as i32) < 0 {
                SetTimer(hw, 6, 150, None);
            } else {
                DEACT.set((Some(k), now_ms()));
                close();
            }
        }
        WM_COMMAND if k == Kind::Cal && (wp & 0xFFFF) == ID_REM_EDIT && ((wp >> 16) & 0xFFFF) == 0x0300 /* EN_CHANGE */ => {
            if let Some(s) = read_rem_edit() {
                REM_TEXT.set(s);
            }
            REM_PAST.set(false);
            InvalidateRect(hw, null(), 0);
        }
        WM_CTLCOLOREDIT if k == Kind::Cal && !REM_EDIT.get().is_null() && lp as HWND == REM_EDIT.get() => {
            let bg = rem_pill_bg();
            SetTextColor(wp as HDC, pal().text);
            SetBkColor(wp as HDC, bg);
            let (col, mut br) = REM_BRUSH.get();
            if br.is_null() || col != bg {
                if !br.is_null() {
                    DeleteObject(br as _);
                }
                br = CreateSolidBrush(bg);
                REM_BRUSH.set((bg, br));
            }
            return br as LRESULT;
        }
        WM_DESTROY => {
            destroy_rem_edit();
        }
        WM_TIMER if wp == 6 => {
            if GetAsyncKeyState(VK_LBUTTON as i32) >= 0 {
                KillTimer(hw, 6);
                if GetForegroundWindow() != hw {
                    close();
                }
            }
        }
        WM_DROPFILES => on_files(hw, wp as HDROP),
        WM_TIMER if wp == 2 => {
            InvalidateRect(hw, null(), 0);
        }
        WM_TIMER => {
            if k == Kind::Cal {
                crate::notif::refresh();
                // the grouped block's height follows its slots; a change re-places the panel above the bar
                let (w, h) = (sc(size(k).0), sc(size(k).1));
                let mut rc = zeroed::<RECT>();
                GetWindowRect(hw, &mut rc);
                if rc.bottom - rc.top != h {
                    SetWindowPos(hw, null_mut(), rc.left, pop_y(h) + sc(14), w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                    InvalidateRect(hw, null(), 0);
                }
            }
            if k == Kind::Quick {
                QUICK_READ.with_borrow_mut(|slot| slot.requested = true);
            }
            if k == Kind::Wifi && PASS.with_borrow(|p| p.is_none()) {
                NET_READ.with_borrow_mut(|slot| slot.requested = true);
            }
            if k == Kind::Bt {
                BT_READ.with_borrow_mut(|slot| slot.requested = true);
            }
            if matches!(k, Kind::Quick | Kind::Wifi | Kind::Bt) {
                deliver_reads(hw, k);
            }
            InvalidateRect(hw, null(), 0);
        }
        WM_MOUSEMOVE => {
            if let Some((t, down, _)) = TILE_GRAB.get() {
                TILE_GRAB.set(Some((t, down, (x, y))));
                InvalidateRect(hw, null(), 0);
            }
            if DRAG.get() != 0 {
                let want = if DRAG.get() == 1 { Act::VolSlide } else { Act::BrightSlide };
                if let Some((rc, a)) = rects(k).into_iter().find(|(_, a)| *a == want) {
                    slide(a, x, rc);
                }
            }
            let o = act_at(k, x, y).map(|a| a.1);
            if OVER.replace(o) != o || DRAG.get() != 0 {
                InvalidateRect(hw, null(), 0);
            }
        }
        WM_LBUTTONDOWN => {
            if GetForegroundWindow() != hw {
                force_fg(hw);
            }
            let hit = act_at(k, x, y);
            if CTX.with_borrow(|c| c.is_some()) && !matches!(hit, Some((_, Act::Ctx(_)))) {
                CTX.set(None); // a click beside the open menu only closes it
            } else if let Some((rc, a)) = hit {
                // a tile acts when the button comes up: until then it may be a drag
                if let Act::Tile(i) = a {
                    TILE_GRAB.set(Some((i, (x, y), (x, y))));
                    SetCapture(hw);
                } else {
                    run_act(a, rc, x);
                }
            }
            if FLY.get().is_some() {
                InvalidateRect(hw, null(), 0);
            }
        }
        WM_RBUTTONUP => {
            match (k, act_at(k, x, y)) {
                (Kind::Start, Some((_, Act::App(i)))) => app_menu(hw, i, x, y),
                (Kind::Wifi, Some((_, Act::Net(_) | Act::NetOff))) if PASS.with_borrow(|p| p.is_none()) => {
                    let i = if let Some((_, Act::Net(i))) = act_at(k, x, y) { i } else { NETS.with_borrow(|n| n.iter().position(|n| n.connected)).unwrap_or(0) };
                    if let Some(ssid) = NETS.with_borrow(|n| n.get(i).map(|n| n.ssid.clone())) {
                        // keep the menu inside the panel
                        let (pw, ph) = (sc(size(k).0), sc(size(k).1));
                        let mh = sc(12 + CTX_ROW * ctx_items(&ssid).len() as i32);
                        CTX.set(Some((ssid, x.min(pw - sc(CTX_W) - sc(8)).max(sc(8)), y.min(ph - mh - sc(8)).max(sc(8)), now_ms())));
                    }
                }
                _ => {}
            }
            InvalidateRect(hw, null(), 0);
        }
        // a middle click on a window's row closes that window, as on a bar button (#401)
        WM_MBUTTONUP if k == Kind::Menu => {
            if let Some((rc, Act::Menu(i) | Act::MenuClose(i))) = act_at(k, x, y) {
                if MITEMS.with_borrow(|m| m.get(i as usize).is_some_and(|it| it.close)) {
                    run_act(Act::MenuClose(i), rc, x);
                }
            }
        }
        WM_LBUTTONUP => {
            if let Some(g) = TILE_GRAB.take() {
                ReleaseCapture();
                match tile_under(x, y) {
                    // not moved: a click (a drag that came back to its own place does nothing)
                    Some(i) if i == g.0 && !dragging((g.0, g.1, (x, y))) => {
                        let (l, t) = tile_at(i);
                        run_act(Act::Tile(i), r(l, t, l + TILE_W, t + TILE_H), x);
                    }
                    Some(i) if i != g.0 => set_order(moved(order(), g.0, i)),
                    _ => {}
                }
                if FLY.get().is_some() {
                    InvalidateRect(hw, null(), 0);
                }
            }
            let d = DRAG.replace(0);
            if d != 0 {
                ReleaseCapture();
                if d == 2 {
                    set_brightness(BRIGHT.get());
                }
            }
        }
        WM_MOUSEWHEEL => {
            if k == Kind::Start {
                let up = (wp >> 16) as i16 > 0;
                SCROLL.set(if up { SCROLL.get().saturating_sub(2) } else { (SCROLL.get() + 2).min(filtered().len().saturating_sub(start_rows())) });
                InvalidateRect(hw, null(), 0);
            }
        }
        WM_KEYDOWN if k == Kind::Start && (wp == VK_DOWN as usize || wp == VK_UP as usize) => {
            // arrows move the row Enter opens; the list scrolls to keep it in view
            let n = filtered().len();
            if n > 0 {
                let s = if wp == VK_DOWN as usize { (SEL.get() + 1).min(n - 1) } else { SEL.get().saturating_sub(1) };
                SEL.set(s);
                SCROLL.set(SCROLL.get().min(s).max((s + 1).saturating_sub(start_rows())));
                InvalidateRect(hw, null(), 0);
            }
        }
        WM_CHAR => {
            let c = wp as u32;
            if k == Kind::Cal && c != 27 {
                // typing in the calendar goes to the reminder field
                REM_PAST.set(false);
                match c {
                    13 => rem_commit(),
                    8 => _ = REM_TEXT.with_borrow_mut(|t| t.pop()),
                    _ => if let Some(ch) = char::from_u32(c).filter(|_| c >= 32) { REM_TEXT.with_borrow_mut(|t| if t.chars().count() < 80 { t.push(ch) }) },
                }
            } else if k == Kind::Cal && REM_TEXT.with_borrow(|t| !t.is_empty()) {
                REM_TEXT.set(String::new()); // Esc clears the field first, the next one closes
            } else if c == 27 {
                if CTX.with_borrow(|c| c.is_some()) {
                    CTX.set(None);
                } else if PASS.with_borrow(|p| p.is_some()) {
                    PASS.set(None);
                } else if k == Kind::Start && QUERY.with_borrow(|q| !q.is_empty()) {
                    QUERY.set(String::new()); // Esc clears the search first, the next one closes
                    QUERY_GEN.set(QUERY_GEN.get().wrapping_add(1));
                    SCROLL.set(0);
                    SEL.set(0);
                } else {
                    close();
                    return 0;
                }
            } else if k == Kind::Wifi && PASS.with_borrow(|p| p.is_some()) {
                if c == 13 {
                    if let Some((i, p)) = PASS.take() {
                        NETS.with_borrow(|n| wifi_join(&n[i], &p));
                    }
                } else if let Some(p) = PASS.with_borrow_mut(|p| p.as_mut().map(|p| &mut p.1 as *mut String)) {
                    let p = &mut *p;
                    if c == 8 {
                        p.pop();
                    } else if let Some(ch) = char::from_u32(c).filter(|_| c >= 32) {
                        p.push(ch);
                    }
                }
            } else if k == Kind::Menu {
                let ch: String = char::from_u32(c).into_iter().flat_map(char::to_lowercase).collect();
                let hit = MKEYS.with_borrow_mut(|(typed, keys)| {
                    typed.push_str(&if ch.is_ascii() { ch } else { flip_layout(&ch) });
                    let hit = keys.iter().position(|k| *k == typed.as_str());
                    if !keys.iter().any(|k| k.starts_with(typed.as_str())) {
                        typed.clear();
                    }
                    hit
                });
                if let Some(i) = hit {
                    close();
                    if let Some(pick) = MPICK.take() {
                        pick(i);
                    }
                    return 0;
                }
            } else if k == Kind::Start {
                if c == 13 {
                    if launch(SEL.get()) {
                        close();
                        return 0;
                    }
                } else {
                    let mut changed = false;
                    QUERY.with_borrow_mut(|q| {
                        let all = SELALL.replace(false);
                        if c == 1 {
                            SELALL.set(!q.is_empty()); // Ctrl+A
                        } else if c == 127 {
                            // Ctrl+Backspace: the last word
                            if all { q.clear() } else { let t = q.trim_end().len(); q.truncate(q[..t].rfind(' ').map_or(0, |i| i + 1)); }
                            changed = true;
                        } else if c == 8 {
                            if all { q.clear() } else { q.pop(); }
                            changed = true;
                        } else if let Some(ch) = char::from_u32(c).filter(|_| c >= 32) {
                            if all { q.clear() }
                            q.push(ch);
                            changed = true;
                        }
                    });
                    if changed {
                        QUERY_GEN.set(QUERY_GEN.get().wrapping_add(1));
                        SCROLL.set(0);
                        SEL.set(0);
                        find_loose_exes(hw);
                    }
                }
            }
            InvalidateRect(hw, null(), 0);
            repaint_bar();
        }
        _ => return DefWindowProcW(hw, msg, wp, lp),
    }
    0
}
