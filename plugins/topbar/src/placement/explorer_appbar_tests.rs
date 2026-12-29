use super::*;

#[test]
fn pack_appbar_msg_matches_wire_parser() {
    let d = pack_appbar_msg(0x8001_0042, 0x8001, ABE_BOTTOM, [-1920, 1032, 0, 1080], ABM_SETPOS, 0x1234_5678, 999);
    let parsed = crate::tray::appbar::parse_appbar_msg(&d).expect("valid APPBARMSGDATAV2");
    assert_eq!(parsed.cb_size, APPBAR_DATA_V2_SIZE);
    assert_eq!(parsed.hwnd, 0x8001_0042);
    assert_eq!(parsed.callback, 0x8001);
    assert_eq!(parsed.edge, ABE_BOTTOM);
    assert_eq!(parsed.rc, [-1920, 1032, 0, 1080]);
    assert_eq!(parsed.message, ABM_SETPOS);
    assert_eq!(parsed.shared, 0x1234_5678);
    assert_eq!(parsed.pid, 999);
}

#[test]
fn clamp_queried_rect_handles_all_edges_negative_coords_and_insane_offsets() {
    let mon = [-1920, 0, 0, 1080];
    assert_eq!(clamp_queried_rect(mon, workarea::Edge::Top, 48, [-1920, 30, 0, 78]), [-1920, 30, 0, 78]);
    assert_eq!(clamp_queried_rect(mon, workarea::Edge::Top, 48, [-1920, 600, 0, 648]), [-1920, 0, 0, 48]);
    assert_eq!(clamp_queried_rect(mon, workarea::Edge::Bottom, 48, [-1920, 1000, 0, 1048]), [-1920, 1000, 0, 1048]);
    assert_eq!(clamp_queried_rect(mon, workarea::Edge::Bottom, 48, [-1920, 200, 0, 248]), [-1920, 1032, 0, 1080]);
    assert_eq!(clamp_queried_rect(mon, workarea::Edge::Left, 60, [-1880, 0, -1820, 1080]), [-1880, 0, -1820, 1080]);
    assert_eq!(clamp_queried_rect(mon, workarea::Edge::Right, 60, [-100, 0, -40, 1080]), [-100, 0, -40, 1080]);
}

#[test]
fn slots_track_bars_and_reset_when_explorer_restarts() {
    let mut s = Slots::default();
    let m1 = [0, 0, 1920, 1080];
    let m2 = [1920, 0, 3840, 1080];
    s.sync_tray(100);
    s.insert(1, m1);
    s.insert(2, m2);
    assert!(!s.manages_hwnd(1), "not managed until ABM_SETPOS succeeds");
    s.set_pos(1, m1, (ABE_BOTTOM, [0, 1032, 1920, 1080]));
    s.set_pos(2, m2, (ABE_BOTTOM, [1920, 1032, 3840, 1080]));
    assert!(s.manages_hwnd(1));
    assert!(s.manages_monitor(m2));

    // Invalidation clears cached position so ABN_POSCHANGED or drift repair re-sends ABM_SETPOS.
    s.invalidate_pos(1);
    assert!(s.has(1));
    assert_eq!(s.last_pos(1), None);
    assert!(!s.manages_hwnd(1));

    // Explorer restart gives a new Shell_TrayWnd HWND: all stale slots clear.
    s.sync_tray(200);
    assert!(!s.has(1));
    assert!(!s.has(2));
    assert!(!s.manages_monitor(m1));
}

#[test]
fn strip_intact_detects_lost_edge_and_allows_third_party_appbars() {
    let mon = [0, 0, 1920, 1080];
    let bottom = [0, 0, 1920, 1032];
    assert!(strip_intact(mon, bottom, bottom));
    assert!(strip_intact(mon, bottom, [0, 32, 1920, 1032]), "third-party top AppBar shrinks further");
    assert!(!strip_intact(mon, bottom, mon), "full-monitor reset loses bottom strip");
    assert!(!strip_intact(mon, bottom, [0, 0, 1920, 1050]), "partial intrusion loses bottom strip");

    let top = [0, 48, 1920, 1080];
    assert!(strip_intact(mon, top, [0, 48, 1880, 1080]));
    assert!(!strip_intact(mon, top, mon));

    let left_mon = [-1920, 0, 0, 1080];
    assert!(strip_intact(left_mon, [-1872, 0, 0, 1080], [-1872, 0, 0, 1080]));
    assert!(!strip_intact(left_mon, [-1872, 0, 0, 1080], left_mon));

    assert!(strip_intact(mon, [0, 0, 1872, 1080], [0, 0, 1872, 1080]));
    assert!(!strip_intact(mon, [0, 0, 1872, 1080], mon));

    // Autohide / floating bar reserves no strip.
    assert!(strip_intact(mon, mon, mon));
}
