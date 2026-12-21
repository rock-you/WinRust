# rtaskmgr-win32

The task manager (`Task manager.exe` in the payload). Installed as an IFEO Debugger for `taskmgr.exe`, so every start of Windows'
Task Manager opens this one. Test with `scripts\check.ps1 -p rtaskmgr-win32`. User docs: `README.md`. Most source comments are in Russian.

| File under `src/` | What |
|---|---|
| `main.rs` | entry point, ETW self-check, `--diag-selftest`, and read-only `--snapshot --json [--top N]` |
| `app.rs` | the window: UI state, layout, paging, timers, settings, export |
| `app/input.rs` | `App` input handling, hit-testing, tooltips, mouse and keyboard dispatch (extracted from `app.rs`) |
| `app/actions.rs` | `App` context menus and process/service/startup/boost actions (extracted from `app.rs`) |
| `model.rs` | pages, columns, table rows and how they are built from data |
| `data.rs` | system data: processes, services, startup, history, rules, performance numbers |
| `draw.rs`, `ui.rs` | painting each page (GDI); theme, fonts, drawing primitives |
| `perf.rs`, `gpu.rs`, `hw.rs`, `net.rs` | PDH counters; GPUs through DXGI/D3DKMT; SMBIOS, disk, NVML; per-process network through an ETW session |
| `res.rs` | icons, description and publisher of exes (background thread, cached) |
| `startup.rs` | Run keys and Startup folders, enable/disable through StartupApproved |
| `boost.rs` | the "Boost" page: Game / Work profiles, memory cache, extra shell processes |
| `suspect.rs` | hints about suspicious processes: attention hints, not an antivirus |
| `store.rs` | settings, rules and history as plain text under `%APPDATA%\rtaskmgr` |
| `sys.rs` | thin Win32 wrappers: services, priority, cores, suspend, run as administrator |
| `single.rs`, `typeahead.rs` | one instance only; letter input on a list |

`rs-du.exe` (the disk cleaner, `plugins/rs-du`) is installed next to it and is read by this program as a child process (UTF-8 output over a pipe).
