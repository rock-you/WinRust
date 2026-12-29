//! Background Start menu shortcut and UWP app discovery.

use super::*;
use super::catalog::{Shown, program, replaced_by_wintools, shown_like_windows, url_starts_app, windows_tools};
use super::layout::has_exe_suffix;
use super::catalog::catalog;
use super::layout::BORN;
use winrust_common::apps::{is_gone, program_path};

pub(super) struct Apartment(bool);
impl Apartment {
    pub(super) fn new() -> Self { Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() }) }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 { unsafe { windows::Win32::System::Com::CoUninitialize() }; }
    }
}

fn read_links(entries: &[&[u16]], next: &std::sync::atomic::AtomicUsize) -> Vec<(Vec<u16>, (String, bool))> {
    let _com = Apartment::new();
    // Reuse only the apartment-local factory. Each file gets a fresh shell link.
    use windows::Win32::System::Com::{CoGetClassObject, IClassFactory};
    let factory = unsafe { CoGetClassObject::<IClassFactory>(&ShellLink, CLSCTX_INPROC_SERVER, None) }.ok();
    let mut links = Vec::new();
    // A single slow shell extension must not hold up the other shortcuts behind it.
    while let Some(path) = entries.get(next.fetch_add(1, Relaxed)) {
        let mut args = false;
        let target = unsafe { read_link(path, Some(&mut args), factory.as_ref()) }.to_lowercase();
        links.push((path.to_vec(), (target, args)));
    }
    links
}

const WATCH_SUBTREE: i32 = 1;
const DRAIN_LIMIT: usize = 64;
static START_WATCH: Mutex<[Option<isize>; 2]> = Mutex::new([None; 2]);

fn start_program_dir_slots() -> [Option<PathBuf>; 2] {
    let dir = |var| std::env::var_os(var).map(|b| PathBuf::from(b).join(r"Microsoft\Windows\Start Menu\Programs"));
    [dir("ProgramData"), dir("APPDATA")]
}

fn start_program_dirs() -> impl Iterator<Item = PathBuf> {
    start_program_dir_slots().into_iter().flatten()
}

/// Arms subtree change notifications per Start Menu Programs folder and drains pending signals before scanning.
/// Failed handles are closed and cleared so the next scan re-arms them.
fn arm_start_watch() {
    use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    const MASK: u32 = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let Ok(mut watch) = START_WATCH.lock() else { return };
    for (slot, dir) in watch.iter_mut().zip(start_program_dir_slots()) {
        if let Some(h) = *slot {
            for _ in 0..DRAIN_LIMIT {
                if unsafe { WaitForSingleObject(h as HANDLE, 0) } != WAIT_OBJECT_0 {
                    break;
                }
                if unsafe { FindNextChangeNotification(h as HANDLE) } == 0 {
                    unsafe { FindCloseChangeNotification(h as HANDLE) };
                    *slot = None;
                    break;
                }
            }
        }
        if slot.is_none()
            && let Some(dir) = dir
        {
            let path = wide(&dir.to_string_lossy());
            let h = unsafe { FindFirstChangeNotificationW(path.as_ptr(), WATCH_SUBTREE, MASK) };
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                *slot = Some(h as isize);
            }
        }
    }
}

/// Non-blocking check for whether either Start Menu Programs folder changed since the last scan.
pub(in crate::fly) fn start_dirs_changed() -> bool {
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    let Ok(watch) = START_WATCH.try_lock() else { return false };
    watch.iter().flatten().any(|&h| unsafe { WaitForSingleObject(h as HANDLE, 0) } == WAIT_OBJECT_0)
}

struct LoadingGuard;
impl Drop for LoadingGuard {
    fn drop(&mut self) {
        APPS_LOADING.store(false, Release);
    }
}

/// Background: collects the Start menu shortcuts and precomputes search keys.
pub fn load_apps() {
    if APPS_LOADING.swap(true, Acquire) {
        return;
    }
    let _loading = LoadingGuard;
    arm_start_watch();
    fn walk(dir: &std::path::Path, depth: u8, out: &mut Vec<AppEntry>, born: &mut std::collections::HashMap<String, u64>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if depth < 4 && e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && p.is_dir())) {
                walk(&p, depth + 1, out, born);
                continue;
            }
            let is = |ext: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext));
            // .appref-ms: a ClickOnce app's Start entry (it has no .lnk, and the Apps folder ids below skip it)
            // .url: a game of Steam or Epic has no other shortcut
            if is("lnk") || is("appref-ms") || (is("url") && std::fs::read(&p).is_ok_and(|b| url_starts_app(&String::from_utf8_lossy(&b)))) {
                let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
                let entry = AppEntry::new(winrust_common::tables::start_name(&name).to_owned(), wide(&p.to_string_lossy()), false);
                if !winrust_common::apps::is_uninstall_entry(&entry.lower) {
                    // On Windows the directory enumeration already returned these timestamps.
                    if !is("appref-ms")
                        && let Some(time) = e.metadata().and_then(|m| m.created()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
                        born.insert(entry.path_str.clone(), time.as_secs());
                    }
                    out.push(entry);
                }
            }
        }
    }
    let folder_worker = std::thread::Builder::new().spawn(catalog);
    let mut born = std::collections::HashMap::new();
    let mut v = Vec::new();
    for dir in start_program_dirs() {
        walk(&dir, 0, &mut v, &mut born);
    }
    let like = crate::opt(crate::Opt::StartAll) == 0;
    // like Windows' Start: a shortcut the Apps folder also lists (by its target) is one entry, under the Apps folder's name
    // ("Magnify.lnk" is "Magnifier"). Only a target that one shortcut alone has: several command prompts all point at cmd.exe
    let mut by_target = std::collections::HashMap::<String, Option<usize>>::new();
    // what each app is called, for the dock: a shortcut's name by the exe it starts (one without arguments first, then
    // the shorter name), a store app's by its app id
    // The Windows-style list needs current targets for deduplication and filtering.
    // The full list uses the previous cache for the dock as before.
    let mut links = LNK_SEEN.lock().unwrap().take().filter(|_| !like).unwrap_or_default();
    // Resolve the shortcuts concurrently with AppsFolder. Avoid creating a thread for every link.
    let missing: Vec<_> = v.iter().map(|a| a.path.as_slice()).filter(|p| !links.contains_key(*p)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let folder = std::thread::scope(|scope| {
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(12).min(missing.len().div_ceil(8));
        let mut jobs = Vec::new();
        for _ in 1..workers {
            match std::thread::Builder::new().spawn_scoped(scope, || read_links(&missing, &next)) {
                Ok(job) => jobs.push(job),
                Err(_) => break,
            }
        }
        if !missing.is_empty() { links.extend(read_links(&missing, &next)); }
        let folder = folder_worker.map_or_else(|_| catalog(), |job| job.join().unwrap());
        for job in jobs { links.extend(job.join().unwrap()); }
        folder
    });
    {
        // drop shortcuts of uninstalled programs in both Start modes (#2092, #3965). `links` has lower-case targets,
        // which may not match on disk ("İ"): ask again with the name as written.
        let _com = Apartment::new();
        v.retain(|a| !is_gone(&links[&a.path].0) || !is_gone(&unsafe { crate::lnk_path(&a.path) }));
    }
    {
        let mut exes = std::collections::HashMap::<String, (bool, String)>::new();
        for (i, AppEntry { name, path, .. }) in v.iter().enumerate() {
            let (target, args) = &links[path];
            if like && !target.is_empty() {
                by_target.entry(target.clone()).and_modify(|e| *e = None).or_insert(Some(i));
            }
            if !target.ends_with(".exe") {
                continue;
            }
            let better = exes.get(target).is_none_or(|old| (*args, name.len()) < (old.0, old.1.len()));
            if better {
                exes.insert(target.clone(), (*args, name.clone()));
            }
        }
        let ids = folder.iter().map(|(name, id, _, _)| (id.to_lowercase(), name.clone())).collect();
        *APP_NAMES.lock().unwrap() = Some((exes.into_iter().map(|(k, v)| (k, v.1)).collect(), ids));
    }
    let folder_ids: HashSet<String> = folder.iter().map(|(_, id, _, _)| id.to_lowercase()).collect();
    // Store apps (Settings, Calculator, Terminal, Photos...) have no .lnk: the shell's Apps folder lists them
    let have: HashSet<String> = v.iter().map(|a| a.lower.clone()).collect();
    for (name, id, target, time) in folder {
        let ok = id.contains('!') || has_exe_suffix(&id) || id.starts_with("Microsoft.Windows."); // apps, not docs / web links
        if let Some(i) = target.and_then(|t| by_target.get(&t).copied().flatten()) {
            if v[i].name != name {
                let path = v[i].path.clone();
                v[i] = AppEntry::new(name, path, false);
            }
            continue;
        }
        if program_path(&id).is_some_and(|p| is_gone(&p)) {
            continue;
        }
        if ok && !uninstall::gone(&id) {
            let entry = AppEntry::new(name, wide(&format!(r"shell:AppsFolder\{id}")), false);
            if !have.contains(&entry.lower) && !winrust_common::apps::is_uninstall_entry(&entry.lower) {
                if time > 0 { born.insert(entry.path_str.clone(), time); }
                v.push(entry);
            }
        }
    }
    // the classic panels Windows' own search finds and neither list above has (#307)
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    for (name, file) in [
        (t!("Программы и компоненты", "Programs and Features", ar: "البرامج والميزات", ja: "プログラムと機能", pt: "Programas e Recursos", zh: "程序和功能", es: "Programas y características", de: "Programme und Features", fr: "Programmes et fonctionnalités", tr: "Programlar ve Özellikler", tw: "程式和功能", uk: "Програми та засоби", pl: "Programy i funkcje"), "appwiz.cpl"),
        (t!("Диспетчер устройств", "Device Manager", ar: "إدارة الأجهزة", ja: "デバイス マネージャー", pt: "Gerenciador de Dispositivos", zh: "设备管理器", es: "Administrador de dispositivos", de: "Geräte-Manager", fr: "Gestionnaire de périphériques", tr: "Aygıt Yöneticisi", tw: "裝置管理員", uk: "Диспетчер пристроїв", pl: "Menedżer urządzeń"), "devmgmt.msc"),
        (t!("Управление дисками", "Disk Management", ar: "إدارة الأقراص", ja: "ディスクの管理", pt: "Gerenciamento de Disco", zh: "磁盘管理", es: "Administración de discos", de: "Datenträgerverwaltung", fr: "Gestion des disques", tr: "Disk Yönetimi", tw: "磁碟管理", uk: "Керування дисками", pl: "Zarządzanie dyskami"), "diskmgmt.msc"),
        (t!("Сетевые подключения", "Network Connections", ar: "اتصالات الشبكة", ja: "ネットワーク接続", pt: "Conexões de Rede", zh: "网络连接", es: "Conexiones de red", de: "Netzwerkverbindungen", fr: "Connexions réseau", tr: "Ağ Bağlantıları", tw: "網路連線", uk: "Мережеві підключення", pl: "Połączenia sieciowe"), "ncpa.cpl"),
        (t!("Свойства системы", "System Properties", ar: "خصائص النظام", ja: "システムのプロパティ", pt: "Propriedades do Sistema", zh: "系统属性", es: "Propiedades del sistema", de: "Systemeigenschaften", fr: "Propriétés système", tr: "Sistem Özellikleri", tw: "系統內容", uk: "Властивості системи", pl: "Właściwości systemu"), "sysdm.cpl"),
    ] {
        v.push(AppEntry::new(name.to_string(), wide(&format!(r"{sys}\System32\{file}")), false));
    }
    // with wintools installed, list its programs instead of the ones it replaces
    if std::env::var_os("ProgramFiles").is_some_and(|p| PathBuf::from(p).join(r"wintools\wintools.exe").is_file()) {
        v.retain(|a| !replaced_by_wintools(&a.path_str));
    }
    // what Windows' own Start lists: no manuals, web links, installers or uninstallers; its own tools in one Windows Tools folder
    if like {
        let windir = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
        v.retain_mut(|a| {
            // a .url was looked into when it was found: only one that starts a program is here
            let shortcut = [".lnk", ".url"].iter().any(|ext| a.path_str.to_lowercase().ends_with(ext));
            let target = if let Some(id) = a.path_str.strip_prefix(r"shell:AppsFolder\") {
                id.to_lowercase()
            } else if shortcut {
                links.get(&a.path).map(|v| v.0.clone()).unwrap_or_default()
            } else {
                a.path_str.to_lowercase()
            };
            match shown_like_windows(a.group.as_deref(), &a.name, &target, &windir, shortcut) {
                Shown::No => false,
                Shown::Tool => { a.group = Some(windows_tools().to_string()); true }
                Shown::App => true,
            }
        });
    }
    v.iter_mut().for_each(|a| a.program = program(&a.path_str, links.get(&a.path)));
    *LNK_SEEN.lock().unwrap() = Some(links);
    v.sort_unstable_by(|a, b| crate::start_index::compare_names(&a.name, &b.name));
    v.dedup_by(|a, b| a.lower == b.lower);
    // a row for every Start menu folder with several apps in it (#273): "group:<folder>" opens and closes it
    let mut count = std::collections::BTreeMap::<String, u32>::new();
    v.iter().filter_map(|a| a.group.clone()).for_each(|g| *count.entry(g).or_default() += 1);
    v.extend(count.into_iter().filter(|c| c.1 > 1).map(|(g, _)| { let id = wide(&format!("{GROUP}{g}")); AppEntry::new(g, id, false) }));
    v.sort_unstable_by(|a, b| crate::start_index::compare_names(&a.name, &b.name));
    // Pre-warm every app icon so opening Start and scrolling down shows icons at once: warming only the first
    // screenful left the rows below it iconless until the worker caught up (a screenshot taken right after
    // scrolling caught blank rows).
    let px = icon_px().max(sc(48)).max(16);
    *BORN.lock().unwrap() = Some(born);
    uninstall::refresh(&v);
    // Only what was not there before: queueing the whole list again made the first Start after a minute reload every icon
    // and repaint itself whole for each of them, in the middle of its own animation.
    let mut apps = APPS.lock().unwrap();
    let same = apps.len() == v.len() && apps.iter().zip(&v).all(|(a, b)| a.name == b.name && a.path == b.path && a.program == b.program);
    let had: HashSet<&[u16]> = apps.iter().map(|a| a.path.as_slice()).collect();
    let warm: Vec<Vec<u16>> = v.iter().filter(|a| !a.is_group && !had.contains(a.path.as_slice())).map(|a| a.path.clone()).collect();
    if !same {
        *apps = v;
        APPS_GEN.fetch_add(1, Release);
    }
    drop(apps);
    let pins_changed = super::pins_io::prune_gone_pins(&folder_ids);
    LAST_APPS_LOAD.store(unsafe { now_ms() }, Relaxed);
    drop(_loading);
    if same && !pins_changed {
        return;
    }
    for path in warm {
        enqueue_icon(path, px);
    }
    let hw = START_HW.load(Relaxed);
    if hw != 0 {
        // wp == 1 signals that pins were pruned so fly/wnd.rs reloads pins before repainting.
        unsafe { PostMessageW(hw as HWND, WM_APP_APPS, usize::from(pins_changed), 0) };
    }
}
