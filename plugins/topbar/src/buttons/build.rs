use super::*;

pub(crate) fn refresh_buttons() {
    if file_manager::replacement() != i18n::replacement_file_manager() {
        unsafe { load_pins(); }
    }
    let mut wins: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut wins as *mut _ as LPARAM) };
    OVERLAYS.with_borrow_mut(|icons| icons.retain(|&(w, icon)| unsafe {
        if IsWindow(w) != 0 { return true; }
        DestroyIcon(icon);
        false
    }));
    progress::forget_closed();
    unsafe { crate::tiler::sync(&wins); crate::always_on_top::prune(); }
    BTNS.set(build_buttons(wins));
    unsafe { snap_group::refresh(); }
}

thread_local! {
    // every window in the order it first appeared: the previews keep it, whatever was focused since (#832)
    pub(super) static SEEN: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Windows 7 labels a button with the app's name (which the taskbar groups by), not one window's title. A pinned
/// button carries its name even before it runs.
unsafe fn win7_label(pin: Option<usize>, w: HWND) -> String {
    if let Some(p) = pin {
        let (target, aumid, doc_stem) = PINS.with_borrow(|pins| pins.get(p).map(|p| {
            let stem = if !p.file_manager && pinmatch::pin_document(&p.target, &p.args).is_some() {
                std::path::Path::new(&wstr_of(&p.lnk)).file_stem().unwrap_or_default().to_string_lossy().into_owned()
            } else { String::new() };
            (p.target.clone(), p.aumid.clone(), stem)
        }).unwrap_or_default());
        if !doc_stem.is_empty() { return doc_stem; }
        if !target.is_empty() { return mac::app_name(&target); }
        let name = mac::real_name("", null_mut(), &aumid);
        if !name.is_empty() { return name; }
    }
    if w.is_null() {
        return String::new();
    }
    let exe = exe_of(w);
    let id = win_meta(w).0;
    let name = mac::real_name(&exe, w, &id);
    if !name.is_empty() {
        name
    } else {
        win_title(w)
    }
}

pub(super) fn note_seen(seen: &mut Vec<isize>, wins: &[isize]) {
    // z-order, top first: the oldest is usually at the bottom
    super::order::refresh(seen, wins, wins.iter().rev());
}

pub(crate) fn in_seen_order(wins: &mut [HWND]) {
    SEEN.with_borrow(|s| wins.sort_by_key(|&w| s.iter().position(|&x| x == w as isize)));
}

/// The same seen order for (window, extra) pairs, so preview cards stay mapped to their buttons.
pub(crate) fn in_seen_order_pairs<T>(pairs: &mut [(HWND, T)]) {
    SEEN.with_borrow(|s| pairs.sort_by_key(|(w, _)| s.iter().position(|&x| x == *w as isize)));
}

/// In never-combine mode, a pin keeps its first window; later windows appear individually beside it.
fn split_pin_button(btns: &mut Vec<Btn>, anchors: &mut Vec<(DragButton, DragButton)>, i: usize, w: HWND) {
    let meta_icon = unsafe { win_meta(w).1 };
    let pin_icon = PINS.with_borrow(|p| p.get(i).map_or(null_mut(), |x| x.icon));
    let icon = if meta_icon.is_null() { pin_icon } else { meta_icon };
    btns.push(Btn { pin: None, wins: vec![w], icon, mon: 0, title: unsafe { win_title(w) } });
    PINS.with_borrow(|p| {
        if let Some(p) = p.get(i) {
            anchors.push((DragButton::Window(w as isize), DragButton::Pin(p.lnk.clone())));
        }
    });
}

pub(super) fn build_buttons(wins: Vec<HWND>) -> Vec<Btn> {
    SEEN.with_borrow_mut(|s| note_seen(s, &wins.iter().map(|&w| w as isize).collect::<Vec<_>>()));
    let split = uncombine();
    // the windows of one program sit together in the split modes
    let (ordered, groups) = if split { unsafe { split_order(&wins) } } else { (wins, HashMap::new()) };
    let mut btns = vec![Btn { pin: None, wins: vec![], icon: null_mut(), mon: 0, title: String::new() }];
    PINS.with_borrow(|pins| btns.extend((0..pins.len()).map(|i| Btn { pin: Some(i), wins: vec![], icon: null_mut(), mon: 0, title: String::new() })));
    let active = file_manager::replacement().is_some();
    let manager = PINS.with_borrow(|p| p.iter().position(|p| p.file_manager));
    let mut loose: Vec<HWND> = Vec::new();
    let mut anchors: Vec<(DragButton, DragButton)> = Vec::new();
    // AUMID-less pins already standing for a window's AppUserModelID: a browser's web apps must not all collapse into
    // the first pin (#508)
    let mut claimed: Vec<(usize, String)> = Vec::new();
    let explorer = file_explorer_exe();
    let explorer_pinned = !active && PINS.with_borrow(|p| p.iter().any(|p| p.target == explorer));
    let has_doc_pins = PINS.with_borrow(|p| p.iter().any(|p| !p.file_manager && pinmatch::pin_document(&p.target, &p.args).is_some()));
    for w in ordered {
        let exe = unsafe { exe_of(w) };
        if active && unsafe { file_manager::window(w, &exe) } {
            if let Some(i) = manager {
                if split && !btns[1 + i].wins.is_empty() {
                    split_pin_button(&mut btns, &mut anchors, i, w);
                } else {
                    btns[1 + i].wins.push(w);
                    if split { btns[1 + i].title = unsafe { win_title(w) }; }
                    else if win7() { btns[1 + i].title = unsafe { win7_label(btns[1 + i].pin, w) }; }
                }
            } else { loose.push(w); }
            continue;
        }
        let exe = as_pinned_exe(&exe, &explorer, explorer_pinned);
        // pins of one exe (#132, #508) tell windows apart by AppUserModelID; document pins match by target document title (#3711)
        let pin = PINS.with_borrow(|p| {
            let id = unsafe { win_meta(w).0 };
            if has_doc_pins {
                let title = unsafe { win_title(w) };
                let docs = p.iter().enumerate().filter(|(_, p)| !p.file_manager).map(|(i, p)| (i, p.target.as_str(), p.args.as_str(), p.aumid.as_str()));
                if let Some(i) = pinmatch::pick_doc_pin(docs, &exe, &id, &title) { return Some(i); }
            }
            let app_pins = p.iter().enumerate().filter(|(_, p)| !p.file_manager && (!has_doc_pins || pinmatch::pin_document(&p.target, &p.args).is_none()));
            let keys = pinmatch::candidates(app_pins.map(|(i, p)| (p.target.as_str(), (i, p.aumid.as_str()))), &exe, &id);
            if keys.is_empty() { pin_for_other_exe(p, &exe, &id) } else { pinmatch::pick_pin(&keys, &mut claimed, &id) }
        });
        match pin {
            Some(i) if !split || btns[1 + i].wins.is_empty() => {
                btns[1 + i].wins.push(w);
                if win7() && !split {
                    btns[1 + i].title = unsafe { win7_label(btns[1 + i].pin, w) }; // the app's name, not one window's title
                } else if split {
                    btns[1 + i].title = unsafe { win_title(w) };
                }
            }
            Some(i) => split_pin_button(&mut btns, &mut anchors, i, w),
            None => loose.push(w),
        }
    }
    if split {
        for w in loose {
            btns.push(Btn { pin: None, wins: vec![w], icon: unsafe { win_meta(w).1 }, mon: 0, title: unsafe { win_title(w) } });
        }
    } else {
        // EnumWindows lists by z-order, so clicking a window would jump its button to the front: keep the order they first appeared in
        let mut keys: Vec<String> = vec![String::new(); btns.len()]; // keys[i] belongs to btns[i]; "" matches nothing
        ORDER.with_borrow_mut(|o| {
            super::order::refresh(o, &loose, loose.iter());
            for &w in o.iter() {
                // windows of one app share a button (a click then offers the list); a generic host (Store apps, java...) is told apart by
                // the window's own AppUserModelID, which is part of the key: a web app installed from Brave runs as brave.exe too (#118, #117)
                let exe = unsafe { exe_of(w) };
                let meta = unsafe { win_meta(w) };
                let key = if active && unsafe { file_manager::window(w, &exe) } { Some(file_manager::UNPINNED.to_string()) }
                    else { group_key(&exe, &meta.0) };
                let same = key.as_ref().and_then(|key| keys.iter().position(|k| k == key));
                match same {
                    Some(i) => btns[i].wins.push(w),
                    None => {
                        let title = unsafe { if win7() { win7_label(None, w) } else { String::new() } };
                        btns.push(Btn { pin: None, wins: vec![w], icon: meta.1, mon: 0, title });
                        keys.push(key.unwrap_or_default());
                    }
                }
            }
        });
    }
    // one key per button after Start, read once: sorting asked for both keys of every comparison (a pin's key copies its path)
    let slots: Vec<Option<DragButton>> = btns.iter().skip(1).map(key_for_button).collect();
    let keys: Vec<&DragButton> = slots.iter().flatten().collect();
    BUTTON_ORDER.with_borrow_mut(|order| {
        super::drag::keep_places(order, &btns);
        order.retain(|key| keys.contains(&key));
        for &key in &keys {
            if !order.contains(key) {
                if let Some((_, anchor)) = anchors.iter().find(|(k, _)| k == key) {
                    if let Some(pos) = order.iter().position(|x| x == anchor) {
                        let mut ins = pos + 1;
                        while order.get(ins).is_some_and(|k| anchors.iter().any(|(ak, aa)| ak == k && aa == anchor)) {
                            ins += 1;
                        }
                        order.insert(ins, key.clone());
                        continue;
                    }
                }
                // a later window's button joins its program's other buttons (split modes)
                if split && super::drag::insert_after_sibling(order, key, &groups) {
                    continue;
                }
                order.push(key.clone());
            }
        }
        let rest = super::order::in_order(btns.split_off(1), &slots, order);
        btns.extend(rest);
    });
    let mut primary = btns.len();
    if opt(Opt::OwnMonitor) != 0 && second::enabled() {
        // Asked by geometry, never by the bar window's current monitor: a bar that slides away (fullscreen, auto-hide)
        // can end up at the other monitor's edge, which made the secondary bar think it had no windows (pins only).
        let main = unsafe { mon_id(crate::barmon::hmon()) };
        // a display without a taskbar has no bar to show its windows: they go on the primary one
        let of = |w: HWND| match unsafe { mon_id(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST)) } {
            m if m == main || second::has_bar(m) => m,
            _ => main,
        };
        (btns, primary) = by_monitor(btns, main, of);
    }
    PRIMARY_N.set(primary);
    btns
}

/// The order of per-window buttons in the split modes: the windows of one program sit together, and every
/// group keeps the row place its first button already has (pure grouping in `order.rs`) — a window closing
/// never shuffles the buttons under the pointer. Also maps each window to its group.
unsafe fn split_order(wins: &[HWND]) -> (Vec<HWND>, HashMap<isize, Option<String>>) {
    let seq = ORDER.with_borrow_mut(|o| {
        super::order::refresh(o, wins, wins.iter());
        o.clone()
    });
    let keys: Vec<Option<String>> = seq.iter().map(|&w| group_key(&exe_of(w), &win_meta(w).0)).collect();
    let groups: HashMap<isize, Option<String>> = seq.iter().zip(keys.iter().cloned()).map(|(&w, k)| (w as isize, k)).collect();
    let row: Vec<Option<String>> = BTNS.with_borrow(|b| b.iter().skip(1).filter_map(|bt| bt.wins.first().and_then(|w| groups.get(&(*w as isize))).cloned()).collect());
    let order = super::order::group_keep_row(&keys, &row).into_iter().map(|i| seq[i]).collect();
    (order, groups)
}


/// A monitor's identity that survives display changes and bar moves: the origin of its rectangle in virtual-screen
/// coordinates (unlike HMONITOR, which Windows may re-create). 0 marks the main bar's entries in `by_monitor`, so a
/// monitor sitting at the origin (the primary one, when the bar is elsewhere) gets a value of its own.
pub(crate) unsafe fn mon_id(mon: HMONITOR) -> isize {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return 0;
    }
    let id = ((mi.rcMonitor.left as i64) << 32 | (mi.rcMonitor.top as i64 & 0xffff_ffff)) as isize;
    if id == 0 { isize::MIN + 1 } else { id }
}

/// One entry per button and monitor, so every index-based click, menu and preview sees only that bar's windows (#350).
/// The primary bar's entries come first (their number is returned); Start and pins stay on it even without windows.
pub(crate) fn by_monitor(btns: Vec<Btn>, main: isize, of: impl Fn(HWND) -> isize) -> (Vec<Btn>, usize) {
    // Resolve each window once. Sorting secondary entries by monitor, then source button,
    // preserves bar order even when a group's windows alternate between displays.
    let mut secondary = std::collections::BTreeMap::new();
    let mut out = Vec::with_capacity(btns.len());
    for (i, mut b) in btns.into_iter().enumerate() {
        b.wins.retain(|&w| {
            let mon = of(w);
            if mon == main {
                return true;
            }
            let entry = secondary.entry((mon, i)).or_insert_with(|| Btn {
                pin: b.pin, wins: Vec::new(), icon: b.icon, mon, title: b.title.clone(),
            });
            entry.wins.push(w);
            false
        });
        // Secondary bars draw Start and idle pins from the primary entries.
        if i == 0 || b.pin.is_some() || !b.wins.is_empty() {
            b.mon = 0;
            out.push(b);
        }
    }
    let primary = out.len();
    out.extend(secondary.into_values());
    (out, primary)
}

/// How many of BTNS the primary bar shows.
pub(crate) fn primary_n() -> usize {
    PRIMARY_N.get().min(BTNS.with_borrow(|b| b.len()))
}

#[cfg(test)]
#[test]
fn monitor_split_resolves_each_window_once_and_preserves_groups() {
    let h = |n: usize| n as HWND;
    let button = |wins| Btn { pin: None, wins, icon: null_mut(), mon: 0, title: String::new() };
    let calls = Cell::new(0);
    let buttons = vec![button(vec![]), button(vec![h(3), h(2), h(1), h(4)]), button(vec![h(5)])];
    let (out, primary) = by_monitor(buttons, 1, |w| {
        calls.set(calls.get() + 1);
        match w as usize { 1 => 1, 2 | 5 => -2, _ => 3 }
    });
    assert_eq!(calls.get(), 5);
    assert_eq!(primary, 2);
    let groups: Vec<_> = out.into_iter().map(|b| (b.mon, b.wins)).collect();
    assert_eq!(groups, [(0, vec![]), (0, vec![h(1)]), (-2, vec![h(2)]), (-2, vec![h(5)]), (3, vec![h(3), h(4)])]);
}

#[cfg(test)]
#[test]
fn button_order_looks_each_key_up_once_and_keeps_ties_in_place() {
    struct Key<'a>(u32, &'a Cell<usize>);
    impl PartialEq for Key<'_> {
        fn eq(&self, o: &Self) -> bool { self.1.set(self.1.get() + 1); self.0 == o.0 }
    }
    let eqs = Cell::new(0);
    let ids: Vec<u32> = (0..40).map(|i| i * 17 % 40).collect(); // a shuffled bar order
    let order: Vec<Key> = ids.iter().map(|&i| Key(i, &eqs)).collect();
    let mut keys: Vec<Option<Key>> = (0..40).map(|i| Some(Key(i, &eqs))).collect();
    keys[5] = None;
    keys[9] = Some(Key(99, &eqs)); // not in the order
    let out = super::order::in_order((0..40).collect::<Vec<u32>>(), &keys, &order);
    let mut want: Vec<u32> = ids.iter().copied().filter(|&i| i != 5 && i != 9).collect();
    want.extend([5, 9]); // the keyless ones last, in their old order
    assert_eq!(out, want);
    // exactly one scan per key (to its place, or the whole order for an unknown one), none per sort comparison
    let scans: usize = ids.iter().enumerate().filter(|&(_, &i)| i != 5 && i != 9).map(|(at, _)| at + 1).sum();
    assert_eq!(eqs.get(), scans + order.len());
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod build_tests;
