//! On-demand process inspection: loaded modules (DLLs), threads, and network endpoints.
use std::mem::size_of;
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    System::Diagnostics::ToolHelp::*,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum InspectTab {
    #[default]
    Overview,
    Modules,
    Threads,
    Network,
}

impl InspectTab {
    pub const ALL: [InspectTab; 4] = [InspectTab::Overview, InspectTab::Modules, InspectTab::Threads, InspectTab::Network];

    pub fn label(self) -> &'static str {
        match self {
            InspectTab::Overview => t!("Обзор", "Overview", zh: "概览", tw: "概覽"),
            InspectTab::Modules => t!("Модули", "Modules", zh: "模块", tw: "模組"),
            InspectTab::Threads => t!("Потоки", "Threads", zh: "线程", tw: "執行緒"),
            InspectTab::Network => t!("Сеть", "Network", zh: "网络", tw: "網路"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleEntry {
    pub name: String,
    pub path: String,
    pub size_kb: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadEntry {
    pub tid: u32,
    pub prio: i32,
}

#[derive(Clone, Debug, Default)]
pub struct ProcDeep {
    pub pid: u32,
    pub birth: u64,
    pub modules: Vec<ModuleEntry>,
    pub threads: Vec<ThreadEntry>,
    pub conns: Vec<String>,
}

fn utf16_z(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

pub fn inspect_process(pid: u32, birth: u64) -> ProcDeep {
    let mut modules = Vec::new();
    let mut threads = Vec::new();

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
        if snap != INVALID_HANDLE_VALUE && !snap.is_null() {
            let mut me: MODULEENTRY32W = std::mem::zeroed();
            me.dwSize = size_of::<MODULEENTRY32W>() as u32;
            if Module32FirstW(snap, &mut me) != 0 {
                loop {
                    modules.push(ModuleEntry {
                        name: utf16_z(&me.szModule),
                        path: utf16_z(&me.szExePath),
                        size_kb: (me.modBaseSize / 1024).max(1),
                    });
                    if Module32NextW(snap, &mut me) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }

        let tsnap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if tsnap != INVALID_HANDLE_VALUE && !tsnap.is_null() {
            let mut te: THREADENTRY32 = std::mem::zeroed();
            te.dwSize = size_of::<THREADENTRY32>() as u32;
            if Thread32First(tsnap, &mut te) != 0 {
                loop {
                    if te.th32OwnerProcessID == pid {
                        threads.push(ThreadEntry {
                            tid: te.th32ThreadID,
                            prio: te.tpBasePri,
                        });
                    }
                    if Thread32Next(tsnap, &mut te) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(tsnap);
        }
    }

    let conns = crate::sys::connections()
        .into_iter()
        .filter(|c| c.pid == pid)
        .map(|c| {
            let local = match c.local_addr {
                std::net::IpAddr::V4(v4) => format!("{v4}:{}", c.local_port),
                std::net::IpAddr::V6(v6) => format!("[{v6}]:{}", c.local_port),
            };
            let remote = match c.remote_addr {
                Some(a) if !(c.remote_port == 0 && a.is_unspecified()) => match a {
                    std::net::IpAddr::V4(v4) => format!(" -> {v4}:{}", c.remote_port),
                    std::net::IpAddr::V6(v6) => format!(" -> [{v6}]:{}", c.remote_port),
                },
                _ => String::new(),
            };
            let st = crate::sys::tcp_state_name(c.state);
            if st.is_empty() {
                format!("{} {local}{remote}", c.proto.label())
            } else {
                format!("{} {local}{remote} ({st})", c.proto.label())
            }
        })
        .collect();

    ProcDeep { pid, birth, modules, threads, conns }
}

pub fn format_report(name: &str, pid: u32, pairs: &[(&str, String)], deep: Option<&ProcDeep>) -> String {
    let mut out = format!("{name} (PID {pid})\n");
    for (k, v) in pairs {
        if !v.is_empty() {
            out.push_str(&format!("{k}: {v}\n"));
        }
    }
    if let Some(d) = deep {
        out.push_str(&format!("\nModules ({}):\n", d.modules.len()));
        for m in d.modules.iter().take(60) {
            out.push_str(&format!("  {} ({} KB) {}\n", m.name, m.size_kb, m.path));
        }
        out.push_str(&format!("\nThreads ({}):\n", d.threads.len()));
        for t in d.threads.iter().take(60) {
            out.push_str(&format!("  TID {} (prio {})\n", t.tid, t.prio));
        }
        if !d.conns.is_empty() {
            out.push_str(&format!("\nConnections ({}):\n", d.conns.len()));
            for c in d.conns.iter().take(60) {
                out.push_str(&format!("  {c}\n"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_current_process_finds_modules_and_threads() {
        let deep = inspect_process(std::process::id(), 0);
        assert!(!deep.modules.is_empty(), "current process must have loaded modules");
        assert!(!deep.threads.is_empty(), "current process must have at least one thread");
    }
}
