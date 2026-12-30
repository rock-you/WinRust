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
| `history.rs`, `inspector.rs`, `leaks.rs` | the fork's own: a 5-second system history (the `WRH2` log) with per-process Watch tracking; on-demand process inspection (modules, threads, endpoints, token, open files); leak heuristics from live snapshots |
| `unlock.rs` | the fork's File Locksmith dialog (`rtaskmgr-win32 --unlock <paths...>`) over `winrust_common::locksmith` |

`rs-du.exe` (the disk cleaner, `plugins/rs-du`) is installed next to it and is read by this program as a child process (UTF-8 output over a pipe).

## Upstream's files, not wired into this fork

Upstream (v0.8.9) split the task manager into `app/`, `boost/`, `data/`, `draw/`, `hw/`, `model/`, `perf/`, `startup/`, `sys/` and
`ui/` modules. The fork's task manager is its own (handle viewer, GPU and port pages in its own flat `model.rs`, `data.rs`, `draw.rs`,
`hw.rs`, `sys.rs`), so those files are references only: nothing declares them. Where upstream's split has a file of the same name as a fork's flat file, the merge kept the fork's file and dropped the twin `mod.rs` / `main.rs`: Rust reports E0761 for two candidates, so resolve such a conflict with the fork's file and remove the twin again. Upstream's `gpu/npu.rs` went too:
the fork has its own NPU list (`gpu.rs`: `npus()`).

Not reached from the crate root (26 reached): the 3 files at the top of `src/` (`events.rs`, `restart.rs`, `tray_icon.rs`); `app/` (`clicks`, `columns`, `hscroll`, `keyboard`, `layout`, `lifecycle`, `looks`, `menus`, `mouse`, `navigate`, `row_actions`, `search_edit`); `boost/` (`profiles`, `shell`); `data/` (`assess`, `cpu`, `gather`, `hints`, `pools`, `refresh`, `slow`, `warm`); `draw/` (`graph`, `overlays`, `perf_cpu`, `perf_disk`, `perf_items`, `perf_layout`, `perf_names`, `perf_npu`, `perf_view`, `table`); `hw/` (`cpu`, `disk`, `gpu`, `mem`); `hw/drivepool/` (`mod`, `split`, `win`); `model/` (`build`, `order`, `rows`, `search`); `perf/` (`disk`, `gpu`, `sysinfo`); `startup/` (`apps`, `boot_log`, `sources`, `switch`); `sys/` (`bounds`, `desktops`, `diag`, `launch`, `process`, `usage`); `tray_icon/` (`worker`); `ui/` (`canvas`, `contrast`, `run`).

Upstream changes of the sixth merge (109 commits past v0.9.0, 2026-12-27) wired: GPU filter module (`gpu/filter.rs`), `Adapter::{npu, software}`, `Settings::{hide_gpu, hide_virtual_gpu}`, `ui::{win98_theme, theme_fixed, theme_fixed_note, current_theme}` (#3300), GDI page-switch leak fix (#3377), and Polish/Spanish/Ukrainian strings. Not ported: off-UI-thread `Shell_NotifyIconW` & `append_history_async` worker (`tray_icon/worker.rs`, `store.rs`, #3277), elevated startup entry toggle (`startup/switch.rs`, #3456), and `sys/bounds.rs`.

Upstream changes of the seventh merge (156 commits past c0e43e7e, 2026-12-28) wired: the single-instance claim waits up to 5 s for an explicit UAC restart to finish (`single.rs::claim(restarting)` + the `--restart-admin` flag in `main.rs`). Not ported: the list's horizontal scrollbar (`app/hscroll.rs`, `Hit::HBar`), DrivePool split-view details (`hw/drivepool/split.rs`), memory devices when SMBIOS underreports slots (`data/pools.rs`, #4006), Ctrl+Backspace word delete in Search (`app/search_edit.rs`, #4031), and per-drive disk queues (`perf/disk.rs`).
Upstream changes of the eighth merge (181 commits past b407cb12, 2026-12-29) not ported: ACPI NPU enumeration without a PCI address for Snapdragon devices (`gpu/npu.rs` + `draw/perf_npu.rs`, #4412), the phantom GPU adapter dropped by its sentinel PCI address (#4280), and upstream's `res.rs` cache grown to per-field reads (`icon`/`description`/`company` through `lookup`, used by its unwired draw code and its own test). The fork's flat `res.rs` and `gpu.rs` kept; upstream's updates to the unwired reference files merged in place.

Upstream changes of the ninth merge (82 commits past 916b144b, 2026-12-30) wired: disk temperatures on the Performance page (#4432: `common::storage::temperature`, `data/slow.rs`, `draw/perf_disk.rs`), a Game or Work profile that can always be switched off (#4458), the settings file written atomically with the user's rights (`common::user_fs::write_atomic`). `app/actions.rs` stays the fork's.

Upstream changes of the tenth merge (27 commits past 42b5caf5, 2026-12-30) wired: a hidden window asks for neither the GPU's nor the disks' temperatures (#4633, `page_temps` in `app/keyboard.rs`).

The hardening batch of 2026-12-29 ported the startup-half of #1790 in the fork's own shape: `warm.rs` (a fork file, not upstream's `data/warm.rs`) enumerates adapters, NPU, PDH counters and static system info on a thread started before the window is built, and `Data::new_warm` / `Data::refresh` pick the result up (`perf::Perf` gained a hand-off-only `unsafe impl Send`); the Startup page's list is read on a thread too (`Data::load_startup`, result on the next tick). The GPU Engine RunningTime query is resident (`gpu.rs::RUNNING_Q`, the topbar's wildcard pattern — the old per-tick enumeration and per-instance counter adds were the "PDH per tick costs a few ms" of `data.rs`), and `perf.rs::sample` reads the shared Utilization array once for both the per-process and per-adapter passes. The full gather-on-worker-thread refactor (`data/{gather,refresh,cpu,slow}` + `events.rs` + `tray_icon/worker.rs`) stays unwired on purpose: those files were written against upstream's newer `Data` schema (storage topology, `disk_meta`, `pools`, `Sources` inside `Data`), which this fork never adopted — and the fork's `data.rs` carries its own GPU-engine per-process tables (`gpu_pct`/`gpu_engines`/`gpu_prev`) that upstream's `refresh::apply` would drop, while upstream's `events.rs` duplicates the fork's own raw-handler arms (UIA, touch, hotkeys, single instance). Wiring them means migrating the data model forward *and* re-adding the fork's deltas; it is a merge project of its own, not a `mod` declaration. `main.rs` also nets every nwg event handler through `netted()` (`proc`-style panic nets, as in the other programs): a panic in the paint, the tick or a menu must not unwind through nwg's `extern "system"` callbacks and end the process.

Upstream changes not ported: NPU adapters on the Performance page (#2171), "Restart" for Windows Explorer (#2086, `restart.rs`),
startup entries written with `%ProgramFiles%` (#2039) and every action of a startup task shown, the scheduled tasks and services of the
Startup page (`startup/sources.rs`), the boot log impact (`startup/boot_log.rs`), processes, network and PDH counters read on a thread
(#1790, #1896), the selected refresh speed honored (#1918), reopening on a monitor left of or above the main one (#1994), the reuse of
process details and assessments while their inputs are unchanged (#1870 to #1873, #1794), cached lowercase keys and graph point buffers
(#1806, #1807), the Game profile changes of the review pass, the Windows 98 / 7 looks, #1488 and #1486.
Ported in the v0.8.9 merge: a tray flag left behind no longer hides every later launch (`main.rs`), the settings' column widths and rules are
validated and clamped (`store.rs`), GPU adapters are freed again after they were read (`gpu.rs`: the leaked `FreeLibrary`, `devices(class)`).

Upstream change of the fifth merge not ported: the dead `disk_total` removed and the user and disk queries moved off the
UI thread (#2298/#3053).

Upstream changes of the fourth merge not ported: a tick asking Windows about all processes once (#2982), a tick repainting
only the parts that look different (#2983), packaged shell processes guarded when blocked (#3055/#3080), the `app/` split's
evolution (`columns`, `cpu`, `looks`, `navigate`, `search_edit`, `tray_icon.rs`…), and the typeahead `layout_char` (removed
again: the fork's characters arrive over WM_CHAR).
