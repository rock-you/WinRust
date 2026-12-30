//! Only the legacy gamma filter needs the Settings helper.
pub fn toggle_night_light() {
    winrust_common::night_light::toggle(|k| {
        let Some(exe) = crate::winrust_settings() else { return false };
        std::process::Command::new(exe).args(["--nightset", &k.to_string()]).status().is_ok_and(|s| s.success())
    });
}
