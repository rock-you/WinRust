//! Shared header layout and Quick-panel back-button state for Wi-Fi and Bluetooth flyouts.
use super::*;

thread_local! {
    static WIFI_BACK: Cell<bool> = const { Cell::new(false) };
    static WIFI_BACK_NEXT: Cell<bool> = const { Cell::new(false) };
    static BT_BACK: Cell<bool> = const { Cell::new(false) };
    static BT_BACK_NEXT: Cell<bool> = const { Cell::new(false) };
}

pub(super) unsafe fn open_wifi_from_quick(bar: Option<HWND>) {
    WIFI_BACK_NEXT.set(true);
    toggle_on(Kind::Wifi, bar);
}

pub(super) unsafe fn open_bt_from_quick(bar: Option<HWND>) {
    BT_BACK_NEXT.set(true);
    toggle_on(Kind::Bt, bar);
}

pub(super) fn on_open_wifi() {
    WIFI_BACK.set(WIFI_BACK_NEXT.replace(false));
}

pub(super) fn on_open_bt() {
    BT_BACK.set(BT_BACK_NEXT.replace(false));
}

pub(super) fn wifi_back() -> bool { WIFI_BACK.get() }
pub(super) fn bt_back() -> bool { BT_BACK.get() }

/// Logical header rectangles `[left, top, right, bottom]` shared by Wi-Fi and Bluetooth detail flyouts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct DetailHeader {
    pub(super) back: Option<[i32; 4]>,
    pub(super) title: [i32; 4],
    pub(super) sub: Option<[i32; 4]>,
    pub(super) scan: Option<[i32; 4]>,
    pub(super) switch: [i32; 4],
}

/// Computes the header geometry (back chevron, title, optional subtitle, optional scan button, switch).
pub(super) fn detail_header_rects(w: i32, has_back: bool, has_sub: bool, scan_on: bool) -> DetailHeader {
    let back = has_back.then_some([12, 14, 44, 46]);
    let tx = if has_back { 50 } else { 18 };
    let tr = w - 100;
    let title = if has_sub { [tx, 13, tr, 33] } else { [tx, 18, tr, 42] };
    let sub = has_sub.then_some([tx, 33, tr, 51]);
    let scan = scan_on.then_some([w - 96, 14, w - 64, 46]);
    let switch = [w - 58, 18, w - 16, 42];
    DetailHeader { back, title, sub, scan, switch }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_header_places_back_button_only_when_shown_without_overlap() {
        for &w in &[360, 380] {
            for &has_sub in &[false, true] {
                let hidden = detail_header_rects(w, false, has_sub, true);
                assert!(hidden.back.is_none());
                assert_eq!(hidden.title[0], 18);
                let scan = hidden.scan.unwrap();
                assert!(hidden.title[2] < scan[0]);
                assert!(scan[2] < hidden.switch[0]);

                let shown = detail_header_rects(w, true, has_sub, true);
                let back = shown.back.unwrap();
                assert_eq!(back, [12, 14, 44, 46]);
                assert!(back[2] < shown.title[0]);
                assert!(shown.title[2] < scan[0]);
                assert_eq!(shown.scan, Some(scan));
                assert_eq!(shown.switch, hidden.switch);
                if has_sub {
                    assert_eq!(shown.sub.unwrap()[0], shown.title[0]);
                } else {
                    assert!(shown.sub.is_none());
                }
            }
        }
        // Verify Wi-Fi and Bluetooth back flags clear on direct open and arm when opened from Quick.
        WIFI_BACK_NEXT.set(true);
        on_open_wifi();
        assert!(wifi_back());
        on_open_wifi();
        assert!(!wifi_back());

        BT_BACK_NEXT.set(true);
        on_open_bt();
        assert!(bt_back());
        on_open_bt();
        assert!(!bt_back());
    }
}
