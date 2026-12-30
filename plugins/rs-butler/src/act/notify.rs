//! The one way the butler speaks up: a Windows toast, which the Action Centre keeps and the bar's notification centre shows.
//! "Do not disturb" is honoured by the caller (`winrust_common::quiet::on`); the toasts' switch is in the config.
use crate::text;

pub fn toast(title: &str, body: &str) -> Result<(), String> {
    winrust_common::toast::register(text::AUMID, text::title());
    winrust_common::toast::show(text::AUMID, title, body)
}
