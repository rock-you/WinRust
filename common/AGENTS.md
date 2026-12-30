# common (`winrust-common`)

Code shared by every program and by the installer. Look here before writing a helper: process, registry, service, window, search and
MFT code usually exists. Test with `scripts\check.ps1 -p winrust-common`.

Use it with `#[macro_use] extern crate winrust_common;` at the crate root.

## Texts

- `t!(ru, en, ja: .., pt: .., zh: .., ..)` is a text in the current language; `tf!` is `format!` with the same arms (checked at compile time).
  A language without its arm shows English.
- Languages: en, ru, ja, pt, zh, cs, es, de, fr, tr, zh-TW (`tw:`), ko, uk, ar, pl. The list is `Lang` in `src/i18n.rs` (re-exported from `src/lib.rs`); the choice is in `%ProgramData%\WinRust\lang.txt`.
- `lang!()` and `en!()` return Russian under `cfg!(test)`, so unit tests keep Russian expectations. Use them, not `lang()`, in code that has tests.
- Static tables of texts go through `tables.rs` (keyed by the English text; exempt from ADR-0001 line limits as a lookup data table).

## Modules

| Path under `src/` | What |
|---|---|
| `lib.rs`, `i18n.rs` | crate root, i18n macros, `Lang` / `lang.txt` switching, `utf8_console`, `load_system_dll`, shared small helpers |
| `style/` | UI style (`style.txt`), cache, bar/palette/glass/themes/backdrop/aurora/fonts, light or dark popup menus, Windows-looks colours, DWM dark title bar (`dwm.rs`), the 98 / 7 bevels and gloss (`mod.rs`, `aurora.rs`, `storage.rs`, `cache.rs`, `bar.rs`, `palette.rs`, `glass.rs`, `themes.rs`, `backdrop.rs`, `corners.rs`, `dwm.rs`, `fonts.rs`, `menus.rs`, `windows_looks.rs`, `classic.rs`, `caelestia_ini.rs`, `scheme.rs` + `scheme/make.rs`: Caelestia's settings file and wallpaper colours). `style()` is what this program shows (`own.rs`: rust-explorer can have its own), `bar_style()` what the bar shows |
| `shortcuts/` | centralized keyboard shortcut registry (`%APPDATA%\WinRust\shortcuts.txt`), `get`/`cached`/`reload`, conflict checks (`mod.rs`, `catalog.rs`, `store.rs`). Guide: `docs/agents/shortcuts.md` |
| `dev_updates/` | anonymous GitHub Actions discovery for `HuhDept/WinRust` `main` push builds, unelevated GCM token flow, verified WinHTTP artifact download, and shared dialog specs (`mod.rs`, `discovery.rs`, `download.rs`, `gcm.rs`, `winhttp.rs`, `dialogs.rs`) |
| `dialog/` | shared WinRust themed modal dialogs and DPI-aware layout (`dialog.rs`, `dialog/{glass,paint,ui}.rs`) |
| `install/`, `store/` | WinRust install/update/stale-copy/channel helpers (`install/{mod,channel,close,notify,stale,transition,updates}.rs`) and Store package index/install (`store/{mod,index,install}.rs`) |
| `reg.rs`, `startup.rs`, `svc.rs`, `proc.rs` | registry, Run/StartupApproved helpers, services, processes without starting `reg.exe` / `sc.exe` / PowerShell |
| `journal.rs` | format of the installer's change journal (old value first); pure, with tests |
| `mft.rs`, `mft_walk.rs`, `mft_runs.rs` | NTFS MFT reader and data-run decoding, directory-walk fallback for ReFS/other file systems (rust-search, wiztree, rs-du) |
| `storage/` | shared physical disk topology (`volume_physical_disks`, `probe_physical_disk`, `probe_volume`), media classification (`Nvme`/`Ssd`/`Hdd`/`UnknownConservative`), `recommended_workers`, path/cache helpers, and `disk_temperature` (`mod.rs`, `parse.rs`, `temperature.rs`, no admin) |
| `search/`, `apps/`, `content/`, `extract.rs` | rust-search pipe client and exclusion/pin rules (`search/{mod,rules}.rs`; `folder.rs` = names inside one folder; `wildcard.rs` = `*` and `?` in a term), Start Menu / AppsFolder catalog (`apps/{mod,shell}.rs`, feature `apps`), search inside files (`content/{mod,stamp,cache}.rs`), text extraction |
| `power_mode.rs` | Windows' power mode (efficiency / balanced / performance), the undocumented overlay calls |
| `launch/`, `settings/`, `power.rs`, `desktop.rs`, `fg.rs`, `place.rs`, `window_memory.rs` (a window opens with the size and place it closed with) | shell-less versions of what Explorer normally does (`launch/{mod,paths}.rs`, `launch::detach_console`, `settings/{mod,explorer,tray}.rs`: `ShellTray` / `find_shell_tray_wnd` validates `Shell_TrayWnd` against `%SystemRoot%\explorer.exe` PID); for elevated programs `launch::trust_env` and `launch::as_user` |
| `startmenu.rs` | per-user Start menu appearance preferences (`%APPDATA%\WinRust\start-menu.txt`, legacy grid migration, reload broadcast) |
| `dpi.rs` | `per_monitor_aware_v2()`: per-monitor DPI awareness V2 with the `SetProcessDPIAware` fallback, used by topbar, rust-settings and rust-shortcuts; windows scale system metrics with `GetSystemMetricsForDpi` |
| `window_list.rs`, `bar_displays.rs` | which windows and displays the bar and Alt+Tab use (pure rules) |
| `numbers.rs` | commas and percents as typed into the two calculators (wintools, rust-search) |
| `user_fs.rs` | `std::fs` with the signed-in user's rights: every write to the profile from a program that runs elevated (topbar, rtaskmgr) |
| `files.rs`, `wallpaper.rs` | file-manager commands subset, age-aware Temp cleaning (`clean_dir`), the desktop wallpaper bitmap |
| `msg.rs` | `msg::next`: GetMessageW for every message loop. Never write `GetMessageW(..) > 0`: a UAC prompt can fail one call and end the program (#1533) |
| `frames.rs` | `frames::next(h, id)`: one `WM_TIMER` after the next screen frame. Use it for animation instead of a 15 / 16 ms `SetTimer` |
| `scrollbar.rs` | the thumb of a scrollbar a window draws itself: its place, a press on the strip, dragging it (pure, tested) |
| `quiet.rs` | the "Do not disturb" switch shared by the bar and the notification centre |
| `crash.rs` | `log_panics(name)`, first in `main`: writes a panic to `%LOCALAPPDATA%\WinRust\<name>-crash.log` |
| `vulkan.rs` | `avoid()`: a Vulkan driver crashed one of our programs before, or is an old Intel one known to crash, so rust-glass draws without Vulkan (#1727); notes a crash in `%LOCALAPPDATA%\WinRust\vulkan-crash.txt` |
| `terminal.rs` | the WinRust look in Windows Terminal (a JSON fragment under %LOCALAPPDATA%, the scheme follows `style::broadcast`) and the logo greeting in cmd (`rust-settings --fetch`, through `Command Processor\AutoRun`) |
| `mods.rs` | `.txt` mods (see `mods/README.md`) |
| `edits.rs` | Ctrl+Backspace for a plain `EDIT` field, which would type a small box instead |
| `brightness.rs` | brightness of the built-in panel |
| `adaptive_brightness.rs` | Windows adaptive brightness (`SUB_VIDEO` / `ADAPTBRIGHT`) read, write, and per-scheme uninstall restore |
| `ipv4_backup.rs` | Per-adapter IPv4 configuration backup (`HKLM\Software\WinRust\Ipv4Backup`), `netsh` argument building, and uninstall restore |
| `bt/` | Bluetooth audio endpoint matching across locales, Core Audio / Kernel Streaming connect & disconnect, `IOCTL_BTH_DISCONNECT_DEVICE` ACL teardown, and CoD-guarded `bluetoothapis.dll` audio service activation/fallback (`mod.rs`, `audio.rs`, `service.rs`) |
| `hdr.rs` | HDR of one display (`state`, `set`) or of all of them at once (`toggle`) |
| `mem.rs`, `eco.rs`, `calm.rs`, `shell_block/`, `audio.rs`, `utf16.rs` | memory lists, efficiency mode (busy programs during a game; minimized programs), unified shell/search process guard with build mapping, named-mutex deduplication, and exponential backoff (`shell_block/{mod,guard,backoff}.rs`, shared by topbar, rs-launcher, rtaskmgr), Core Audio (feature `audio`), UTF-16 rules |
| `dwrite/` | shared DirectWrite + Direct2D text rendering and measurement onto GDI DCs (`mod.rs`, `engine.rs`, `render.rs`, `glyphs.rs`: which characters a font lacks, feature `dwrite`), with GDI fallback; `draw_runs` for many texts in one pass |

## Rules

- Keep modules free of window and program state: they are used by several exes.
- Logic with no Windows call stays pure and gets a test in the same file.
- A program reads its arguments with `launch::args()`: `std::env::args()` panics on a file name with half a surrogate pair.
- A new public module is added to `src/lib.rs`; a Cargo feature is used only when a dependency is heavy (`audio`, `dwrite`, `apps`, `radios`, `caelestia`).
