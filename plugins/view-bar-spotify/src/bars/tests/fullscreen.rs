use super::*;

#[test]
fn maximized_apps_with_a_caption_or_sizing_border_are_not_fullscreen() {
    assert!(!fullscreen_style(WS_VISIBLE | WS_MAXIMIZE | WS_THICKFRAME));
    assert!(!fullscreen_style(WS_VISIBLE | WS_MAXIMIZE | WS_CAPTION));
}

#[test]
fn fullscreen_video_can_stay_maximized() {
    assert!(fullscreen_style(WS_VISIBLE | WS_MAXIMIZE));
    assert!(fullscreen_style(WS_VISIBLE | WS_POPUP));
    assert!(fullscreen_style(WS_VISIBLE | WS_POPUP | WS_THICKFRAME));
}
