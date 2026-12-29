//! Тонкие обёртки над Win32: службы, приоритет/ядра/suspend, запуск от администратора, системный диспетчер задач.
use std::{collections::HashMap, mem::size_of, ptr::null_mut};
use winapi::shared::windef::HWND;
use winapi::um::{
    errhandlingapi::GetLastError,
    handleapi::CloseHandle,
    processthreadsapi::{GetPriorityClass, OpenProcess, SetPriorityClass},
    winbase::{
        ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetProcessAffinityMask, HIGH_PRIORITY_CLASS,
        IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    },
    winnt::{HANDLE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, SERVICE_WIN32},
    winsvc::*,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

// ---------- службы ----------
pub struct Svc {
    pub name: String,
    pub display: String,
    pub pid: u32,
    pub running: bool,
}

pub fn services() -> Vec<Svc> {
    let mut out = vec![];
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ENUMERATE_SERVICE);
        if scm.is_null() {
            return out;
        }
        let (mut need, mut cnt, mut resume) = (0u32, 0u32, 0u32);
        let enumerate = |buf: *mut u8, len: u32, need: &mut u32, cnt: &mut u32, resume: &mut u32| {
            EnumServicesStatusExW(
                scm, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, buf, len, need, cnt, resume, std::ptr::null(),
            )
        };
        enumerate(null_mut(), 0, &mut need, &mut cnt, &mut resume); // узнаём нужный размер
        let mut buf = vec![0u64; need as usize / 8 + 1024]; // u64 — для выравнивания структур
        resume = 0;
        if enumerate(buf.as_mut_ptr() as *mut u8, (buf.len() * 8) as u32, &mut need, &mut cnt, &mut resume) != 0 {
            let arr = buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW;
            for i in 0..cnt as usize {
                let e = &*arr.add(i);
                out.push(Svc {
                    name: from_wide(e.lpServiceName),
                    display: from_wide(e.lpDisplayName),
                    pid: e.ServiceStatusProcess.dwProcessId,
                    running: e.ServiceStatusProcess.dwCurrentState == SERVICE_RUNNING,
                });
            }
        }
        CloseServiceHandle(scm);
    }
    out
}

/// Запуск/остановка службы. Err — код ошибки Win32 (5 = нет прав).
pub fn service_ctl(name: &str, start: bool) -> Result<(), u32> {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return Err(GetLastError());
        }
        let n = wide(name);
        let svc = OpenServiceW(scm, n.as_ptr(), if start { SERVICE_START } else { SERVICE_STOP });
        let res = if svc.is_null() {
            Err(GetLastError())
        } else {
            let ok = if start {
                StartServiceW(svc, 0, null_mut())
            } else {
                let mut st: SERVICE_STATUS = std::mem::zeroed();
                ControlService(svc, SERVICE_CONTROL_STOP, &mut st)
            };
            let r = if ok != 0 { Ok(()) } else { Err(GetLastError()) };
            CloseServiceHandle(svc);
            r
        };
        CloseServiceHandle(scm);
        res
    }
}

// ---------- управление процессом ----------
fn with_proc<T>(pid: u32, access: u32, f: impl FnOnce(HANDLE) -> T) -> Option<T> {
    unsafe {
        let h = OpenProcess(access, 0, pid);
        if h.is_null() {
            return None;
        }
        let r = f(h);
        CloseHandle(h);
        Some(r)
    }
}

fn creation_ticks_from_handle(h: HANDLE) -> Option<u64> {
    use winapi::shared::minwindef::FILETIME;
    use winapi::um::processthreadsapi::GetProcessTimes;
    unsafe {
        let (mut cr, mut ex, mut kt, mut ut): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        if GetProcessTimes(h, &mut cr, &mut ex, &mut kt, &mut ut) == 0 {
            return None;
        }
        Some(((cr.dwHighDateTime as u64) << 32) | (cr.dwLowDateTime as u64))
    }
}

pub fn process_creation_ticks(pid: u32) -> Option<u64> {
    with_proc(pid, PROCESS_QUERY_LIMITED_INFORMATION, creation_ticks_from_handle).flatten()
}

fn with_verified_proc<T>(pid: u32, expected_birth: Option<u64>, access: u32, f: impl FnOnce(HANDLE) -> T) -> Option<T> {
    with_proc(pid, access | PROCESS_QUERY_LIMITED_INFORMATION, |h| {
        if let Some(exp) = expected_birth
            && exp != 0
            && creation_ticks_from_handle(h) != Some(exp)
        {
            return None;
        }
        Some(f(h))
    })
    .flatten()
}

pub static PRIORITIES: std::sync::LazyLock<[(&'static str, u32); 5]> = std::sync::LazyLock::new(|| [
    (t!("Низкий", "Low", ja: "低", pt: "Baixa", zh: "低", es: "Baja", de: "Niedrig", fr: "Faible", tr: "Düşük", tw: "低"), IDLE_PRIORITY_CLASS),
    (t!("Ниже среднего", "Below normal", ja: "通常以下", pt: "Abaixo do normal", zh: "低于正常", es: "Por debajo de lo normal", de: "Niedriger als normal", fr: "Inférieure à la normale", tr: "Normalin altında", tw: "低於標準"), BELOW_NORMAL_PRIORITY_CLASS),
    (t!("Обычный", "Normal", ja: "通常", pt: "Normal", zh: "正常", tw: "標準", ko: "기본"), NORMAL_PRIORITY_CLASS),
    (t!("Выше среднего", "Above normal", ja: "通常以上", pt: "Acima do normal", zh: "高于正常", es: "Por encima de lo normal", de: "Höher als normal", fr: "Supérieure à la normale", tr: "Normalin üstünde", tw: "高於標準"), ABOVE_NORMAL_PRIORITY_CLASS),
    (t!("Высокий", "High", ja: "高", pt: "Alta", zh: "高", es: "Alta", de: "Hoch", fr: "Élevée", tr: "Yüksek", tw: "高"), HIGH_PRIORITY_CLASS),
]);

pub fn set_priority_verified(pid: u32, birth: Option<u64>, class: u32) -> bool {
    with_verified_proc(pid, birth, PROCESS_SET_INFORMATION, |h| unsafe { SetPriorityClass(h, class) != 0 }).unwrap_or(false)
}

pub fn priority_name(pid: u32) -> String {
    let c = with_proc(pid, PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe { GetPriorityClass(h) }).unwrap_or(0);
    PRIORITIES.iter().find(|p| p.1 == c).map_or("—".into(), |p| p.0.into())
}

/// `half = true` — только первая половина логических ядер, иначе все.
pub fn set_affinity_verified(pid: u32, birth: Option<u64>, half: bool) -> bool {
    with_verified_proc(pid, birth, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe {
        let (mut pm, mut sm) = (0usize, 0usize);
        if GetProcessAffinityMask(h, &mut pm, &mut sm) == 0 {
            return false;
        }
        let cores = sm.count_ones();
        let mask = if half && cores > 1 { first_n_bits(sm, cores / 2) } else { sm };
        SetProcessAffinityMask64(h, mask) != 0
    })
    .unwrap_or(false)
}

/// Первые n установленных бит маски.
fn first_n_bits(mask: usize, n: u32) -> usize {
    let (mut out, mut left) = (0usize, n);
    for b in 0..usize::BITS {
        if left == 0 {
            break;
        }
        if mask >> b & 1 == 1 {
            out |= 1 << b;
            left -= 1;
        }
    }
    out
}

#[link(name = "kernel32")]
unsafe extern "system" {
    // winapi 0.3 declares the mask as a 32-bit DWORD; the real parameter is a pointer-sized DWORD_PTR
    #[link_name = "SetProcessAffinityMask"]
    fn SetProcessAffinityMask64(h: HANDLE, mask: usize) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn IsUserAnAdmin() -> i32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSuspendProcess(h: HANDLE) -> i32;
    fn NtResumeProcess(h: HANDLE) -> i32;
}

pub fn suspend_verified(pid: u32, birth: Option<u64>, on: bool) -> bool {
    with_verified_proc(pid, birth, 0x0800 /*PROCESS_SUSPEND_RESUME*/, |h| unsafe {
        (if on { NtSuspendProcess(h) } else { NtResumeProcess(h) }) >= 0
    })
    .unwrap_or(false)
}

// ---------- администратор ----------
pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Запускает запланированную задачу `rtaskmgr` (её регистрирует установщик, уровень "Highest"): та же программа
/// с правами администратора и без окна UAC. false — задачи нет или она не запустилась.
pub fn run_elevated_task() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(winrust_common::sys_exe("schtasks")).args(["/run", "/tn", "rtaskmgr"]).creation_flags(0x0800_0000).status().is_ok_and(|s| s.success())
}

/// Запускает себя заново с запросом UAC и аргументами `args`. true — пользователь согласился.
pub fn relaunch_as_admin(args: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let (verb, path, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(args));
    unsafe { winapi::um::shellapi::ShellExecuteW(null_mut(), verb.as_ptr(), path.as_ptr(), params.as_ptr(), std::ptr::null(), 1) as usize > 32 }
}

// ---------- системный диспетчер задач ----------

/// Запуск через IFEO: Windows передаёт первым аргументом путь к taskmgr.exe, дальше — его собственные аргументы
/// (например `/0 /startup` из «Параметров»). Возвращает эти аргументы; None — нас запустили напрямую.
pub fn taskmgr_args(args: &[String]) -> Option<String> {
    let first = args.first()?;
    first.to_lowercase().trim_matches('"').ends_with("taskmgr.exe").then(|| args[1..].join(" "))
}

/// Создаёт процесс под отладкой и сразу отпускает: такой запуск проходит мимо IFEO "Debugger".
/// Возвращает (дескриптор процесса, код ошибки CreateProcess).
fn spawn_past_ifeo(exe: &str, cmdline: &str) -> Result<HANDLE, u32> {
    use winapi::um::{debugapi::DebugActiveProcessStop, processthreadsapi::*, winbase::{DEBUG_ONLY_THIS_PROCESS, DebugSetProcessKillOnExit}};
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut cmd = wide(cmdline);
        let ok = CreateProcessW(wide(exe).as_ptr(), cmd.as_mut_ptr(), null_mut(), null_mut(), 0, DEBUG_ONLY_THIS_PROCESS, null_mut(), null_mut(), &mut si, &mut pi);
        if ok == 0 {
            return Err(GetLastError());
        }
        DebugSetProcessKillOnExit(0); // our exit must not take it down
        DebugActiveProcessStop(pi.dwProcessId);
        CloseHandle(pi.hThread);
        Ok(pi.hProcess)
    }
}

/// Открывает настоящий диспетчер задач Windows (обходя наш собственный IFEO-перехват, иначе снова запустились бы мы).
/// Без прав администратора Taskmgr.exe не стартует (ERROR_ELEVATION_REQUIRED): тогда просим UAC для себя
/// с `--real-taskmgr` и делаем это уже оттуда; `elevate` = false не даёт этому зациклиться.
pub fn start_real_taskmgr(args: &str, elevate: bool) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let exe = format!(r"{root}\System32\Taskmgr.exe");
    match spawn_past_ifeo(&exe, &format!("\"{exe}\" {args}")) {
        Ok(h) => {
            unsafe { CloseHandle(h) };
            true
        }
        Err(740) if elevate => relaunch_as_admin(&format!("--real-taskmgr {args}")),
        Err(_) => false,
    }
}

/// Включена ли тёмная тема приложений в Windows.
pub fn system_dark() -> bool {
    let (key, val) = (wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), wide("AppsUseLightTheme"));
    let (mut data, mut size) = (1u32, 4u32);
    let rc = unsafe {
        winapi::um::winreg::RegGetValueW(
            winapi::um::winreg::HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            0x10, // RRF_RT_REG_DWORD
            null_mut(),
            &mut data as *mut u32 as *mut _,
            &mut size,
        )
    };
    rc == 0 && data == 0
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(h: winapi::shared::windef::HWND, attr: u32, v: *const std::ffi::c_void, size: u32) -> i32;
}


/// Тёмная/светлая рамка и заголовок окна.
pub fn set_titlebar(h: winapi::shared::windef::HWND, th: crate::ui::Theme) {
    // Windows 10 keeps the dark/light fallback when the Windows 11 colour attributes are unsupported.
    for (attr, value) in [
        (20, th.dark as u32), // DWMWA_USE_IMMERSIVE_DARK_MODE
        (35, th.bg.c()),      // DWMWA_CAPTION_COLOR
        (36, th.text.c()),    // DWMWA_TEXT_COLOR
    ] {
        unsafe { DwmSetWindowAttribute(h, attr, std::ptr::from_ref(&value).cast(), 4) };
    }
}

/// Заголовки видимых окон верхнего уровня по PID (без окон-владельцев и без пустых заголовков).
pub fn window_titles() -> HashMap<u32, String> {
    use winapi::shared::{minwindef::{BOOL, LPARAM}, windef::HWND};
    use winapi::um::winuser::{EnumWindows, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER};
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let map = &mut *(l as *mut HashMap<u32, String>);
            if IsWindowVisible(h) == 0 || !GetWindow(h, GW_OWNER).is_null() {
                return 1;
            }
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), 256);
            if n > 0 {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, &mut pid);
                map.entry(pid).or_insert_with(|| String::from_utf16_lossy(&buf[..n as usize]));
            }
        }
        1
    }
    let mut map: HashMap<u32, String> = HashMap::new();
    unsafe { EnumWindows(Some(cb), &mut map as *mut _ as LPARAM) };
    map
}

/// Режим эффективности: низкий приоритет + энергосбережение (EcoQoS). `on = false` возвращает обычный режим.
pub fn set_efficiency_verified(pid: u32, birth: Option<u64>, on: bool) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetProcessInformation(h: HANDLE, class: i32, info: *const std::ffi::c_void, size: u32) -> i32;
    }
    #[repr(C)]
    struct Throttle {
        version: u32,
        control: u32,
        state: u32,
    }
    // приоритет до включения режима: его и возвращаем
    static BEFORE: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());
    with_verified_proc(pid, birth, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe {
        // control = 0 при выключении: троттлинг снова решает Windows (control = 1, state = 0 запретил бы его)
        let t = Throttle { version: 1, control: on as u32 /*EXECUTION_SPEED*/, state: on as u32 };
        let a = SetProcessInformation(h, 4 /*ProcessPowerThrottling*/, &t as *const _ as *const _, std::mem::size_of::<Throttle>() as u32) != 0;
        let mut before = BEFORE.lock().unwrap();
        let found = before.iter().position(|b| b.0 == pid);
        let old = found.map(|i| before.swap_remove(i).1);
        let class = if on {
            let now = old.unwrap_or_else(|| GetPriorityClass(h));
            before.push((pid, now));
            IDLE_PRIORITY_CLASS
        } else {
            old.filter(|&c| c != 0).unwrap_or(NORMAL_PRIORITY_CLASS)
        };
        let b = SetPriorityClass(h, class) != 0;
        a || b
    })
    .unwrap_or(false)
}

/// Локальное время: (год, месяц, день, час, минута, секунда).
pub fn local_time() -> (u16, u16, u16, u16, u16, u16) {
    unsafe {
        let mut t: winapi::um::minwinbase::SYSTEMTIME = std::mem::zeroed();
        winapi::um::sysinfoapi::GetLocalTime(&mut t);
        (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taskmgr_args_from_ifeo() {
        let a = |v: &[&str]| taskmgr_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["C:\\WINDOWS\\system32\\taskmgr.exe", "/0", "/startup"]).as_deref(), Some("/0 /startup"));
        assert_eq!(a(&["\"C:\\Windows\\System32\\Taskmgr.exe\""]).as_deref(), Some(""));
        assert_eq!(a(&["--tray"]), None);
        assert_eq!(a(&[]), None);
    }

    #[test]
    fn run_task_starts_a_command_and_rejects_empty() {
        // «Запустить новую задачу»: пустая строка — ничего, обычная команда — создаётся
        assert!(!run_task("   "));
        let cmd = std::env::var("ComSpec").unwrap();
        assert!(run_task(&format!("\"{cmd}\" /c exit 3")));
    }

    #[test]
    fn debug_spawn_is_released_and_runs_to_its_end() {
        use winapi::um::{processthreadsapi::GetExitCodeProcess, synchapi::WaitForSingleObject};
        let cmd = std::env::var("ComSpec").unwrap();
        let h = spawn_past_ifeo(&cmd, &format!("\"{cmd}\" /c exit 7")).expect("spawn");
        let mut code = 0u32;
        unsafe {
            assert_eq!(WaitForSingleObject(h, 10_000), 0, "a process we did not let go would hang here");
            GetExitCodeProcess(h, &mut code);
            CloseHandle(h);
        }
        assert_eq!(code, 7);
    }
    #[test]
    fn first_bits() {
        assert_eq!(first_n_bits(0b1111_0000, 2), 0b0011_0000);
        assert_eq!(first_n_bits(0b1111, 4), 0b1111);
        assert_eq!(first_n_bits(usize::MAX, 40), (1usize << 40) - 1); // ядра за пределами 32-го бита
    }

    #[test]
    fn verified_proc_checks_creation_ticks() {
        let pid = std::process::id();
        let birth = process_creation_ticks(pid).expect("own creation ticks");
        assert!(birth > 0);
        assert_eq!(with_verified_proc(pid, Some(birth), PROCESS_QUERY_LIMITED_INFORMATION, |_| true), Some(true));
        assert_eq!(with_verified_proc(pid, Some(birth + 1), PROCESS_QUERY_LIMITED_INFORMATION, |_| true), None);
    }
}

/// Учётная запись, от имени которой запущен процесс: «Пользователь» или «ДОМЕН\Пользователь» для чужих.
/// Для защищённых системных процессов токен недоступен — возвращает None (вызывающий считает их системными).
pub fn process_user(pid: u32) -> Option<String> {
    use winapi::um::{processthreadsapi::OpenProcessToken, securitybaseapi::GetTokenInformation, winbase::LookupAccountSidW, winnt::{TOKEN_QUERY, TOKEN_USER}};
    with_proc(pid, PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe {
        let mut tok: HANDLE = null_mut();
        if OpenProcessToken(h, TOKEN_QUERY, &mut tok) == 0 {
            return None;
        }
        let mut buf = [0u64; 64]; // u64: TOKEN_USER holds pointers, a byte array is not aligned for it
        let mut need = 0u32;
        let ok = GetTokenInformation(tok, 1 /*TokenUser*/, buf.as_mut_ptr() as *mut _, size_of_val(&buf) as u32, &mut need) != 0;
        CloseHandle(tok);
        if !ok {
            return None;
        }
        let sid = (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid;
        let (mut nl, mut dl, mut ty) = (256u32, 256u32, 0u32);
        let (mut name, mut dom) = ([0u16; 256], [0u16; 256]);
        if LookupAccountSidW(null_mut(), sid, name.as_mut_ptr(), &mut nl, dom.as_mut_ptr(), &mut dl, &mut ty) == 0 {
            return None;
        }
        let (n, dm) = (String::from_utf16_lossy(&name[..nl as usize]), String::from_utf16_lossy(&dom[..dl as usize]));
        let local = std::env::var("COMPUTERNAME").unwrap_or_default();
        Some(if dm.is_empty() || dm.eq_ignore_ascii_case(&local) || dm.eq_ignore_ascii_case("NT AUTHORITY") { n } else { format!("{dm}\\{n}") })
    })
    .flatten()
}

// ---------- диагностика ----------

/// Сумма по всем ядрам: (время ЦП всего, DPC, прерывания), в 100-нс единицах.
pub type CpuTimes = (i64, i64, i64);

/// Счётчики одного логического процессора, в 100-нс единицах, как их отдаёт ядро.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Spi {
    pub idle: i64,
    pub kernel: i64, // включает idle
    pub user: i64,
    pub dpc: i64,
    pub interrupt: i64,
    pub count: u32,
}

/// Счётчики по каждому логическому процессору (их порядок — порядок номеров ЦП), в `buf`, который переиспользуется
/// между тактами; false — ядро не ответило.
///
/// Класс 8 (SystemProcessorPerformanceInformation) отдаёт только группу процессоров вызывающего потока, то есть не больше
/// 64 логических процессоров: на машинах с несколькими группами плитки и общая загрузка видят только её. Для всех групп
/// нужен SystemProcessorPerformanceInformationEx (класс 100) по каждой группе.
pub fn cpu_times_each(buf: &mut Vec<Spi>) -> bool {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: u32, info: *mut std::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }
    const GROUP_MAX: usize = 64; // больше одна группа не вмещает
    buf.clear();
    buf.resize(GROUP_MAX, Spi::default());
    let mut ret = 0u32;
    let st = unsafe { NtQuerySystemInformation(8 /*SystemProcessorPerformanceInformation*/, buf.as_mut_ptr() as *mut _, (buf.len() * size_of::<Spi>()) as u32, &mut ret) };
    if st < 0 {
        return false;
    }
    buf.truncate(ret as usize / size_of::<Spi>());
    true
}

/// Счётчики всех процессоров, сложенные в один: так же считается загрузка системы целиком.
pub fn fold_cpu_times(v: &[Spi]) -> Spi {
    v.iter().fold(Spi::default(), |mut a, c| {
        (a.idle, a.kernel, a.user, a.dpc, a.interrupt) = (a.idle + c.idle, a.kernel + c.kernel, a.user + c.user, a.dpc + c.dpc, a.interrupt + c.interrupt);
        a
    })
}

pub fn totals(s: &Spi) -> CpuTimes {
    (s.kernel + s.user, s.dpc, s.interrupt)
}

#[cfg(test)]
pub fn cpu_times() -> Option<CpuTimes> {
    let mut buf = vec![];
    cpu_times_each(&mut buf).then(|| totals(&fold_cpu_times(&buf)))
}

/// Загрузка одного ядра между двумя замерами: (всего %, из них в режиме ядра %).
/// `kernel` счётчика включает простой, поэтому занятость — это (kernel + user) − idle, а «время ядра» — kernel − idle.
pub fn core_load(a: &Spi, b: &Spi) -> (f32, f32) {
    let span = (b.kernel + b.user - a.kernel - a.user) as f64;
    if span <= 0.0 {
        return (0.0, 0.0);
    }
    let idle = (b.idle - a.idle) as f64;
    let busy = (span - idle).clamp(0.0, span);
    let krnl = ((b.kernel - a.kernel) as f64 - idle).clamp(0.0, busy);
    ((busy / span * 100.0) as f32, (krnl / span * 100.0) as f32)
}

/// (DPC %, прерывания %) между двумя замерами.
pub fn dpc_share(a: CpuTimes, b: CpuTimes) -> (f32, f32) {
    let total = (b.0 - a.0) as f64;
    if total <= 0.0 {
        return (0.0, 0.0);
    }
    (((b.1 - a.1) as f64 / total * 100.0) as f32, ((b.2 - a.2) as f64 / total * 100.0) as f32)
}

/// Видимые окна верхнего уровня, которые Windows считает зависшими (не обрабатывают сообщения 5 с).
pub fn hung_windows() -> Vec<(u32, String)> {
    use winapi::shared::{minwindef::{BOOL, LPARAM}, windef::HWND};
    use winapi::um::winuser::{EnumWindows, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible, GW_OWNER};
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let v = &mut *(l as *mut Vec<(u32, String)>);
            if IsWindowVisible(h) != 0 && GetWindow(h, GW_OWNER).is_null() && IsHungAppWindow(h) != 0 {
                let mut buf = [0u16; 256];
                let n = GetWindowTextW(h, buf.as_mut_ptr(), 256).max(0) as usize;
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, &mut pid);
                if n > 0 && !v.iter().any(|x| x.0 == pid) {
                    v.push((pid, String::from_utf16_lossy(&buf[..n])));
                }
            }
        }
        1
    }
    let mut v: Vec<(u32, String)> = vec![];
    unsafe { EnumWindows(Some(cb), &mut v as *mut _ as LPARAM) };
    v
}

// ---------- запуск задачи из «Запустить новую задачу» ----------

/// Диалог выбора файла (тот же, что у кнопки «Обзор…» в «Выполнить»). None — отменили.
pub fn pick_file(owner: HWND, initial: &str) -> Option<String> {
    let spec = format!("{}|*.exe;*.bat;*.cmd;*.com;*.lnk|{}|*.*|",
        t!("Программы", "Programs", ja: "プログラム", pt: "Programas", zh: "程序", tw: "程式"),
        t!("Все файлы", "All files", ja: "すべてのファイル", pt: "Todos os arquivos", zh: "所有文件", tw: "所有檔案"));
    if !initial.trim().is_empty() { return native_pick_file(owner, initial, &spec); }
    winrust_picker::choose(owner as _, &spec, || native_pick_file(owner, initial, &spec).map(Into::into))
        .map(|p| p.to_string_lossy().into_owned())
}

fn native_pick_file(owner: HWND, initial: &str, spec: &str) -> Option<String> {
    use winapi::um::commdlg::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let mut buf = [0u16; 1024];
    let start: Vec<u16> = initial.trim().trim_matches('"').encode_utf16().take(1023).collect();
    buf[..start.len()].copy_from_slice(&start);
    let filter = wide(&spec.replace('|', "\0"));
    let title = wide(t!("Обзор", "Browse", ja: "参照", pt: "Procurar", zh: "浏览", tw: "瀏覽"));
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// Запускает команду так, как её ввели: сначала целой командной строкой (аргументы сохраняются),
/// при неудаче — через ShellExecute (URL, документы, ассоциации, переменные окружения).
/// Окно «Выполнить» самого проводника здесь не используется: оно живёт в отдельном COM-процессе
/// explorer.exe, который после закрытия диалога висит ещё десятки секунд (своё время жизни COM-сервера).
pub fn run_task(cmd: &str) -> bool {
    use winapi::um::processthreadsapi::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW};
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return false;
    }
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut line = wide(cmd);
        let ok = CreateProcessW(std::ptr::null(), line.as_mut_ptr(), null_mut(), null_mut(), 0, 0, null_mut(), null_mut(), &mut si, &mut pi) != 0;
        if ok {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            return true;
        }
        let (op, file) = (wide("open"), wide(cmd));
        winapi::um::shellapi::ShellExecuteW(null_mut(), op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1) as usize > 32
    }
}

// ---------- запуск с обычными правами ----------
/// Запускает `cmdline` с токеном процесса-донора из нашего сеанса (sihost.exe: есть всегда и работает без повышения).
/// Иначе программа, закрытая профилем и запущенная обратно отсюда, унаследовала бы права администратора.
pub fn run_unelevated(donors: &[u32], cmdline: &str) -> bool {
    use winapi::um::{
        processthreadsapi::{OpenProcessToken, PROCESS_INFORMATION, ProcessIdToSessionId, STARTUPINFOW},
        securitybaseapi::DuplicateTokenEx,
        winnt::{SecurityImpersonation, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary, MAXIMUM_ALLOWED},
    };
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn CreateProcessWithTokenW(tok: HANDLE, logon: u32, app: *const u16, cmd: *mut u16, flags: u32, env: *mut std::ffi::c_void, dir: *const u16, si: *mut STARTUPINFOW, pi: *mut PROCESS_INFORMATION) -> i32;
    }
    let mut mine = 0u32;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut mine) };
    for &pid in donors {
        let mut s = u32::MAX;
        if unsafe { ProcessIdToSessionId(pid, &mut s) } == 0 || s != mine {
            continue;
        }
        let ok = with_proc(pid, PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe {
            let mut tok: HANDLE = null_mut();
            if OpenProcessToken(h, TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &mut tok) == 0 {
                return false;
            }
            let mut prim: HANDLE = null_mut();
            let dup = DuplicateTokenEx(tok, MAXIMUM_ALLOWED, null_mut(), SecurityImpersonation, TokenPrimary, &mut prim) != 0;
            CloseHandle(tok);
            if !dup {
                return false;
            }
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut cmd = wide(cmdline);
            let r = CreateProcessWithTokenW(prim, 0, std::ptr::null(), cmd.as_mut_ptr(), 0x0400 /*CREATE_UNICODE_ENVIRONMENT*/, null_mut(), std::ptr::null(), &mut si, &mut pi) != 0;
            if r {
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
            }
            CloseHandle(prim);
            r
        });
        if ok == Some(true) {
            return true;
        }
    }
    false
}

/// Освобождает неиспользуемые страницы рабочего набора процесса (EmptyWorkingSet).
pub fn trim_working_set_verified(pid: u32, birth: Option<u64>) -> bool {
    use winapi::um::{
        psapi::EmptyWorkingSet,
        winnt::{PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA},
    };
    with_verified_proc(pid, birth, PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe { EmptyWorkingSet(h) != 0 }).unwrap_or(false)
}

fn port_from_be(raw: u32) -> u16 {
    u16::from_be((raw & 0xFFFF) as u16)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnProto {
    Tcp4,
    Tcp6,
    Udp4,
    Udp6,
}

impl ConnProto {
    pub fn label(self) -> &'static str {
        match self {
            ConnProto::Tcp4 => "TCP",
            ConnProto::Tcp6 => "TCP6",
            ConnProto::Udp4 => "UDP",
            ConnProto::Udp6 => "UDP6",
        }
    }

    pub fn is_tcp(self) -> bool {
        matches!(self, ConnProto::Tcp4 | ConnProto::Tcp6)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conn {
    pub proto: ConnProto,
    pub local_addr: std::net::IpAddr,
    pub local_port: u16,
    pub remote_addr: Option<std::net::IpAddr>,
    pub remote_port: u16,
    pub state: u32,
    pub pid: u32,
    pub local_raw_v4: u32,
    pub remote_raw_v4: u32,
    pub local_port_be: u32,
    pub remote_port_be: u32,
}

pub fn tcp_state_name(state: u32) -> &'static str {
    match state {
        0 => "",
        1 => "CLOSED",
        2 => "LISTEN",
        3 => "SYN_SENT",
        4 => "SYN_RCVD",
        5 => "ESTABLISHED",
        6 => "FIN_WAIT1",
        7 => "FIN_WAIT2",
        8 => "CLOSE_WAIT",
        9 => "CLOSING",
        10 => "LAST_ACK",
        11 => "TIME_WAIT",
        12 => "DELETE_TCB",
        _ => "UNKNOWN",
    }
}

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

#[repr(C)]
struct Tcp4Row { state: u32, laddr: u32, lport: u32, raddr: u32, rport: u32, pid: u32 }
#[repr(C)]
struct Tcp6Row { laddr: [u8; 16], lscope: u32, lport: u32, raddr: [u8; 16], rscope: u32, rport: u32, state: u32, pid: u32 }
#[repr(C)]
struct Udp4Row { laddr: u32, lport: u32, pid: u32 }
#[repr(C)]
struct Udp6Row { laddr: [u8; 16], lscope: u32, lport: u32, pid: u32 }

#[repr(C)]
struct MibTcpRow {
    state: u32,
    local_addr: u32,
    local_port: u32,
    remote_addr: u32,
    remote_port: u32,
}

#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn GetExtendedTcpTable(buf: *mut u8, size: *mut u32, order: i32, af: u32, class: u32, reserved: u32) -> u32;
    fn GetExtendedUdpTable(buf: *mut u8, size: *mut u32, order: i32, af: u32, class: u32, reserved: u32) -> u32;
    fn SetTcpEntry(row: *const MibTcpRow) -> u32;
}

fn fetch_iphlp_table<F: Fn(*mut u8, *mut u32) -> u32>(f: F) -> Option<Vec<u8>> {
    let mut size = 0u32;
    if f(std::ptr::null_mut(), &mut size) != ERROR_INSUFFICIENT_BUFFER || size < 4 {
        return None;
    }
    let mut buf = vec![0u8; size as usize + 64];
    size = buf.len() as u32;
    if f(buf.as_mut_ptr(), &mut size) == 0 {
        buf.truncate(size as usize);
        Some(buf)
    } else {
        None
    }
}

fn iter_iphlp_rows<T>(buf: &[u8], mut cb: impl FnMut(T)) {
    if buf.len() < 4 {
        return;
    }
    let count = u32::from_ne_bytes(buf[..4].try_into().unwrap()) as usize;
    let row_sz = size_of::<T>();
    let avail = (buf.len() - 4) / row_sz;
    let n = count.min(avail);
    for i in 0..n {
        let row = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(4 + i * row_sz) as *const T) };
        cb(row);
    }
}

/// Все текущие TCP/UDP-подключения и слушающие сокеты (IPv4 + IPv6) с PID владельца.
pub fn connections() -> Vec<Conn> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    const TCP_TABLE_OWNER_PID_ALL: u32 = 5;
    const UDP_TABLE_OWNER_PID: u32 = 1;

    let mut out = Vec::new();
    if let Some(b) = fetch_iphlp_table(|p, s| unsafe { GetExtendedTcpTable(p, s, 0, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0) }) {
        iter_iphlp_rows::<Tcp4Row>(&b, |r| {
            out.push(Conn {
                proto: ConnProto::Tcp4,
                local_addr: IpAddr::V4(Ipv4Addr::from(r.laddr.to_ne_bytes())),
                local_port: port_from_be(r.lport),
                remote_addr: Some(IpAddr::V4(Ipv4Addr::from(r.raddr.to_ne_bytes()))),
                remote_port: port_from_be(r.rport),
                state: r.state,
                pid: r.pid,
                local_raw_v4: r.laddr,
                remote_raw_v4: r.raddr,
                local_port_be: r.lport,
                remote_port_be: r.rport,
            });
        });
    }
    if let Some(b) = fetch_iphlp_table(|p, s| unsafe { GetExtendedTcpTable(p, s, 0, AF_INET6, TCP_TABLE_OWNER_PID_ALL, 0) }) {
        iter_iphlp_rows::<Tcp6Row>(&b, |r| {
            out.push(Conn {
                proto: ConnProto::Tcp6,
                local_addr: IpAddr::V6(Ipv6Addr::from(r.laddr)),
                local_port: port_from_be(r.lport),
                remote_addr: Some(IpAddr::V6(Ipv6Addr::from(r.raddr))),
                remote_port: port_from_be(r.rport),
                state: r.state,
                pid: r.pid,
                local_raw_v4: 0,
                remote_raw_v4: 0,
                local_port_be: r.lport,
                remote_port_be: r.rport,
            });
        });
    }
    if let Some(b) = fetch_iphlp_table(|p, s| unsafe { GetExtendedUdpTable(p, s, 0, AF_INET, UDP_TABLE_OWNER_PID, 0) }) {
        iter_iphlp_rows::<Udp4Row>(&b, |r| {
            out.push(Conn {
                proto: ConnProto::Udp4,
                local_addr: IpAddr::V4(Ipv4Addr::from(r.laddr.to_ne_bytes())),
                local_port: port_from_be(r.lport),
                remote_addr: None,
                remote_port: 0,
                state: 0,
                pid: r.pid,
                local_raw_v4: r.laddr,
                remote_raw_v4: 0,
                local_port_be: r.lport,
                remote_port_be: 0,
            });
        });
    }
    if let Some(b) = fetch_iphlp_table(|p, s| unsafe { GetExtendedUdpTable(p, s, 0, AF_INET6, UDP_TABLE_OWNER_PID, 0) }) {
        iter_iphlp_rows::<Udp6Row>(&b, |r| {
            out.push(Conn {
                proto: ConnProto::Udp6,
                local_addr: IpAddr::V6(Ipv6Addr::from(r.laddr)),
                local_port: port_from_be(r.lport),
                remote_addr: None,
                remote_port: 0,
                state: 0,
                pid: r.pid,
                local_raw_v4: 0,
                remote_raw_v4: 0,
                local_port_be: r.lport,
                remote_port_be: 0,
            });
        });
    }
    out
}

/// Разрывает активное IPv4 TCP-соединение через `SetTcpEntry(MIB_TCP_STATE_DELETE_TCB)`.
pub fn close_tcp4_connection(c: &Conn) -> Result<(), u32> {
    const MIB_TCP_STATE_DELETE_TCB: u32 = 12;
    if c.proto != ConnProto::Tcp4 || c.state == 2 {
        return Err(87); // ERROR_INVALID_PARAMETER
    }
    let row = MibTcpRow {
        state: MIB_TCP_STATE_DELETE_TCB,
        local_addr: c.local_raw_v4,
        local_port: c.local_port_be,
        remote_addr: c.remote_raw_v4,
        remote_port: c.remote_port_be,
    };
    let rc = unsafe { SetTcpEntry(&row) };
    if rc == 0 { Ok(()) } else { Err(rc) }
}

/// Локальные слушающие порты TCP/UDP (IPv4 + IPv6), сгруппированные по PID.
pub fn listening_ports() -> std::collections::HashMap<u32, Vec<u16>> {
    use std::collections::HashMap;
    const TCP_TABLE_OWNER_PID_LISTENER: u32 = 3;
    const UDP_TABLE_OWNER_PID: u32 = 1;

    fn parse_rows<T>(buf: &[u8], out: &mut HashMap<u32, Vec<u16>>, extract: impl Fn(&T) -> (u32, u32)) {
        iter_iphlp_rows::<T>(buf, |row| {
            let (pid, raw_port) = extract(&row);
            let port = port_from_be(raw_port);
            if pid > 0 && port > 0 {
                out.entry(pid).or_default().push(port);
            }
        });
    }

    let mut map: HashMap<u32, Vec<u16>> = HashMap::new();
    if let Some(b) = fetch_iphlp_table(|p, s| unsafe { GetExtendedTcpTable(p, s, 0, AF_INET, TCP_TABLE_OWNER_PID_LISTENER, 0) }) {
        parse_rows::<Tcp4Row>(&b, &mut map, |r| (r.pid, r.lport));
    }
    if let Some(b) = fetch_iphlp_table(|p, s| unsafe { GetExtendedTcpTable(p, s, 0, AF_INET6, TCP_TABLE_OWNER_PID_LISTENER, 0) }) {
        parse_rows::<Tcp6Row>(&b, &mut map, |r| (r.pid, r.lport));
    }
    if let Some(b) = fetch_iphlp_table(|p, s| unsafe { GetExtendedUdpTable(p, s, 0, AF_INET, UDP_TABLE_OWNER_PID, 0) }) {
        parse_rows::<Udp4Row>(&b, &mut map, |r| (r.pid, r.lport));
    }
    if let Some(b) = fetch_iphlp_table(|p, s| unsafe { GetExtendedUdpTable(p, s, 0, AF_INET6, UDP_TABLE_OWNER_PID, 0) }) {
        parse_rows::<Udp6Row>(&b, &mut map, |r| (r.pid, r.lport));
    }
    for v in map.values_mut() {
        v.sort_unstable();
        v.dedup();
    }
    map
}

#[cfg(test)]
mod diag_tests {
    use super::*;

    #[test]
    fn core_load_splits_busy_time_into_kernel_and_user() {
        let z = Spi::default();
        // счётчик kernel включает простой: занято 500 из 1000, из них 200 в режиме ядра
        let b = Spi { idle: 500, kernel: 700, user: 300, ..z };
        assert_eq!(core_load(&z, &b), (50.0, 20.0));
        // ядро простаивало весь интервал
        assert_eq!(core_load(&z, &Spi { idle: 1000, kernel: 1000, user: 0, ..z }), (0.0, 0.0));
        // всё время в режиме ядра
        assert_eq!(core_load(&z, &Spi { idle: 0, kernel: 800, user: 200, ..z }), (100.0, 80.0));
        // два одинаковых замера (счётчики не сдвинулись) не делят на ноль
        assert_eq!(core_load(&b, &b), (0.0, 0.0));
        // время ядра никогда не больше занятости: при рассинхроне счётчиков его обрезает
        let (total, kernel) = core_load(&z, &Spi { idle: 900, kernel: 950, user: 50, ..z });
        assert!(kernel <= total, "kernel {kernel} > total {total}");
    }

    #[test]
    fn dpc_share_and_times() {
        assert_eq!(dpc_share((0, 0, 0), (1000, 20, 10)), (2.0, 1.0));
        assert_eq!(dpc_share((5, 0, 0), (5, 1, 1)), (0.0, 0.0));
        let t = cpu_times().expect("NtQuerySystemInformation(8)");
        assert!(t.0 > 0 && t.1 >= 0 && t.2 >= 0);
        let _ = hung_windows();
    }

    #[test]
    fn listening_ports_finds_bound_tcp_socket_of_current_process() {
        assert_eq!(port_from_be(0x901F), 8080);
        assert_eq!(port_from_be(0x5000), 80);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let ports = listening_ports();
        let mine = ports.get(&std::process::id()).expect("current PID in listening_ports");
        assert!(mine.contains(&port), "expected port {port} in {mine:?}");
    }

    #[test]
    fn connections_detects_listener_and_established_loopback() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind listener");
        let port = listener.local_addr().unwrap().port();
        let client = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let _server = listener.accept().expect("accept");
        let conns = connections();
        let pid = std::process::id();
        assert!(conns.iter().any(|c| c.proto == ConnProto::Tcp4 && c.pid == pid && c.state == 2 && c.local_port == port));
        let client_port = client.local_addr().unwrap().port();
        assert!(conns.iter().any(|c| c.proto == ConnProto::Tcp4 && c.pid == pid && c.state == 5 && c.local_port == client_port && c.remote_port == port));
    }

    #[test]
    fn process_handles_and_threads_matches_current_process() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> HANDLE;
            fn GetProcessHandleCount(h: HANDLE, count: *mut u32) -> i32;
        }
        let mut before = 0u32;
        let mut after = 0u32;
        assert_ne!(unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut before) }, 0);
        let map = process_handles_and_threads();
        assert_ne!(unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut after) }, 0);
        let (handles, threads) = map.get(&std::process::id()).copied().expect("current pid in SystemProcessInformation");
        assert!(threads >= 1 && handles > 0);
        let lo = before.min(after).saturating_sub(64);
        let hi = before.max(after) + 64;
        assert!((lo..=hi).contains(&handles), "handles={handles} before={before} after={after}");
    }
}

/// Читает количество дескрипторов и потоков для всех процессов за один вызов `NtQuerySystemInformation(SystemProcessInformation)`.
pub fn process_handles_and_threads() -> HashMap<u32, (u32, u32)> {
    const _: () = assert!(size_of::<usize>() == 8, "SystemProcessInformation offsets assume x64");
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820; // 0xC0000004
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: u32, info: *mut std::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }

    let mut len: u32 = 512 * 1024;
    let mut buf = Vec::new();
    for _ in 0..8 {
        buf.resize(len as usize, 0);
        let mut ret = 0u32;
        let st = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buf.as_mut_ptr() as *mut _, len, &mut ret) };
        if st >= 0 {
            break;
        }
        if st != STATUS_INFO_LENGTH_MISMATCH {
            return HashMap::new();
        }
        len = ret.max(len.saturating_mul(2)).min(64 * 1024 * 1024);
    }

    let mut out = HashMap::new();
    let mut off = 0usize;
    while off + 0x68 <= buf.len() {
        let next_off = u32::from_ne_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
        let threads = u32::from_ne_bytes(buf[off + 4..off + 8].try_into().unwrap());
        let pid = usize::from_ne_bytes(buf[off + 0x50..off + 0x58].try_into().unwrap()) as u32;
        let handles = u32::from_ne_bytes(buf[off + 0x60..off + 0x64].try_into().unwrap());
        if pid > 0 {
            out.insert(pid, (handles, threads));
        }
        if next_off == 0 || off.checked_add(next_off).is_none_or(|n| n <= off || n >= buf.len()) {
            break;
        }
        off += next_off;
    }
    out
}

/// Завершает процесс (TerminateProcess).
pub fn kill(pid: u32) -> bool {
    kill_verified(pid, None)
}

pub fn kill_verified(pid: u32, birth: Option<u64>) -> bool {
    use winapi::um::{processthreadsapi::TerminateProcess, winnt::PROCESS_TERMINATE};
    with_verified_proc(pid, birth, PROCESS_TERMINATE, |h| unsafe { TerminateProcess(h, 1) != 0 }).unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WinOp {
    BringFront,
    Minimize,
    Maximize,
    Restore,
    ToggleTopmost,
    Close,
}

/// Определяет PID и заголовок корневого окна под точкой экрана `(x, y)`, игнорируя собственный процесс.
pub fn pid_at_screen_point(x: i32, y: i32) -> Option<(u32, String)> {
    use winapi::shared::windef::POINT;
    use winapi::um::winuser::{GA_ROOT, GetAncestor, GetWindowTextW, GetWindowThreadProcessId, WindowFromPoint};
    unsafe {
        let pt = POINT { x, y };
        let h = WindowFromPoint(pt);
        if h.is_null() {
            return None;
        }
        let root = {
            let r = GetAncestor(h, GA_ROOT);
            if r.is_null() { h } else { r }
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(root, &mut pid);
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(root, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..n]);
        Some((pid, title))
    }
}

/// Находит главное видимое окно верхнего уровня процесса `pid`.
pub fn main_window_of_pid(pid: u32) -> Option<HWND> {
    use winapi::shared::minwindef::{BOOL, LPARAM};
    use winapi::um::winuser::{EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible};
    struct Ctx {
        pid: u32,
        primary: HWND,
        fallback: HWND,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let ctx = &mut *(l as *mut Ctx);
            if IsWindowVisible(h) == 0 {
                return 1;
            }
            let mut p = 0u32;
            GetWindowThreadProcessId(h, &mut p);
            if p == ctx.pid {
                if GetWindow(h, GW_OWNER).is_null() {
                    ctx.primary = h;
                    return 0;
                }
                if ctx.fallback.is_null() {
                    ctx.fallback = h;
                }
            }
            1
        }
    }
    let mut ctx = Ctx { pid, primary: null_mut(), fallback: null_mut() };
    unsafe { EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM) };
    let h = if !ctx.primary.is_null() { ctx.primary } else { ctx.fallback };
    (!h.is_null()).then_some(h)
}

/// Выполняет действие над главным окном процесса `pid`.
pub fn control_process_window(pid: u32, op: WinOp) -> bool {
    use winapi::um::winuser::{
        GWL_EXSTYLE, GetWindowLongW, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow, WM_CLOSE, WS_EX_TOPMOST,
    };
    let Some(h) = main_window_of_pid(pid) else {
        return false;
    };
    unsafe {
        match op {
            WinOp::BringFront => {
                ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
                winrust_common::fg::force(h as _);
                true
            }
            WinOp::Minimize => {
                ShowWindow(h, SW_MINIMIZE);
                true
            }
            WinOp::Maximize => {
                ShowWindow(h, SW_MAXIMIZE);
                true
            }
            WinOp::Restore => {
                ShowWindow(h, SW_RESTORE);
                true
            }
            WinOp::ToggleTopmost => {
                let is_top = (GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST) != 0;
                SetWindowPos(
                    h,
                    if is_top { HWND_NOTOPMOST } else { HWND_TOPMOST },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                ) != 0
            }
            WinOp::Close => PostMessageW(h, WM_CLOSE, 0, 0) != 0,
        }
    }
}

static ASYNC_NOTES: std::sync::LazyLock<std::sync::Mutex<Vec<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

pub fn push_async_note(msg: String) {
    if let Ok(mut q) = ASYNC_NOTES.lock() {
        q.push(msg);
    }
}

pub fn take_async_notes() -> Vec<String> {
    ASYNC_NOTES.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

pub static IO_PRIORITIES: std::sync::LazyLock<[(&'static str, u32); 3]> = std::sync::LazyLock::new(|| [
    (t!("Очень низкий", "Very low", zh: "极低", tw: "極低"), 0),
    (t!("Низкий", "Low", ja: "低", pt: "Baixa", zh: "低", es: "Baja", de: "Niedrig", fr: "Faible", tr: "Düşük", tw: "低"), 1),
    (t!("Обычный", "Normal", ja: "通常", pt: "Normal", zh: "正常", tw: "標準", ko: "기본"), 2),
]);

pub fn set_io_priority_verified(pid: u32, birth: Option<u64>, mut prio: u32) -> bool {
    use winapi::um::libloaderapi::{GetModuleHandleW, GetProcAddress};
    const PROCESS_IO_PRIORITY: u32 = 33;
    with_verified_proc(pid, birth, PROCESS_SET_INFORMATION, |h| unsafe {
        let nt = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        if nt.is_null() {
            return false;
        }
        let p = GetProcAddress(nt, c"NtSetInformationProcess".as_ptr());
        if p.is_null() {
            return false;
        }
        type Fn = unsafe extern "system" fn(HANDLE, u32, *mut std::ffi::c_void, u32) -> i32;
        let f: Fn = std::mem::transmute(p);
        f(h, PROCESS_IO_PRIORITY, &mut prio as *mut u32 as *mut std::ffi::c_void, 4) >= 0
    })
    .unwrap_or(false)
}

pub fn open_file_properties(path: &str) -> bool {
    use winapi::um::shellapi::{SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, ShellExecuteExW};
    use winapi::um::winuser::SW_SHOW;
    let verb = wide("properties");
    let file = wide(path);
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_INVOKEIDLIST;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.nShow = SW_SHOW;
        ShellExecuteExW(&mut sei) != 0
    }
}

pub fn write_minidump_verified(pid: u32, birth: Option<u64>, dest: &std::path::Path) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use winapi::um::libloaderapi::GetProcAddress;
    use winapi::um::winnt::{PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};

    let dll = winrust_common::load_system_dll("dbghelp.dll") as winapi::shared::minwindef::HMODULE;
    if dll.is_null() {
        return Err("dbghelp.dll unavailable".into());
    }
    struct FreeGuard(winapi::shared::minwindef::HMODULE);
    impl Drop for FreeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { winapi::um::libloaderapi::FreeLibrary(self.0) };
            }
        }
    }
    let _guard = FreeGuard(dll);
    let sym = unsafe { GetProcAddress(dll, c"MiniDumpWriteDump".as_ptr()) };
    if sym.is_null() {
        return Err("MiniDumpWriteDump unavailable".into());
    }
    type DumpFn = unsafe extern "system" fn(HANDLE, u32, HANDLE, u32, *const std::ffi::c_void, *const std::ffi::c_void, *const std::ffi::c_void) -> i32;
    let write_dump: DumpFn = unsafe { std::mem::transmute(sym) };

    let res = with_verified_proc(pid, birth, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, |ph| {
        let file = std::fs::File::create(dest).map_err(|e| format!("{e}"))?;
        let ok = unsafe { write_dump(ph, pid, file.as_raw_handle() as HANDLE, 0 /* MiniDumpNormal */, std::ptr::null(), std::ptr::null(), std::ptr::null()) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            drop(file);
            let _ = std::fs::remove_file(dest);
            return Err(format!("Win32 {err}"));
        }
        Ok(())
    });
    res.unwrap_or_else(|| Err("OpenProcess / PID guard failed".into()))
}

pub fn start_minidump_async(pid: u32, birth: Option<u64>, proc_name: String) {
    std::thread::spawn(move || {
        let (y, mo, d, h, mi, s) = local_time();
        let safe_name: String = proc_name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
        let dir = std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .map(|p| p.join("Desktop"))
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let dest = dir.join(format!("rtaskmgr-{safe_name}-{pid}-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}.dmp"));
        match write_minidump_verified(pid, birth, &dest) {
            Ok(()) => {
                winrust_common::reveal(&dest.display().to_string());
                push_async_note(tf!("Дамп сохранён: {}", "Dump saved: {}", zh: "转储已保存：{}", tw: "傾印已儲存：{}", dest.display()));
            }
            Err(e) => {
                push_async_note(tf!("Ошибка дампа «{}»: {}", "Dump '{}' failed: {}", zh: "「{}」转储失败：{}", tw: "「{}」傾印失敗：{}", proc_name, e));
            }
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SvcStartType {
    Auto = 2,
    Manual = 3,
    Disabled = 4,
}

impl SvcStartType {
    pub fn label(self) -> &'static str {
        match self {
            SvcStartType::Auto => t!("Автоматически", "Automatic", zh: "自动", tw: "自動"),
            SvcStartType::Manual => t!("Вручную", "Manual", zh: "手动", tw: "手動"),
            SvcStartType::Disabled => t!("Отключена", "Disabled", zh: "禁用", tw: "已停用"),
        }
    }
}

pub fn service_set_start_type(name: &str, st: SvcStartType) -> Result<(), u32> {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return Err(GetLastError());
        }
        let n = wide(name);
        let svc = OpenServiceW(scm, n.as_ptr(), SERVICE_CHANGE_CONFIG);
        let res = if svc.is_null() {
            Err(GetLastError())
        } else {
            let ok = ChangeServiceConfigW(
                svc,
                SERVICE_NO_CHANGE,
                st as u32,
                SERVICE_NO_CHANGE,
                std::ptr::null(),
                std::ptr::null(),
                null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            );
            let r = if ok != 0 { Ok(()) } else { Err(GetLastError()) };
            CloseServiceHandle(svc);
            r
        };
        CloseServiceHandle(scm);
        res
    }
}

pub fn service_binary_path(name: &str) -> Option<String> {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return None;
        }
        let n = wide(name);
        let svc = OpenServiceW(scm, n.as_ptr(), SERVICE_QUERY_CONFIG);
        if svc.is_null() {
            CloseServiceHandle(scm);
            return None;
        }
        let mut need = 0u32;
        QueryServiceConfigW(svc, null_mut(), 0, &mut need);
        let mut raw_exe = None;
        if need > 0 && need <= 32 * 1024 {
            let mut buf = vec![0u64; (need as usize).div_ceil(8)];
            if QueryServiceConfigW(svc, buf.as_mut_ptr() as *mut _, need, &mut need) != 0 {
                let cfg = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
                raw_exe = crate::model::exe_from_command(&from_wide(cfg.lpBinaryPathName));
            }
        }
        CloseServiceHandle(svc);
        CloseServiceHandle(scm);
        raw_exe
    }
}

pub fn start_service_restart_async(name: String) {
    std::thread::spawn(move || {
        unsafe {
            let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
            if scm.is_null() {
                push_async_note(tf!("Служба {name}: ошибка {}", "Service {name}: error {}", zh: "服务 {name}：错误 {}", tw: "服務 {name}：錯誤 {}", GetLastError()));
                return;
            }
            let n = wide(&name);
            let svc = OpenServiceW(scm, n.as_ptr(), SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS);
            if svc.is_null() {
                let err = GetLastError();
                CloseServiceHandle(scm);
                push_async_note(if err == 5 {
                    tf!("Служба {name}: нужны права администратора", "Service {name}: administrator rights needed", zh: "服务 {name}：需要管理员权限", tw: "服務 {name}：需要系統管理員權限")
                } else {
                    tf!("Служба {name}: ошибка Win32 {err}", "Service {name}: Win32 error {err}", zh: "服务 {name}：Win32 错误 {err}", tw: "服務 {name}：Win32 錯誤 {err}")
                });
                return;
            }
            let mut st: SERVICE_STATUS = std::mem::zeroed();
            let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut st);
            for _ in 0..40 {
                if QueryServiceStatus(svc, &mut st) != 0 && st.dwCurrentState == SERVICE_STOPPED {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            let msg = if StartServiceW(svc, 0, null_mut()) != 0 {
                tf!("Служба {name}: перезапущена", "Service {name}: restarted", zh: "服务 {name}：已重启", tw: "服務 {name}：已重新啟動")
            } else {
                tf!("Служба {name}: не удалось запустить (Win32 {})", "Service {name}: start failed (Win32 {})", zh: "服务 {name}：启动失败 (Win32 {})", tw: "服務 {name}：啟動失敗 (Win32 {})", GetLastError())
            };
            CloseServiceHandle(svc);
            CloseServiceHandle(scm);
            push_async_note(msg);
        }
    });
}

#[cfg(test)]
mod ops_tests {
    #[test]
    fn io_priority_very_low_does_not_crash() {
        let pid = std::process::id();
        // Calling on own process for Normal (2) keeps it valid and checks NtSetInformationProcess signature.
        let _ = super::set_io_priority_verified(pid, super::process_creation_ticks(pid), 2);
    }
}
