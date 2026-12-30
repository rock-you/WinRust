#![windows_subsystem = "windows"]
#[macro_use]
extern crate winrust_common;
mod app;
mod boost;
mod data;
mod draw;
mod gpu;
mod history;
mod hw;
mod inspector;
mod leaks;
mod model;
mod net;
mod perf;
mod res;
mod single;
mod startup;
mod store;
mod suspect;
mod sys;
mod typeahead;
mod ui;
mod unlock;
mod warm;

use app::*;
use data::*;
use model::*;
use native_windows_gui as nwg;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};
use ui::*;
use winapi::um::winuser::*;

thread_local! {
    static UIA_HWND: Cell<Option<isize>> = const { Cell::new(None) };
}

/// Headless check of the inspector's data paths: the security token, the handle types, the per-process GPU
/// counters. Lines go to stdout; exit 0 when token and handles answer, 2 when they do not. The GPU part only
/// reports — machines without a GPU Engine counter set (VMs) are fine.
fn diag_selftest() -> i32 {
    winrust_common::utf8_console();
    let pid = std::process::id();
    let deep = inspector::inspect_process_with_exe(pid, 0, None);
    println!("integrity={:?} elevated={:?} arch={:?}", deep.security.integrity, deep.security.elevated, deep.security.arch);
    let types = winrust_common::locksmith::handle_types_of(pid);
    let named: Vec<String> = types
        .iter()
        .map(|t| format!("{}×{}", t.count, if t.name.is_empty() { format!("type{}", t.index) } else { t.name.clone() }))
        .collect();
    println!("handles: {}", named.join(", "));
    let a = gpu::gpu_engine_running();
    std::thread::sleep(Duration::from_millis(500));
    let b = gpu::gpu_engine_running();
    match (a, b) {
        (Some(a), Some(b)) => {
            // system-wide utilization over the measured window: DWM and the compositor usually make this nonzero
            let wall_100ns = 500 * 10_000u64;
            let sys: u64 = b
                .iter()
                .filter_map(|g2| a.iter().find(|g1| g1.pid == g2.pid).map(|g1| g2.running_100ns.saturating_sub(g1.running_100ns)))
                .sum();
            println!(
                "gpu system util ≈ {:.1}% over 500 ms ({} engine pids, ours={:?})",
                gpu::gpu_percent(sys, wall_100ns).unwrap_or(0.0),
                b.len(),
                b.iter().find(|g| g.pid == pid).map(|g| (g.engines, g.running_100ns))
            );
        }
        _ => println!("gpu counters: none (VM or disabled)"),
    }
    let ok = types.iter().any(|t| t.name == "File") && !deep.security.integrity.is_empty();
    let pmv2 = dpi_awareness_is_permonitorv2();
    println!("dpi awareness = {}", if pmv2 { "PerMonitorV2" } else { "not PerMonitorV2 (manifest not honored)" });
    // the Modules-tab signature path: a system dll must come back Signed through the same WinVerifyTrust
    // call the background check uses
    let k32 = format!(
        "{}\\System32\\kernel32.dll",
        std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())
    );
    let sig = crate::suspect::verify(&k32);
    println!("signature check: kernel32 = {sig:?}");
    if ok && pmv2 && sig == crate::suspect::Sig::Signed {
        0
    } else {
        2
    }
}

/// The manifest's PerMonitorV2, as the process actually runs: the thread default is the process default
/// (nothing in this process changes it), so comparing it against the PMV2 handle proves the system
/// honored the manifest — which is the whole point of the flip.
fn dpi_awareness_is_permonitorv2() -> bool {
    use windows_sys::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetThreadDpiAwarenessContext,
    };
    unsafe { AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 }
}

/// Самопроверка ETW: сессия + трафик через localhost + чтение счётчиков своего процесса. Результат — в файл.
fn net_selftest(out: &str) {
    use std::io::{Read, Write};
    let report = (|| -> Result<String, String> {
        let ses = net::start().ok_or(t!("не удалось запустить ETW-сессию (нужны права администратора)", "could not start the ETW session (administrator rights needed)", ar: "تعذر بدء جلسة ETW (يلزم حقوق المسؤول)", ja: "ETW セッションを開始できませんでした (管理者権限が必要です)", pt: "não foi possível iniciar a sessão ETW (são necessários direitos de administrador)", zh: "无法启动 ETW 会话（需要管理员权限）", es: "no se pudo iniciar la sesión ETW (se necesitan permisos de administrador)", de: "ETW-Sitzung konnte nicht gestartet werden (Administratorrechte erforderlich)", fr: "impossible de démarrer la session ETW (droits d’administrateur requis)", tr: "ETW oturumu başlatılamadı (yönetici izni gerekiyor)", tw: "無法啟動 ETW 工作階段（需要系統管理員權限）", uk: "не вдалося запустити сеанс ETW (потрібні права адміністратора)", pl: "nie udało się uruchomić sesji ETW (wymagane uprawnienia administratora)"))?;
        std::thread::sleep(Duration::from_millis(500));
        let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let addr = l.local_addr().map_err(|e| e.to_string())?;
        let srv = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = vec![0u8; 100_000];
            let mut got = 0;
            while got < 200_000 {
                match c.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got += n,
                }
            }
        });
        let mut c = std::net::TcpStream::connect(addr).map_err(|e| e.to_string())?;
        c.write_all(&vec![7u8; 200_000]).map_err(|e| e.to_string())?;
        drop(c);
        let _ = srv.join();
        std::thread::sleep(Duration::from_secs(2));
        let me = std::process::id();
        let all = net::drain();
        net::stop(ses);
        let (rx, tx) = all.get(&me).copied().unwrap_or((0, 0));
        Ok(tf!("pid={me} принято={rx} отправлено={tx} процессов_в_данных={}", "pid={me} received={rx} sent={tx} processes_in_data={}", ja: "pid={me} 受信={rx} 送信={tx} データ内のプロセス={}", pt: "pid={me} recebido={rx} enviado={tx} processos_nos_dados={}", zh: "pid={me} received={rx} sent={tx} processes_in_data={}", es: "pid={me} recibido={rx} enviado={tx} procesos_en_datos={}", de: "pid={me} empfangen={rx} gesendet={tx} Prozesse_in_Daten={}", tr: "pid={me} alınan={rx} gönderilen={tx} veri_işlemleri={}", tw: "pid={me} 已接收={rx} 已傳送={tx} 資料中的處理程序數={}", uk: "pid={me} отримано={rx} надіслано={tx} процесів_у_даних={}", pl: "pid={me} received={rx} sent={tx} processes_in_data={}", all.len()))
    })();
    let _ = std::fs::write(out, report.unwrap_or_else(|e| tf!("ОШИБКА: {e}", "ERROR: {e}", ar: "خطأ: {e}", ja: "エラー: {e}", pt: "ERRO: {e}", zh: "错误：{e}", es: "ERROR: {e}", de: "FEHLER: {e}", fr: "ERREUR : {e}", tr: "HATA: {e}", tw: "錯誤：{e}", uk: "ПОМИЛКА: {e}", pl: "BŁĄD: {e}")));
}

/// (Re)registers the global "show the task manager" hotkey from the shortcut settings (none = off).
fn sync_hotkey(hwnd: winapi::shared::windef::HWND) {
    use winrust_common::shortcuts::{get, Action};
    unsafe { UnregisterHotKey(hwnd, 1) };
    let s = get(Action::TaskmgrToggle);
    if !s.is_none() {
        unsafe { RegisterHotKey(hwnd, 1, s.mods | 0x4000 /* MOD_NOREPEAT */, s.vk) };
    }
}

fn xy(l: isize) -> (i32, i32) {
    ((l & 0xFFFF) as i16 as i32, ((l >> 16) & 0xFFFF) as i16 as i32)
}

/// Если диспетчер уже запущен (именованный мьютекс жив), показывает его окно (даже спрятанное в трей) и возвращает true.
/// Мьютекс держится до конца процесса: его хэндл намеренно не закрываем.
fn bring_running_forward(hidden: bool) -> bool {
    use winapi::um::{errhandlingapi::GetLastError, synchapi::CreateMutexW};
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        CreateMutexW(std::ptr::null_mut(), 0, w("Local\\RTaskMgrWindow").as_ptr());
        if GetLastError() != winapi::shared::winerror::ERROR_ALREADY_EXISTS {
            return false;
        }
        if hidden {
            return true; // автозагрузка, а диспетчер уже открыт: второй значок в трее не нужен
        }
        let title = w(t!("Диспетчер задач", "Task Manager", ar: "إدارة المهام", ja: "タスク マネージャー", pt: "Gerenciador de Tarefas", zh: "任务管理器", es: "Administrador de tareas", de: "Task-Manager", fr: "Gestionnaire des tâches", tr: "Görev Yöneticisi", tw: "工作管理員", uk: "Диспетчер завдань", pl: "Menedżer zadań"));
        let h = FindWindowW(w("NativeWindowsGuiWindow").as_ptr(), title.as_ptr());
        if h.is_null() {
            return false; // окна не нашли (у первой копии другой язык): лучше второе окно, чем никакого
        }
        ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
        // SAFETY: the live window of the already-running copy, found just above.
        // a plain SetForegroundWindow is refused over another app's window (#272)
        winrust_common::fg::force(h as _);
        true
    }
}

fn main() {
    winrust_common::launch::trust_env(); // upstream #3081: HKCU env vars must not hijack an elevated process
    winrust_common::crash::install("rtaskmgr-win32");
    let args: Vec<String> = winrust_common::launch::args().skip(1).collect();
    if args.iter().any(|a| a == "--diag-selftest") {
        std::process::exit(diag_selftest());
    }
    if args.iter().any(|x| x == "--snapshot") && args.iter().any(|x| x == "--json") {
        let top_n = args.iter().position(|x| x == "--top").and_then(|i| args.get(i + 1)?.parse::<usize>().ok()).unwrap_or(20).clamp(1, 200);
        std::process::exit(snapshot_json(top_n));
    }
    if let Some(i) = args.iter().position(|a| a == "--net-selftest") {
        if let Some(out) = args.get(i + 1) {
            return net_selftest(out);
        }
    }
    if args.first().is_some_and(|a| a == "--unlock") {
        let targets: Vec<std::path::PathBuf> = args[1..].iter().map(std::path::PathBuf::from).collect();
        unlock::run(targets);
        return;
    }
    // установщик при удалении: вернуть всё, что включили на странице «Ускорение» (код выхода 1 = что-то не вернулось)
    if args.first().is_some_and(|a| a == "--undo-speed") {
        let errs = boost::undo_all();
        for e in &errs {
            eprintln!("{e}");
        }
        std::process::exit(!errs.is_empty() as i32);
    }
    // повторный вызов с правами администратора из start_real_taskmgr: только открыть системный диспетчер
    if args.first().is_some_and(|a| a == "--real-taskmgr") {
        sys::start_real_taskmgr(&args[1..].join(" "), false);
        return;
    }
    // тяжёлая подготовка запуска (адаптеры GPU/NPU, счётчики PDH, статические сведения) уходит в поток сразу,
    // пока строится окно: иначе первый кадр ждёт её конца — сотни мс, на медленном ПК секунды
    let warm = warm::start();
    // Без прав администратора диспетчер не закроет защищённые процессы (Malwarebytes и т.п.): перезапускаемся через
    // задачу планировщика — с правами и без UAC. "--tray" передаём файлом: у задачи нет аргументов.
    let tray_flag = store::dir().join("tray.flag");
    if !sys::is_admin() {
        if args.iter().any(|a| a == "--tray") {
            let _ = winrust_common::user_fs::create_dir_all(store::dir());
            let _ = winrust_common::user_fs::write(&tray_flag, "");
        }
        if sys::run_elevated_task() {
            return;
        }
        let _ = winrust_common::user_fs::remove_file(&tray_flag);
    }
    // Только один экземпляр: второй запуск (Ctrl+Shift+Esc, ярлык, «Параметры» → автозагрузка) поднимает уже
    // открытое окно. Из автозагрузки — молча выходим, чтобы вход в систему не открывал окно сам.
    // Мьютекс берём после перезапуска с правами администратора: иначе его держал бы промежуточный процесс.
    let title = t!("Диспетчер задач", "Task Manager", ar: "إدارة المهام", ja: "タスク マネージャー", pt: "Gerenciador de Tarefas", zh: "任务管理器", es: "Administrador de tareas", de: "Task-Manager", fr: "Gestionnaire des tâches", tr: "Görev Yöneticisi", tw: "工作管理員", uk: "Диспетчер завдань", pl: "Menedżer zadań");
    let restarting = sys::is_admin() && args.first().is_some_and(|a| a == "--restart-admin");
    if !single::claim(restarting) {
        // consumed here too: a flag left behind would keep every later launch hidden
        let from_tray = sys::is_admin() && winrust_common::user_fs::remove_file(&tray_flag).is_ok();
        if !args.iter().any(|a| a == "--tray") && !from_tray && !tray_flag.exists() {
            single::activate_existing(title);
        }
        return;
    }
    let ifeo = sys::taskmgr_args(&args); // Some = нас запустили вместо taskmgr.exe
    // Мы подменяем системный диспетчер: если упадём, Ctrl+Shift+Esc не должен остаться без ответа.
    // (panic = "abort" всё равно сначала вызывает этот хук.)
    let fallback_args = ifeo.clone().unwrap_or_default();
    std::panic::set_hook(Box::new(move |info| {
        let dir = store::dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("crash.log"), format!("{info}\n{}", std::backtrace::Backtrace::force_capture()));
        sys::start_real_taskmgr(&fallback_args, true);
    }));
    let hidden = args.iter().any(|a| a == "--tray") || (sys::is_admin() && winrust_common::user_fs::remove_file(&tray_flag).is_ok()); // запуск из автозагрузки: сразу в трей
    if bring_running_forward(hidden) {
        return; // одно окно, как у системного диспетчера: каждый Ctrl+Shift+Esc не плодит копии (#172)
    }
    nwg::enable_visual_styles();
    nwg::init().expect("не удалось инициализировать Win32");
    let scale = nwg::scale_factor();
    let mut font = nwg::Font::default();
    nwg::Font::builder().family("Segoe UI").size(17).build(&mut font).unwrap();
    nwg::Font::set_global_default(Some(font));

    store::trim_history(10_080);
    let cfg = store::load();
    // `taskmgr /0 /startup` (так «Параметры» открывают автозагрузку) — сразу на эту страницу
    let startup_asked = ifeo.as_deref().is_some_and(|a| a.to_lowercase().contains("/startup"));
    let page = if startup_asked { Page::Startup } else { NAV.get(cfg.view).map_or(Page::Processes, |n| n.0) };

    // иконки из ресурса exe (id 1); если ресурса нет — системная
    let embed = nwg::EmbedResource::load(None).ok();
    let load_icon = |out: &mut nwg::Icon, size: (u32, u32)| {
        let ok = embed.as_ref().is_some_and(|e| nwg::Icon::builder().source_embed(Some(e)).source_embed_id(1).size(Some(size)).build(out).is_ok());
        if !ok {
            nwg::Icon::builder().source_system(Some(nwg::OemIcon::Information)).build(out).unwrap();
        }
    };
    let (mut icon_big, mut tray_icon) = (nwg::Icon::default(), nwg::Icon::default());
    load_icon(&mut icon_big, (32, 32));
    load_icon(&mut tray_icon, (16, 16));

    let mut win = nwg::Window::default();
    nwg::Window::builder()
        .flags(if hidden { nwg::WindowFlags::MAIN_WINDOW } else { nwg::WindowFlags::MAIN_WINDOW | nwg::WindowFlags::VISIBLE })
        .icon(Some(&icon_big))
        .size((cfg.size.0 as i32, cfg.size.1 as i32))
        .position(cfg.pos)
        .title(title)
        .build(&mut win)
        .unwrap();
    // метка окна: по ней второй запуск находит это окно, не открывая доступ к процессу (UAC-граница)
    if let Some(h) = win.handle.hwnd() {
        single::mark_window(h);
        single::ensure_on_screen(h);
        enable_file_drop(h as _);
        let hs = h as *mut std::ffi::c_void;
        winrust_common::uia::attach_tree(hs, "WinRust Task Manager");
        // SAFETY: the task manager's own main window, just created, on its creating thread
        unsafe { winrust_common::uia::subclass(hs) }; // nwg owns the procedure: a comctl32 subclass answers WM_GETOBJECT
        UIA_HWND.with(|s| s.set(Some(h as isize)));
    }
    let mut search = nwg::TextInput::default();
    nwg::TextInput::builder()
        .parent(&win)
        .placeholder_text(Some(t!("Введите имя, издателя или PID для поиска", "Type a name, publisher or PID to search", ja: "名前、発行元、または PID を入力して検索", pt: "Digite um nome, editor ou PID para pesquisar", zh: "输入名称、发布者或 PID 进行搜索", es: "Escribe un nombre, editor o PID para buscar", de: "Namen, Herausgeber oder PID zum Suchen eingeben", fr: "Saisissez un nom, un éditeur ou un PID pour rechercher", tr: "Aramak için ad, yayıncı veya PID yaz", tw: "輸入名稱、發行者或 PID 以搜尋", uk: "Введіть назву, видавця або PID для пошуку")))
        .flags(nwg::TextInputFlags::VISIBLE | nwg::TextInputFlags::TAB_STOP)
        .position((0, 0))
        .size((300, 20))
        .build(&mut search)
        .unwrap();
    // поле ввода окна «Запустить новую задачу»: контрол создаётся сразу, показывается по требованию
    let mut run_input = nwg::TextInput::default();
    nwg::TextInput::builder()
        .parent(&win)
        .placeholder_text(Some(t!("например, notepad.exe", "e.g. notepad.exe", ar: "مثال: notepad.exe", ja: "例: notepad.exe", pt: "por exemplo, notepad.exe", zh: "例如 notepad.exe", es: "p. ej., notepad.exe", tw: "例如 notepad.exe", uk: "наприклад, notepad.exe", fr: "p. ex. notepad.exe", de: "z. B. notepad.exe", tr: "ör. notepad.exe", pl: "np. notepad.exe")))
        .flags(nwg::TextInputFlags::TAB_STOP)
        .position((0, 0))
        .size((200, 22))
        .build(&mut run_input)
        .unwrap();
    #[allow(deprecated)] // the plain WM_TIMER is all a 1-second refresh needs; AnimationTimer runs its own thread
    let mut timer = nwg::Timer::default();
    #[allow(deprecated)]
    nwg::Timer::builder().parent(&win).interval(1000).stopped(false).build(&mut timer).unwrap();
    let mut tray = nwg::TrayNotification::default();
    nwg::TrayNotification::builder().parent(&win).icon(Some(&tray_icon)).tip(Some(t!("Диспетчер задач (Rust)", "Task Manager (Rust)", ar: "إدارة المهام (Rust)", ja: "タスク マネージャー (Rust)", pt: "Gerenciador de Tarefas (Rust)", zh: "任务管理器（Rust）", es: "Administrador de tareas (Rust)", de: "Task-Manager (Rust)", fr: "Gestionnaire des tâches (Rust)", tr: "Görev Yöneticisi (Rust)", tw: "工作管理員（Rust）", uk: "Диспетчер завдань (Rust)", pl: "Menedżer zadań (Rust)"))).build(&mut tray).unwrap();

    let ui = Ui {
        page,
        nav_open: false,
        th: theme(true),
        rows: vec![],
        sel: None,
        multi_sel: HashSet::new(),
        hold: None,
        hover_list: false,
        expanded: HashSet::new(),
        sorts: HashMap::from([(Page::Processes, (cfg.sort.min(7), cfg.desc))]),
        search: String::new(),
        hit: Hit::None,
        mouse: (0, 0),
        scroll: 0.0,
        drag: None,
        perf_sel: draw::PerfKind::Cpu,
        toast: None,
        tip: None,
        lay: None,
        last_click: None,
        col_drag: None,
        run: false,
        conn_filter: ConnFilter::All,
        picking_window: false,
        paused: false,
        inspect_tab: inspector::InspectTab::Overview,
        inspect_cache: None,
        detail_scroll: 0.0,
        hist_mode: app::HistMode::Timeline,
        hist_range: history::HistRange::Hour1,
        hist_hover: None,
    };
    let app = Rc::new(App {
        win,
        search,
        run_input,
        timer,
        tray,
        tray_icon,
        icon_big,
        data: RefCell::new(Data::new_warm(cfg.clone(), warm)),
        ui: RefCell::new(ui),
        fonts: Fonts::new(scale),
        scale,
        edit_brush: Cell::new(0),
        search_rect: Cell::new(R::new(0, 0, 0, 0)),
        run_rect: Cell::new(R::new(0, 0, 0, 0)),
        last_tick: Cell::new(Instant::now()),
    });
    app.apply_theme();
    // the sidebar becomes UIA regions: the tree provider needs the app handle for Invoke, and the invoke
    // subclass must sit above the common::uia one (nwg drops a WM_APP id it never bound)
    app::uia_bind(app.clone());
    UIA_HWND.with(|s| {
        if let Some(h) = s.get() {
            unsafe { app::uia_invoke_subclass(h as winapi::shared::windef::HWND) };
        }
    });
    {
        let mut d = app.data.borrow_mut();
        match page {
            Page::Startup => d.load_startup(),
            Page::History => d.load_history(),
            Page::Connections => d.load_connections(),
            _ => {}
        }
    }
    app.tick();
    app.apply_speed(); // сохранённая частота обновления (в том числе «Приостановлено»)

    // глобальная горячая клавиша показа окна (по умолчанию Ctrl+Alt+T), меняется в rust-shortcuts
    let hwnd = app.win.handle.hwnd().unwrap();
    sync_hotkey(hwnd);
    winrust_common::shortcuts::allow_broadcast(hwnd as _); // this window may be elevated

    // второй запуск присылает это сообщение: показать окно вместо второго диспетчера задач
    let activate_msg = single::activate_message();

    let a = app.clone();
    let _raw = nwg::bind_raw_event_handler(&app.win.handle, 0x10000, move |hwnd, msg, w, l| -> Option<isize> {
        // the panic net, same contract as the other programs' window procedures: a panic in the paint or a
        // mouse handler is logged by the hook to crash.log, the window and the process live on, the event is dropped
        netted(|| event(&a, hwnd, msg, w, l, activate_msg)).flatten()
    })
    .unwrap();

    /// The window's raw messages (paint, mouse, keys, hotkeys); runs through `netted`.
    fn event(a: &app::App, hwnd: winapi::shared::windef::HWND, msg: u32, w: usize, l: isize, activate_msg: u32) -> Option<isize> {
        match msg {
            WM_PAINT => {
                a.paint(hwnd);
                Some(0)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                a.refresh_system_theme();
                None
            }
            WM_ERASEBKGND => Some(1),
            WM_GETMINMAXINFO => unsafe {
                let mmi = &mut *(l as *mut MINMAXINFO);
                mmi.ptMinTrackSize = winapi::shared::windef::POINT { x: (860.0 * a.scale) as i32, y: (560.0 * a.scale) as i32 };
                Some(0)
            },
            WM_DPICHANGED => unsafe {
                // the window moved to a monitor with a different scale (PerMonitorV2 manifest): take the
                // system-suggested size so the window keeps its physical size, and let WM_SIZE invalidate.
                // The fonts and layout scale stay the startup monitor's until a rescale lands — the text
                // stays crisp either way, which is what the manifest flip buys.
                let r = &*(l as *const winapi::shared::windef::RECT);
                SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                Some(0)
            },
            WM_DISPLAYCHANGE => {
                single::ensure_on_screen(hwnd);
                None
            }
            WM_SIZE => {
                if w == SIZE_RESTORED {
                    single::ensure_on_screen(hwnd);
                }
                a.invalidate();
                None
            }
            WM_MOUSEMOVE => {
                let (x, y) = xy(l);
                a.on_mouse_move(hwnd, x, y);
                None
            }
            WM_MOUSELEAVE => {
                a.on_mouse_leave();
                None
            }
            WM_LBUTTONDOWN => {
                let (x, y) = xy(l);
                a.on_lbutton_down(hwnd, x, y);
                Some(0)
            }
            WM_LBUTTONUP => {
                a.on_lbutton_up();
                None
            }
            WM_RBUTTONUP => {
                let (x, y) = xy(l);
                a.on_rbutton_up(hwnd, x, y);
                Some(0)
            }
            WM_MOUSEWHEEL => {
                a.on_wheel(((w >> 16) & 0xFFFF) as i16);
                Some(0)
            }
            winrust_common::touch::WM_GESTURENOTIFY => unsafe {
                winrust_common::touch::allow_vertical_pan(hwnd as _);
                None
            },
            winrust_common::touch::WM_GESTURE => unsafe {
                if let Some(steps) = winrust_common::touch::vertical_pan_steps(hwnd as _, l, 24) {
                    if steps != 0 {
                        a.on_wheel((-steps).saturating_mul(120).clamp(i16::MIN as i32, i16::MAX as i32) as i16);
                    }
                    Some(0)
                } else {
                    None
                }
            },
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                a.on_key(hwnd, w as u32);
                None
            }
            WM_TIMER if w == 77 => {
                a.on_tip_timer(hwnd);
                Some(0)
            }
            WM_CTLCOLOREDIT => unsafe {
                // поле поиска: цвета как у плашки в шапке
                let th = a.ui.borrow().th;
                winapi::um::wingdi::SetTextColor(w as _, th.text.c());
                winapi::um::wingdi::SetBkColor(w as _, th.panel.c());
                Some(a.edit_brush.get())
            },
            m if m == winrust_common::shortcuts::msg() => {
                winrust_common::shortcuts::reload();
                sync_hotkey(hwnd);
                a.invalidate();
                Some(0)
            }
            WM_HOTKEY if w == 1 => {
                a.show_window();
                Some(0)
            }
            m if activate_msg != 0 && m == activate_msg => {
                a.show_window();
                Some(0)
            }
            WM_DROPFILES => {
                let paths = collect_dropped_files(w as _);
                a.on_drop_files(paths);
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if let Ok(mut ui) = a.ui.try_borrow_mut()
                    && ui.picking_window
                {
                    ui.picking_window = false;
                    drop(ui);
                    a.invalidate();
                }
                None
            }
            WM_SETCURSOR => {
                let (picking, over_col) = a
                    .ui
                    .try_borrow()
                    .map(|u| (u.picking_window, matches!(u.hit, Hit::ColResize(_))))
                    .unwrap_or((false, false));
                if picking {
                    unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_CROSS)) };
                    Some(1)
                } else if over_col {
                    unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_SIZEWE)) };
                    Some(1)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    let a = app.clone();
    let _h = nwg::full_bind_event_handler(&app.win.handle, move |evt, data, handle| {
        // the same panic net: one panic in a timer, tray or menu handler must not end the process
        let _ = netted(|| ui_event(&a, evt, data, handle));
    });

    /// The nwg-dispatched events (timer, tray, search field, menus); runs through `netted`.
    fn ui_event(a: &app::App, evt: nwg::Event, data: nwg::EventData, handle: nwg::ControlHandle) {
        use nwg::Event as E;
        match evt {
            E::OnWindowClose => {
                if let nwg::EventData::OnWindowClose(d) = data {
                    let (asked, to_tray) = { let c = &a.data.borrow().cfg; (c.tray_asked, c.to_tray) };
                    let to_tray = if asked { Some(to_tray) } else { a.ask_tray() };
                    if to_tray.is_none() {
                        d.close(false); // "Cancel": the window stays
                    } else if to_tray == Some(true) {
                        d.close(false);
                        a.save_settings();
                        a.win.set_visible(false);
                    } else {
                        a.quit();
                    }
                }
            }
            E::OnTimerTick => a.on_timer(),
            E::OnTextInput if handle == a.search.handle => a.on_search_changed(),
            E::OnMousePress(nwg::MousePressEvent::MousePressLeftUp) if handle == a.tray.handle => a.show_window(),
            E::OnContextMenu if handle == a.tray.handle => {
                let (x, y) = nwg::GlobalCursor::position();
                let items = a.tray_menu();
                if let Some(h) = a.win.handle.hwnd() {
                    if let Some(act) = a.show_menu(h, &items, x, y) {
                        a.do_act(act);
                    }
                }
            }
            _ => {}
        }
    }
    // started by a hotkey or another process: Windows may keep it behind the app in front (#272)
    if app.win.visible() {
        if let Some(h) = app.win.handle.hwnd() {
            // SAFETY: the task manager's own main window, just created, on this thread
            unsafe { winrust_common::fg::force(h as _) };
        }
    }

    // Enter — запустить, Esc — закрыть: клавиши приходят в поле ввода, до окна они не доходят
    let a = app.clone();
    let _run_keys = nwg::bind_raw_event_handler(&app.run_input.handle, 0x10001, move |_hwnd, msg, w, _l| -> Option<isize> {
        if msg != WM_KEYDOWN {
            return None;
        }
        match w as u32 {
            13 => {
                let _ = netted(|| a.run_command());
                Some(0)
            }
            27 => {
                let _ = netted(|| a.close_run_dialog());
                Some(0)
            }
            _ => None,
        }
    })
    .unwrap();
    nwg::dispatch_thread_events();
}

/// The panic net for the nwg event handlers: a panic (the hook has logged it to crash.log) must not unwind
/// through nwg's `extern "system"` callbacks — that ends the process. The event is simply dropped.
fn netted<T>(f: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

fn enable_file_drop(hwnd: winapi::shared::windef::HWND) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn ChangeWindowMessageFilterEx(hwnd: winapi::shared::windef::HWND, msg: u32, action: u32, info: *mut std::ffi::c_void) -> i32;
    }
    const MSGFLT_ALLOW: u32 = 1;
    const WM_COPYGLOBALDATA: u32 = 0x0049;
    const WM_COPYDATA: u32 = 0x004A;
    // Never let a medium-integrity process feed attacker-chosen paths into an elevated rtaskmgr window.
    if sys::is_admin() {
        return;
    }
    unsafe {
        winapi::um::shellapi::DragAcceptFiles(hwnd, 1);
        for msg in [WM_DROPFILES, WM_COPYDATA, WM_COPYGLOBALDATA] {
            ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, std::ptr::null_mut());
        }
    }
}

fn collect_dropped_files(hdrop: winapi::um::shellapi::HDROP) -> Vec<std::path::PathBuf> {
    use winapi::um::shellapi::{DragFinish, DragQueryFileW};
    let mut paths = Vec::new();
    unsafe {
        let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
            if len > 0 {
                let mut buf = vec![0u16; len as usize + 1];
                let got = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32);
                if got > 0 {
                    paths.push(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..got as usize])));
                }
            }
        }
        DragFinish(hdrop);
    }
    paths
}

fn json_escape(out: &mut String, s: &str) {
    use std::fmt::Write;
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn format_snapshot_json(cpu_count: usize, total_mem_kb: u64, used_mem_kb: u64, proc_count: usize, top: &[(u32, String, u64)]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"ok\":true,\"cpu_count\":{cpu_count},\"total_mem_kb\":{total_mem_kb},\"used_mem_kb\":{used_mem_kb},\"proc_count\":{proc_count},\"top\":["
    );
    for (i, (pid, name, mem_kb)) in top.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{{\"pid\":{pid},\"name\":");
        json_escape(&mut out, name);
        let _ = write!(out, ",\"memory_kb\":{mem_kb}}}");
    }
    out.push_str("]}");
    out
}

fn snapshot_json(top_n: usize) -> i32 {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    winrust_common::utf8_console();
    let mut s = match System::new() {
        Ok(sys) => sys,
        Err(e) => {
            eprintln!("sysinfo init failed: {e}");
            return 1;
        }
    };
    s.refresh_cpu_usage();
    s.refresh_memory();
    s.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory());
    let mut procs: Vec<(u32, String, u64)> = s
        .processes()
        .values()
        .map(|p| (p.pid().as_u32(), p.name().to_string_lossy().into_owned(), p.memory() / 1024))
        .collect();
    let proc_count = procs.len();
    procs.sort_by(|a, b| b.2.cmp(&a.2));
    procs.truncate(top_n);
    println!("{}", format_snapshot_json(s.cpus().len(), s.total_memory() / 1024, s.used_memory() / 1024, proc_count, &procs));
    0
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[test]
    fn snapshot_json_formats_and_escapes() {
        let out = format_snapshot_json(8, 16_000_000, 4_000_000, 2, &[(42, "a\"b\\c.exe".into(), 1234)]);
        assert_eq!(
            out,
            "{\"ok\":true,\"cpu_count\":8,\"total_mem_kb\":16000000,\"used_mem_kb\":4000000,\"proc_count\":2,\"top\":[{\"pid\":42,\"name\":\"a\\\"b\\\\c.exe\",\"memory_kb\":1234}]}"
        );
    }
}
