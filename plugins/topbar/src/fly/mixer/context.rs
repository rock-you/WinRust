//! A device is identified by its Windows endpoint ID, never by its label or its index after a menu runs.
use super::*;
use devices::{LIST, PAGE, Page};
use winrust_common::{audio::Endpoint, launch as system};

const RENAME: usize = 1;
const PROPERTIES: usize = 2;

fn at(x: i32, y: i32) -> Option<Endpoint> {
    if !matches!(PAGE.get(), Page::Output | Page::Input) { return None; }
    let m = current_metrics();
    let scroll = clamp_scroll(MIXER_SCROLL.get(), m.max_scroll);
    let right = layout::MIXER_W - if m.max_scroll > 0 { 26 } else { 22 };
    if x < sc(22) || x >= sc(right) || y < sc(APPS_CARD_TOP) || y >= sc(APPS_CARD_TOP + m.apps_h) { return None; }
    LIST.with_borrow(|list| list.rows.iter().enumerate().find_map(|(i, d)| {
        let (t, b) = app_row_y(i, scroll);
        (y >= sc(t) && y < sc(b) && !d.id.is_empty()).then(|| d.clone())
    }))
}

fn properties_arg(id: &str) -> Option<String> {
    // ms-mmsys uses commas between fields. Pass only the single Core Audio ID as data.
    (id.starts_with('{') && id.ends_with('}') && id.bytes().all(|b| b.is_ascii_hexdigit() || b"{}.-".contains(&b)))
        .then(|| format!("ms-mmsys:,{id},general"))
}

fn properties(id: &str) -> bool {
    let Some(arg) = properties_arg(id) else { return false };
    let host = system::system_program("rundll32.exe");
    let control = format!("{},Control_RunDLL", system::system_program("shell32.dll"));
    let sound = system::system_program("mmsys.cpl");
    system::executable_args(std::path::Path::new(&host), &[&control, &sound, &arg])
}

pub(in crate::fly) unsafe fn keyboard(hw: HWND) {
    let Some(Act::Endpoint(id, _)) = OVER.get() else { return };
    if let Some((rc, _)) = mixer_rects().into_iter().find(|(_, a)| matches!(*a, Act::Endpoint(k, _) if k == id)) {
        show(hw, (rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
    }
}

pub(in crate::fly) unsafe fn show(hw: HWND, x: i32, y: i32) {
    let Some(dev) = at(x, y) else { return };
    let page = PAGE.get();
    devices::CONFIRM.set(None);
    InvalidateRect(hw, null(), 0);
    let menu = CreatePopupMenu();
    if menu.is_null() { return; }
    AppendMenuW(menu, MF_STRING, RENAME, wide(labels::rename()).as_ptr());
    AppendMenuW(menu, MF_STRING, PROPERTIES, wide(labels::properties()).as_ptr());
    let mut pt = POINT { x, y };
    ClientToScreen(hw, &mut pt);
    i18n::style::menus();
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hw, null()) as usize;
    DestroyMenu(menu);
    if cmd == 0 || FH.get() != hw || FLY.get() != Some(Kind::Mixer) || PAGE.get() != page { return; }
    // TrackPopupMenu pumps messages, including device refreshes and hot-plug notifications.
    if !LIST.with_borrow(|s| s.rows.iter().any(|d| d.id == dev.id)) { return; }
    let launched = match cmd {
        RENAME => crate::shared::spawn(move || {
            let _com = audio::ComGuard::enter();
            if !rename::ask(&dev, pt) {
                let yes = MessageBoxW(null_mut(), wide(labels::rename_failed()).as_ptr(), wide(&dev.name).as_ptr(),
                    MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND);
                if yes == IDYES { properties(&dev.id); }
            }
        }),
        PROPERTIES => properties(&dev.id),
        _ => return,
    };
    if !launched { devices::fail(); }
    // Standalone previews exit when the flyout closes. Keep the dialog's worker alive there.
    else if !PREVIEW.load(Relaxed) { close(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::audio::EndpointState::*;

    #[test]
    fn property_sheet_targets_one_endpoint_and_no_other_parameters() {
        for flow in ["0", "1"] {
            let id = format!("{{0.0.{flow}.00000000}}.{{12345678-1234-4567-abcd-0123456789AB}}");
            assert_eq!(properties_arg(&id), Some(format!("ms-mmsys:,{id},general")));
        }
        for bad in ["", "Default", "{a},general,{b}", "{x}", "{1\0}", "{a b}", "{b\"}"] { assert_eq!(properties_arg(bad), None); }
    }

    #[test]
    fn whole_device_row_opens_menu_even_without_a_left_click_action() {
        devices::reset();
        let rows = [Active, Disabled, Unplugged, Missing, Active, Active, Active].into_iter().enumerate()
            .map(|(i, state)| Endpoint { id: i.to_string(), name: "USB".into(), state, default: false }).collect();
        LIST.set(devices::Snapshot { rows, failed: false });
        for page in [Page::Output, Page::Input] {
            PAGE.set(page);
            MIXER_SCROLL.set(38);
            for i in 0..4 {
                let (t, b) = app_row_y(i, 38);
                for x in [25, 70, 310] {
                    assert_eq!(at(sc(x), sc((t.max(APPS_CARD_TOP) + b) / 2)).unwrap().id, i.to_string());
                }
            }
            assert!(at(sc(40), sc(APPS_CARD_TOP) - 1).is_none());
            assert!(at(sc(40), sc(APPS_CARD_TOP + current_metrics().apps_h)).is_none());
            assert!(at(sc(344), sc(APPS_CARD_TOP + 20)).is_none());
        }
        for page in [Page::Apps, Page::Route(1)] {
            PAGE.set(page);
            assert!(at(sc(50), sc(APPS_CARD_TOP + 52)).is_none());
        }
        devices::reset();
        MIXER_SCROLL.set(0);
    }
}
