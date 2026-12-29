//! The Settings page's per-app playback picker. The bar uses the same Windows audio policy.
use super::outputs;
use winrust_common::audio::app_out::{chosen, set};

/// Whether the page offers a device for this app: there is more than one, or it was given one before.
pub fn offered(pid: u32) -> bool {
    pid != 0 && (outputs().len() > 1 || chosen(pid).is_some())
}

/// The values of the list ("Default" first) and the index of the current one; None: the chosen device is unplugged.
pub fn choices(pid: u32) -> (Vec<String>, Option<usize>) {
    let (devs, now) = (outputs(), chosen(pid));
    let at = match &now {
        None => Some(0),
        Some(id) => devs.iter().position(|d| d.id.eq_ignore_ascii_case(id)).map(|i| i + 1),
    };
    let follows = t!("По умолчанию", "Default", ja: "既定", pt: "Padrão", zh: "默认", es: "Predeterminado", de: "Standard", fr: "Par défaut", tr: "Varsayılan", tw: "預設", ko: "기본값", uk: "За замовчуванням", ar: "افتراضي", pl: "Domyślne");
    (std::iter::once(follows.to_string()).chain(devs.iter().map(|d| d.name.clone())).collect(), at)
}

pub fn text(pid: u32) -> String {
    let (mut names, at) = choices(pid);
    match at {
        Some(i) => names.swap_remove(i),
        None => t!("Не подключено", "Not connected", ja: "未接続", pt: "Não conectado", zh: "未连接", es: "No conectado", de: "Nicht verbunden", fr: "Non connecté", tr: "Bağlı değil", tw: "未連線", ko: "연결되지 않음", uk: "Не підключено", ar: "غير متصل", pl: "Nie połączono").into(),
    }
}

/// Takes entry `i` of `choices`.
pub fn choose(pid: u32, i: usize) -> bool {
    match i.checked_sub(1) {
        None => set(pid, None),
        Some(k) => outputs().get(k).is_some_and(|d| set(pid, Some(&d.id))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a playback device of this PC (Windows refuses the one of Remote Desktop): gives it to this test program and takes it back.
    #[test]
    #[ignore]
    fn a_program_gets_a_device_and_gives_it_back() {
        crate::audio::init();
        let (pid, dev) = (std::process::id(), winrust_common::audio::devices(false).into_iter().next().expect("no playback device"));
        assert_eq!(chosen(pid), None);
        assert!(choose(pid, 1));
        assert!(chosen(pid).is_some_and(|c| c.eq_ignore_ascii_case(&dev.id)));
        assert_eq!((text(pid), offered(pid)), (dev.name, true));
        assert!(choose(pid, 0));
        assert_eq!(chosen(pid), None);
    }
}
