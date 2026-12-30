//! A real Windows toast (the Action Centre, and the bar's notification centre) from a WinRust program that is not a Store
//! app. A desktop program may send toasts only under an AppUserModelId it has registered in HKCU first: [`register`] does that.
//! "Do not disturb" is not looked at here: [`crate::quiet::on`] is the caller's to honour.
use crate::reg;
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
    core::HSTRING,
};

fn key(aumid: &str) -> String {
    format!(r"HKCU\Software\Classes\AppUserModelId\{aumid}")
}

/// Registers the id in the user's hive (its name in Windows' notification settings). True when it was there already.
pub fn register(aumid: &str, display: &str) -> bool {
    let k = key(aumid);
    if reg::get_text(&k, "DisplayName").is_some_and(|d| d == display) {
        return true;
    }
    let _ = reg::create_key(&k);
    reg::set_string(&k, "DisplayName", display, false);
    reg::set_dword(&k, "ShowInSettings", 1);
    false
}

/// Removes the registration of [`register`]; a missing key is fine.
pub fn unregister(aumid: &str) {
    let _ = reg::delete_tree(&key(aumid));
}

pub fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The toast Windows shows for `aumid`: a title and one body line, no buttons. Call [`register`] once before.
pub fn show(aumid: &str, title: &str, body: &str) -> Result<(), String> {
    let xml = format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>"#,
        xml_esc(title),
        xml_esc(body)
    );
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED); // already initialized on this thread, either model, is fine
    }
    let doc = XmlDocument::new().map_err(|e| e.to_string())?;
    doc.LoadXml(&HSTRING::from(xml)).map_err(|e| e.to_string())?;
    let toast = ToastNotification::CreateToastNotification(&doc).map_err(|e| e.to_string())?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(aumid)).map_err(|e| e.to_string())?.Show(&toast).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_texts_cannot_break_out_of_the_xml() {
        assert_eq!(xml_esc("a<b & \"c\""), "a&lt;b &amp; &quot;c&quot;");
        assert_eq!(xml_esc("line\nbreak"), "line\nbreak");
    }
}
