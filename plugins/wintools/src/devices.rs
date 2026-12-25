//! Devices grouped by class (absent ones too on request), problem codes, enable/disable, rescan, and Windows' own
//! driver update, rollback and removal, also in a right-click menu per device. Changes need administrator.
use crate::gui::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use winrust_common::{t, tf};

mod menu;

/// Disabling one of these can leave no screen, disk or input to undo it with.
const PROTECTED: [&str; 12] = ["usb", "system", "computer", "diskdrive", "display", "keyboard", "mouse", "hidclass", "hdc", "scsiadapter", "volume", "processor"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Guard {
    Free,
    Warn,
    Refuse,
}

/// How hard it is to uninstall a device here. A graphics card may go, after a second warning: Windows' own driver takes
/// the screen over, and the card is back after a restart.
fn removal(class: &str, absent: bool) -> Guard {
    let class = class.to_lowercase();
    match class.as_str() {
        _ if absent => Guard::Free,
        "display" => Guard::Warn,
        c if PROTECTED.contains(&c) => Guard::Refuse,
        _ => Guard::Free,
    }
}

#[derive(Clone)]
struct Dev {
    data: SP_DEVINFO_DATA,
    name: String,
    class: String,
    maker: String,
    hwid: String,
    problem: u32,
    absent: bool,
}

thread_local! {
    static DEVS: RefCell<Vec<Dev>> = const { RefCell::new(Vec::new()) };
    static SET: Cell<HDEVINFO> = const { Cell::new(0 as HDEVINFO) };
    static CTL: Cell<[isize; 2]> = const { Cell::new([0; 2]) }; // tree, info
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
}

fn ctl_h(i: usize) -> HWND {
    CTL.get()[i] as HWND
}

fn property(set: HDEVINFO, d: &SP_DEVINFO_DATA, what: u32) -> String {
    let mut b = [0u16; 512];
    let ok = unsafe { SetupDiGetDeviceRegistryPropertyW(set, d, what, null_mut(), b.as_mut_ptr().cast(), 1022, null_mut()) } != 0;
    if ok { from_w(&b) } else { String::new() } // a multi-string gives its first line
}

fn load() {
    if SET.get() != 0 as HDEVINFO {
        unsafe { SetupDiDestroyDeviceInfoList(SET.get()) };
    }
    let present = if HIDDEN.get() { 0 } else { DIGCF_PRESENT };
    let set = unsafe { SetupDiGetClassDevsW(null(), null(), null_mut(), DIGCF_ALLCLASSES | present) };
    SET.set(set);
    let mut devs = vec![];
    for i in 0.. {
        let mut d: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        d.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set, i, &mut d) } == 0 {
            break;
        }
        let mut name = property(set, &d, SPDRP_FRIENDLYNAME);
        if name.is_empty() {
            name = property(set, &d, SPDRP_DEVICEDESC);
        }
        let (mut status, mut problem) = (0, 0);
        // no status at all = the device is not there now
        let absent = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, d.DevInst, 0) } != 0;
        if absent || status & DN_HAS_PROBLEM == 0 {
            problem = 0;
        }
        devs.push(Dev { data: d, name, class: property(set, &d, SPDRP_CLASS), maker: property(set, &d, SPDRP_MFG), hwid: property(set, &d, SPDRP_HARDWAREID), problem, absent });
    }
    let tree = ctl_h(0);
    send(tree, TVM_DELETEITEM, 0, TVI_ROOT);
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, d) in devs.iter().enumerate() {
        let mut b = [0u16; 256];
        let ok = unsafe { SetupDiGetClassDescriptionW(&d.data.ClassGuid, b.as_mut_ptr(), 256, null_mut()) } != 0;
        groups.entry(if ok { from_w(&b) } else { t!("Другие устройства", "Other devices", tw: "其他裝置", uk: "Інші пристрої", es: "Otros dispositivos").into() }).or_default().push(i);
    }
    DEVS.set(devs.clone());
    for (class, mut ids) in groups {
        ids.sort_by_key(|&i| devs[i].name.to_lowercase());
        let top = node(tree, 0, &class, -1, true);
        let mut broken = false;
        for i in ids {
            let d = &devs[i];
            broken |= d.problem != 0;
            let label = match (d.absent, d.problem) {
                (true, _) => format!("{} ({})", d.name, t!("отсутствует", "not connected", tw: "未連線", uk: "відсутнє", es: "no conectado")),
                (false, 0) => d.name.clone(),
                _ => format!("⚠ {}", d.name),
            };
            node(tree, top, &label, i as isize, false);
        }
        if broken {
            expand(tree, top);
        }
    }
    set_text(ctl_h(1), "");
}

fn selected_dev() -> Option<Dev> {
    let item = tree_next(ctl_h(0), TVGN_CARET, 0);
    let i = tree_param(ctl_h(0), item).filter(|&i| i >= 0)? as usize;
    DEVS.with_borrow(|v| v.get(i).cloned())
}

fn problem_text(code: u32) -> String {
    match code {
        0 => t!("Работает нормально", "Working properly", tw: "運作正常", uk: "Працює нормально", es: "Funciona correctamente").into(),
        22 => t!("Отключено (код 22)", "Disabled (code 22)", tw: "已停用 (代碼 22)", uk: "Вимкнено (код 22)", es: "Deshabilitado (código 22)").into(),
        28 => t!("Нет драйвера (код 28)", "No driver (code 28)", tw: "沒有驅動程式 (代碼 28)", uk: "Немає драйвера (код 28)", es: "Sin controlador (código 28)").into(),
        c => tf!("Ошибка, код {c}", "Problem, code {c}", tw: "發生問題，代碼 {c}", uk: "Помилка, код {c}", es: "Problema, código {c}"),
    }
}

fn describe() {
    let s = selected_dev().map_or(String::new(), |d| {
        let status = if d.absent { t!("Не подключено", "Not connected", tw: "未連線", uk: "Не підключено", es: "No conectado").into() } else { problem_text(d.problem) };
        format!("{}\r\n\r\n{}: {}\r\n{}: {}\r\n{}: {}\r\nID: {}", d.name, t!("Состояние", "Status", tw: "狀態", uk: "Стан", es: "Estado"), status, t!("Изготовитель", "Manufacturer", tw: "製造商", uk: "Виробник", es: "Fabricante"), d.maker, t!("Класс", "Class", tw: "類別", uk: "Клас", es: "Clase"), d.class, d.hwid)
    });
    set_text(ctl_h(1), &s);
}

fn change(h: HWND, enable: bool) {
    let Some(d) = selected_dev() else { return };
    if !enable {
        if PROTECTED.contains(&d.class.to_lowercase().as_str()) {
            return info(h, t!("Это устройство нужно самой системе, отключать его здесь нельзя", "Windows needs this device; it cannot be disabled here", tw: "Windows 需要此裝置，無法在此停用", uk: "Цей пристрій потрібен самій системі, вимикати його тут не можна", es: "Windows necesita este dispositivo; no se puede deshabilitar aquí"));
        }
        if !confirm(h, &tf!("Отключить «{}»?", "Disable '{}'?", tw: "要停用「{}」嗎？", uk: "Вимкнути «{}»?", es: "¿Deshabilitar «{}»?", d.name)) {
            return;
        }
    }
    let mut p: SP_PROPCHANGE_PARAMS = unsafe { std::mem::zeroed() };
    p.ClassInstallHeader = SP_CLASSINSTALL_HEADER { cbSize: size_of::<SP_CLASSINSTALL_HEADER>() as u32, InstallFunction: DIF_PROPERTYCHANGE };
    p.StateChange = if enable { DICS_ENABLE } else { DICS_DISABLE };
    p.Scope = DICS_FLAG_GLOBAL;
    let ok = unsafe {
        SetupDiSetClassInstallParamsW(SET.get(), &d.data, &p.ClassInstallHeader, size_of::<SP_PROPCHANGE_PARAMS>() as u32) != 0 && SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, SET.get(), &d.data) != 0
    };
    if ok {
        load();
    } else {
        let code = std::io::Error::last_os_error();
        info(h, &format!("{code}\n\n{}", t!("Нужны права администратора: меню «Действие».", "Administrator rights are needed: see the Action menu.", tw: "需要系統管理員權限：請見「動作」選單。", uk: "Потрібні права адміністратора: меню «Дія».", es: "Se necesitan derechos de administrador: consulte el menú Acción.")));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Driver {
    Update,
    Rollback,
    Uninstall,
}

/// Windows' own driver calls (newdev.dll), so its wizard, checks and restore points apply.
fn driver(h: HWND, what: Driver) {
    let Some(d) = selected_dev() else { return };
    let guard = if what == Driver::Uninstall { removal(&d.class, d.absent) } else { Guard::Free };
    if guard == Guard::Refuse {
        return info(h, t!("Это устройство нужно самой системе, удалять его здесь нельзя", "Windows needs this device; it cannot be removed here", tw: "Windows 需要此裝置，無法在此移除", uk: "Цей пристрій потрібен самій системі, видаляти його тут не можна", es: "Windows necesita este dispositivo; no se puede quitar aquí"));
    }
    let ask = match what {
        Driver::Update => None,
        Driver::Rollback => Some(tf!("Откатить драйвер «{}» к предыдущему?", "Roll '{}' back to its previous driver?", tw: "要將「{}」回復至先前的驅動程式嗎？", uk: "Відкотити драйвер «{}» до попередньої версії?", es: "¿Volver «{}» a su controlador anterior?", d.name)),
        Driver::Uninstall => Some(tf!("Удалить устройство «{}»?", "Remove the device '{}'?", tw: "要移除裝置「{}」嗎？", uk: "Видалити пристрій «{}»?", es: "¿Quitar el dispositivo «{}»?", d.name)),
    };
    if ask.is_some_and(|q| !confirm(h, &q)) {
        return;
    }
    if guard == Guard::Warn && !confirm(h, &tf!("«{}» — видеокарта. Экран может погаснуть или перейти в низкое разрешение и остаться таким до перезагрузки. Драйвер остаётся в Windows, поэтому после перезагрузки видеокарта вернётся.\n\nСохраните свою работу. Всё равно удалить?", "'{}' is a graphics card. The screen may go black or drop to a low resolution and stay so until a restart. Windows keeps the driver, so the card is back after a restart.\n\nSave your work first. Remove it anyway?", ja: "「{}」はグラフィックス カードです。画面が真っ暗になるか低い解像度になり、再起動するまでそのままになることがあります。ドライバーは Windows に残るため、再起動するとカードは元に戻ります。\n\n先に作業を保存してください。それでも削除しますか？", pt: "'{}' é uma placa de vídeo. A tela pode ficar preta ou cair para uma resolução baixa e continuar assim até reiniciar. O Windows mantém o driver, então a placa volta após reiniciar.\n\nSalve seu trabalho antes. Remover mesmo assim?", zh: "“{}”是显卡。屏幕可能会变黑或降到低分辨率，直到重新启动。Windows 会保留驱动程序，因此重新启动后显卡会恢复。\n\n请先保存您的工作。仍要卸载吗？", es: "«{}» es una tarjeta gráfica. La pantalla puede quedarse en negro o bajar a una resolución baja hasta reiniciar. Windows conserva el controlador, así que la tarjeta vuelve tras reiniciar.\n\nGuarde antes su trabajo. ¿Quitarla de todos modos?", de: "„{}“ ist eine Grafikkarte. Der Bildschirm kann schwarz werden oder auf eine niedrige Auflösung wechseln und bis zum Neustart so bleiben. Windows behält den Treiber, nach einem Neustart ist die Karte wieder da.\n\nSpeichern Sie zuerst Ihre Arbeit. Trotzdem entfernen?", fr: "« {} » est une carte graphique. L'écran peut devenir noir ou passer en basse résolution et le rester jusqu'au redémarrage. Windows conserve le pilote : la carte revient après un redémarrage.\n\nEnregistrez d'abord votre travail. La supprimer quand même ?", tr: "'{}' bir ekran kartı. Ekran kararabilir veya düşük çözünürlüğe geçebilir ve yeniden başlatana kadar öyle kalabilir. Windows sürücüyü saklar, bu yüzden kart yeniden başlatınca geri gelir.\n\nÖnce çalışmanızı kaydedin. Yine de kaldırılsın mı?", tw: "「{}」是顯示卡。螢幕可能會變黑或降為低解析度，直到重新啟動為止。Windows 會保留驅動程式，因此重新啟動後顯示卡會恢復。\n\n請先儲存您的工作。仍要移除嗎？", ko: "'{}'은(는) 그래픽 카드입니다. 화면이 검게 변하거나 낮은 해상도로 바뀌어 다시 시작할 때까지 그대로일 수 있습니다. Windows가 드라이버를 보관하므로 다시 시작하면 카드가 돌아옵니다.\n\n먼저 작업을 저장하세요. 그래도 제거할까요?", uk: "«{}» — відеокарта. Екран може згаснути або перейти в низьку роздільну здатність і залишитися таким до перезавантаження. Драйвер залишається у Windows, тому після перезавантаження відеокарта повернеться.\n\nСпершу збережіть свою роботу. Усе одно видалити?", d.name)) {
        return;
    }
    let mut reboot = 0;
    let ok = unsafe {
        match what {
            Driver::Update => DiShowUpdateDevice(h, SET.get(), &d.data, 0, &mut reboot),
            Driver::Rollback => DiRollbackDriver(SET.get(), &d.data, h, 0, &mut reboot),
            Driver::Uninstall => DiUninstallDevice(h, SET.get(), &d.data, 0, &mut reboot),
        }
    } != 0;
    if !ok {
        let code = std::io::Error::last_os_error();
        // the wizard reports "cancelled" when it is just closed
        if code.raw_os_error() != Some(ERROR_CANCELLED as i32) {
            info(h, &format!("{code}\n\n{}", t!("Нужны права администратора: меню «Действие».", "Administrator rights are needed: see the Action menu.", tw: "需要系統管理員權限：請見「動作」選單。", uk: "Потрібні права адміністратора: меню «Дія».", es: "Se necesitan derechos de administrador: consulte el menú Acción.")));
        }
        return;
    }
    if reboot != 0 {
        info(h, t!("Изменения вступят в силу после перезагрузки", "The change takes effect after a restart", tw: "變更將於重新啟動後生效", uk: "Зміни набудуть чинності після перезавантаження", es: "El cambio surte efecto tras reiniciar"));
    }
    load();
}

fn rescan() {
    let mut root = 0;
    unsafe {
        if CM_Locate_DevNodeW(&mut root, null(), 0) == 0 {
            CM_Reenumerate_DevNode(root, CM_REENUMERATE_SYNCHRONOUS);
        }
    }
    load();
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let tree = tree(h, 1);
            let info = ctl(h, "EDIT", "", (ES_MULTILINE | ES_READONLY) as u32, WS_EX_CLIENTEDGE, 2);
            CTL.set([tree as isize, info as isize]);
            menu(h, &[(t!("Действие", "Action", tw: "動作", uk: "Дія", es: "Acción"), &[
                (1, t!("Включить", "Enable", tw: "啟用", uk: "Увімкнути", es: "Habilitar")),
                (2, t!("Отключить…", "Disable…", tw: "停用…", uk: "Вимкнути…", es: "Deshabilitar…")),
                (0, ""),
                (6, t!("Обновить драйвер…", "Update driver…", tw: "更新驅動程式…", uk: "Оновити драйвер…", es: "Actualizar controlador…")),
                (7, t!("Откатить драйвер…", "Roll back driver…", tw: "回復驅動程式…", uk: "Відкотити драйвер…", es: "Volver al controlador anterior…")),
                (8, t!("Удалить устройство…", "Uninstall device…", tw: "解除安裝裝置…", uk: "Видалити пристрій…", es: "Desinstalar dispositivo…")),
                (0, ""),
                (9, t!("Показать или скрыть отсутствующие", "Show or hide absent devices", tw: "顯示或隱藏未連線的裝置", uk: "Показати або приховати відсутні", es: "Mostrar u ocultar dispositivos ausentes")),
                (3, t!("Искать новое оборудование", "Scan for hardware changes", tw: "掃描硬體變更", uk: "Шукати нове обладнання", es: "Buscar cambios de hardware")),
                (4, t!("Обновить\tF5", "Refresh\tF5", tw: "重新整理\tF5", uk: "Оновити\tF5", es: "Actualizar\tF5")),
                (5, t!("Перезапустить от администратора", "Restart as administrator", tw: "以系統管理員身分重新啟動", uk: "Перезапустити від адміністратора", es: "Reiniciar como administrador")),
            ])]);
            load();
        }
        WM_SIZE => {
            let (cx, cy) = client(h);
            place(ctl_h(0), 0, 0, cx * 3 / 5, cy);
            place(ctl_h(1), cx * 3 / 5, 0, cx - cx * 3 / 5, cy);
        }
        WM_NOTIFY => {
            if notification(lp) == (1, TVN_SELCHANGEDW) {
                describe();
            }
        }
        WM_CONTEXTMENU if wp as isize == CTL.get()[0] => menu::open(h, lp),
        // menu and keys only: a control with the same id (the path field, the details box) sends WM_COMMAND too
        WM_COMMAND if lp == 0 => match wp & 0xffff {
            1 => change(h, true),
            2 => change(h, false),
            3 => rescan(),
            4 => load(),
            5 => elevate(h, "devices"),
            6 => driver(h, Driver::Update),
            7 => driver(h, Driver::Rollback),
            8 => driver(h, Driver::Uninstall),
            9 => {
                HIDDEN.set(!HIDDEN.get());
                load();
            }
            _ => {}
        },
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
    0
}

pub fn run() {
    let h = window("wintools-devices", t!("Диспетчер устройств", "Device Manager", tw: "裝置管理員", uk: "Диспетчер пристроїв", es: "Administrador de dispositivos"), 860, 600, proc, MAIN, 0);
    crate::gui::run(h, &[(false, VK_F5, 4)]);
}

#[cfg(test)]
mod tests {
    use super::{Guard, removal};

    #[test]
    fn a_graphics_card_goes_after_a_warning_the_rest_of_the_system_stays() {
        assert_eq!(removal("Display", false), Guard::Warn);
        for class in ["USB", "System", "DiskDrive", "Keyboard", "Mouse", "HIDClass", "Processor"] {
            assert_eq!(removal(class, false), Guard::Refuse, "{class}");
            assert_eq!(removal(class, true), Guard::Free, "{class}");
        }
        assert_eq!(removal("Display", true), Guard::Free);
        assert_eq!(removal("Bluetooth", false), Guard::Free);
    }
}
