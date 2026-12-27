# common (`winrust-common`)

Code shared by every program and by the installer. Look here before writing a helper: process, registry, service, window, search and
MFT code usually exists. Test with `scripts\check.ps1 -p winrust-common`.

Use it with `#[macro_use] extern crate winrust_common;` at the crate root.

## Texts

- `t!(ru, en, ja: .., pt: .., zh: .., ..)` is a text in the current language; `tf!` is `format!` with the same arms (checked at compile time).
  A language without its arm shows English.
- Languages: en, ru, ja, pt, zh, cs, es, de, fr, tr, zh-TW (`tw:`), ko, uk, ar, pl (Arabic from upstream v0.8.9+, Polish from #3404; the fork's own strings carry no `ar:`/`pl:` arms where omitted and show English). The list is `Lang` in `src/i18n.rs` (re-exported from `src/lib.rs`); the choice is in `%ProgramData%\WinRust\lang.txt`.
- `lang!()` and `en!()` return Russian under `cfg!(test)`, so unit tests keep Russian expectations. Use them, not `lang()`, in code that has tests.
- Static tables of texts go through `tables.rs` (keyed by the English text; exempt from ADR-0001 line limits as a lookup data table).

## Modules

| Path under `src/` | What |
|---|---|
| `lib.rs`, `i18n.rs` | crate root, i18n macros, `Lang` / `lang.txt` switching, `utf8_console`, shared small helpers |
| `style/` | UI style (`style.txt`), cache, bar/palette/glass/themes/backdrop/fonts, light or dark popup menus, Windows-looks colours, the 98 / 7 bevels and gloss (`mod.rs`, `storage.rs`, `cache.rs`, `bar.rs`, `palette.rs`, `glass.rs`, `themes.rs`, `backdrop.rs`, `corners.rs`, `fonts.rs`, `menus.rs`, `windows_looks.rs`, `classic.rs`). `style()` is what this program shows (`own.rs`: rust-explorer can have its own), `bar_style()` what the bar shows |
| `shortcuts/` | centralized keyboard shortcut registry (`%APPDATA%\WinRust\shortcuts.txt`), `get`/`cached`/`reload`, conflict checks (`mod.rs`, `catalog.rs`, `store.rs`). Guide: `docs/agents/shortcuts.md` |
| `install/`, `store/` | WinRust install/update/stale-copy helpers (`install/{mod,updates,stale}.rs`) and Store package index/install (`store/{mod,index,install}.rs`) |
| `reg.rs`, `startup.rs`, `svc.rs`, `proc.rs` | registry, Run/StartupApproved helpers, services, processes without starting `reg.exe` / `sc.exe` / PowerShell |
| `journal.rs` | format of the installer's change journal (old value first); pure, with tests |
| `mft.rs`, `mft_walk.rs`, `mft_runs.rs` | NTFS MFT reader and data-run decoding, directory-walk fallback for ReFS/other file systems (rust-search, wiztree, rs-du) |
| `search/`, `apps/`, `content/`, `extract.rs` | rust-search pipe client and exclusion/pin rules (`search/{mod,rules}.rs`; `folder.rs` = names inside one folder), Start Menu / AppsFolder catalog (`apps/{mod,shell}.rs`, feature `apps`), search inside files (`content/{mod,stamp,cache}.rs`), text extraction |
| `power_mode.rs` | Windows' power mode (efficiency / balanced / performance), the undocumented overlay calls |
| `launch/`, `settings/`, `power.rs`, `desktop.rs`, `fg.rs`, `place.rs` | shell-less versions of what Explorer normally does (`launch/{mod,paths}.rs`, `settings/{mod,explorer}.rs`); for elevated programs `launch::trust_env` and `launch::as_user` |
| `window_list.rs`, `bar_displays.rs` | which windows and displays the bar and Alt+Tab use (pure rules) |
| `numbers.rs` | commas and percents as typed into the two calculators (wintools, rust-search) |
| `files.rs`, `wallpaper.rs` | file-manager commands subset, age-aware Temp cleaning (`clean_dir`), the desktop wallpaper bitmap |
| `msg.rs` | `msg::next`: GetMessageW for every message loop. Never write `GetMessageW(..) > 0`: a UAC prompt can fail one call and end the program (#1533) |
| `frames.rs` | `frames::next(h, id)`: one `WM_TIMER` after the next screen frame. Use it for animation instead of a 15 / 16 ms `SetTimer` |
| `scrollbar.rs` | the thumb of a scrollbar a window draws itself: its place, a press on the strip, dragging it (pure, tested) |
| `quiet.rs` | the "Do not disturb" switch shared by the bar and the notification centre |
| `crash.rs` | `log_panics(name)`, first in `main`: writes a panic to `%LOCALAPPDATA%\WinRust\<name>-crash.log` |
| `vulkan.rs` | `crashed()`: a Vulkan driver crashed one of our programs before, so rust-glass draws without Vulkan (#1727); notes such a crash in `%LOCALAPPDATA%\WinRust\vulkan-crash.txt` |
| `terminal.rs` | the WinRust look in Windows Terminal (a JSON fragment under %LOCALAPPDATA%, the scheme follows `style::broadcast`) and the logo greeting in cmd (`rust-settings --fetch`, through `Command Processor\AutoRun`) |
| `mods.rs` | `.txt` mods (see `mods/README.md`) |
| `edits.rs` | Ctrl+Backspace for a plain `EDIT` field, which would type a small box instead |
| `brightness.rs` | brightness of the built-in panel |
| `bt.rs` | which audio endpoint belongs to a paired Bluetooth device |
| `hdr.rs` | HDR of one display (`state`, `set`) or of all of them at once (`toggle`) |
| `mem.rs`, `eco.rs`, `calm.rs`, `shell_block.rs`, `audio.rs`, `utf16.rs` | memory lists, efficiency mode (busy programs during a game; minimized programs), shell-process block guard (topbar + rtaskmgr), Core Audio (feature `audio`), UTF-16 rules |
| `dwrite/` | shared DirectWrite + Direct2D text rendering and measurement onto GDI DCs (`mod.rs`, `engine.rs`, `render.rs`, `glyphs.rs`: which characters a font lacks, feature `dwrite`), with GDI fallback; `draw_runs` for many texts in one pass |

## This fork's modules

Upstream's table above is what the merge brought; these modules are the fork's own and are not upstream (keep them through every merge):

| Path under `src/` | What |
|---|---|
| `binstore.rs` | atomic binary files with a CRC-32 check, a `.bak` fallback, SHA-256 and optional DPAPI protection (`read_checked` / `write_checked` / `bak_path` / `write_atomic`; `config.rs` and topbar's clipboard history use it). Upstream's `store/` is the WinRust Store: not the same thing |
| `config.rs` | the fork's configuration file (`%LOCALAPPDATA%\WinRust\config.json`): atomic saving, hot-reload broadcast, hotkey conflict checks |
| `zipx.rs` | the fork's own ZIP engine (CRC-32, inflate, deflate, ZIP64; `rewrite` leaves untouched entries verbatim); `plugins/rust-explorer/src/zipx.rs` re-exports it |
| `crash.rs` | `crash::install(name)`, first in every program's `main`: the panic net of the shell's window procedures, the minidump and the symbolized stack in `%LOCALAPPDATA%\WinRust\<name>-crash.log`. `log_panics(name)` and `record(file, what)` are upstream's names for the same thing and work too |
| `gdi.rs`, `borrowlog.rs` | GDI / USER object counts for leak selftests; a `RefCell` that says which borrow was open when a synchronous call re-entered the thread |
| `locksmith.rs` | the File Locksmith engine (Restart Manager, the Explorer menu, the elevation helper) |
| `lunar.rs`, `lunar_data.rs`, `pinyin.rs` | the Chinese calendar (ganzhi, solar terms, festivals); Pinyin initials matching |
| `pipesec.rs` | `SECURITY_ATTRIBUTES` for the single-instance pipes: SYSTEM, Administrators and the current user only |
| `recstate.rs` | the screen-recording state shared by `rust-capture --record` and the bar (two small files in the data dir) |
| `redact.rs` | privacy redaction of diagnostic exports; AES-256-GCM for the `.wrbak` configuration bundles |
| `uia.rs` (feature `uia`), `vdesk.rs` (feature `vdesk`) | UI Automation trees for self-painted windows; the virtual desktop a window sits on (`IVirtualDesktopManager`) |

The fork also changed `settings/mod.rs` (`open_native_detached` spawns `rust-explorer --settings`), `search/mod.rs` (exFAT / FAT32 drives, `content:`, the
exclude file), `reg.rs` (kept upstream's `Result<(), u32>` `create_key`/`delete_tree` with `RegDeleteKeyW`), `svc.rs` (`continue_svc`), `fg.rs` (`force_restore` takes a raw `HWND` and is `unsafe`), `mods.rs` and `power.rs` (`sys_exe`). Upstream replaced `launch::program_args` with `launch::executable_args(&Path, &[&str])`.


## Rules

- Keep modules free of window and program state: they are used by several exes.
- Logic with no Windows call stays pure and gets a test in the same file.
- A program reads its arguments with `launch::args()`: `std::env::args()` panics on a file name with half a surrogate pair.
- A new public module is added to `src/lib.rs`; a Cargo feature is used only when a dependency is heavy (`audio`, `dwrite`, `apps`, `radios`).
