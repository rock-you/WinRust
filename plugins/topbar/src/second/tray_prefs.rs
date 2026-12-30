//! Per-monitor tray choices. Until customized, a titled side bar follows the primary tray.
use super::*;
use super::monitors::invalidate;

/// topbar-tray-monitors.txt: one "left,top<TAB>icon key" line per icon kept on a monitor.
pub(super) fn kept(file: &str, monitor: [i32; 4]) -> Vec<String> {
    let id = format!("{},{}\t", monitor[0], monitor[1]);
    file.lines().filter_map(|l| l.strip_prefix(&id)).map(str::to_string).collect()
}

fn tray_file() -> PathBuf {
    appdata_file("topbar-tray-monitors.txt")
}

thread_local! {
    pub(super) static KEPT: RefCell<Option<String>> = const { RefCell::new(None) }; // the file, read once: paint asks all the time
}

fn kept_file() -> String {
    KEPT.with_borrow_mut(|k| k.get_or_insert_with(|| std::fs::read_to_string(tray_file()).unwrap_or_default()).clone())
}

pub(super) fn monitor_of(hwnd: HWND) -> [i32; 4] {
    bars().into_iter().find(|b| b.0 == hwnd).map_or([0; 4], |b| b.1)
}

/// Indices into TAPPS of the running icons this bar shows.
pub(super) fn icons(hwnd: HWND) -> Vec<usize> {
    let mirror_default = bar_side_titles(hwnd) || is_extra(hwnd);
    let file = kept_file();
    if file.is_empty() && mirror_default { return tray::bar_idx(); }
    let keys = kept(&file, monitor_of(hwnd));
    if keys.is_empty() && mirror_default { return tray::bar_idx(); }
    TAPPS.with_borrow(|t| (0..t.len()).filter(|&i| !t[i].hidden && keys.contains(&t[i].key)).collect())
}

// An empty key marks an explicitly empty tray. Removing the last icon must not
// switch the bar back to mirroring the primary monitor.
pub(super) fn customize(file: &str, monitor: [i32; 4], initial: &[String], key: &str) -> String {
    let prefix = format!("{},{}\t", monitor[0], monitor[1]);
    let mut lines: Vec<String> = file.lines().filter(|l| !l.starts_with(&prefix)).map(str::to_owned).collect();
    let mut seen = std::collections::HashSet::new();
    for k in initial.iter().filter(|k| !k.is_empty() && k.as_str() != key) {
        if seen.insert(k) { lines.push(format!("{prefix}{k}")); }
    }
    if !initial.iter().any(|k| k == key) {
        lines.push(format!("{prefix}{key}"));
    } else if seen.is_empty() {
        lines.push(prefix);
    }
    lines.join("\n")
}

pub(super) unsafe fn choose(hwnd: HWND) {
    let monitor = monitor_of(hwnd);
    let mut keys = kept(&kept_file(), monitor);
    if keys.is_empty() && (bar_side_titles(hwnd) || is_extra(hwnd)) {
        let shown = tray::bar_idx();
        keys = TAPPS.with_borrow(|t| shown.iter().map(|&i| t[i].key.clone()).collect());
    }
    let all: Vec<(String, String)> = TAPPS.with_borrow(|t| t.iter().filter(|x| !x.hidden).map(|x| (x.key.clone(), x.tip.lines().next().unwrap_or("").trim().to_string())).collect());
    let items = all.iter().map(|(key, tip)| fly::MItem::new(if tip.is_empty() { key.clone() } else { tip.clone() }).on(keys.contains(key))).collect();
    let head = (null_mut(), "\u{E7F4}", t!("Значки на этом мониторе", "Icons on this monitor", ja: "このモニターのアイコン", pt: "Ícones neste monitor", zh: "此显示器上的图标", es: "Iconos en este monitor", de: "Symbole auf diesem Monitor", fr: "Icônes sur cet écran", tr: "Bu ekrandaki simgeler", tw: "此顯示器上的圖示", uk: "Значки на цьому моніторі", ar: "الأيقونات على هذه الشاشة", pl: "Ikony na tym monitorze").to_string(), t!("Нажмите, чтобы показать или убрать", "Click to show or hide", ja: "クリックで表示 / 非表示", pt: "Clique para mostrar ou ocultar", zh: "点击显示或隐藏", es: "Haz clic para mostrar u ocultar", de: "Klicken zum Ein- oder Ausblenden", fr: "Cliquez pour afficher ou masquer", tr: "Göstermek veya gizlemek için tıklayın", tw: "按一下以顯示或隱藏", uk: "Натисніть, щоб показати або сховати", ar: "انقر للإظهار أو الإخفاء", pl: "Kliknij, aby pokazać lub ukryć").to_string());
    let mut b: RECT = zeroed();
    GetWindowRect(hwnd, &mut b);
    fly::menu(if vert() { (b.top + b.bottom) / 2 } else { (b.left + b.right) / 2 }, Some(head), items, move |i| {
        if let Some((key, _)) = all.get(i) {
            let new = customize(&kept_file(), monitor, &keys, key);
            let _ = winrust_common::user_fs::write(tray_file(), &new);
            KEPT.set(Some(new));
            invalidate();
        }
    });
    fly::move_to_bar(fly::Kind::Menu, hwnd, at_top());
}
