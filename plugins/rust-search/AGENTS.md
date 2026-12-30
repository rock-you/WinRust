# rust-search (`rs`)

An own Cargo project (not in the workspace): it needs `panic = "unwind"` so that service threads cannot take the process down.
It has its own `target\` and `Cargo.lock`. Test with `cargo test` in this folder or `scripts\check.ps1`.

Installing it **disables Windows Search** and blocks SearchHost. Do not run `rs --serve`, `rs --install` or `rs-launcher` unless a person asked.

## Two programs

- `rs.exe` (`src/main.rs`): `rs <term>` searches file names. `rs --serve` keeps the index in memory, follows the USN journal and
  answers queries over one named pipe per NTFS drive (other volumes get a bounded directory walk and their own service).
  `rs --install` makes the server a SYSTEM scheduled task. Index slot = MFT record number. `content:` searches inside text,
  OOXML and PDF files; `mcp.rs` is the read-only MCP server behind `rs --mcp`.
- `rs-launcher.exe` (`src/bin/rs-launcher.rs`): the Alt+Space search card, Run mode, the mod runtime and the mod store window.
  Its parts are the flat files the `#[path]` lines at the top of `rs-launcher.rs` include, not upstream's `src/bin/rs-launcher/` folder.

The client side of the pipe is in `common/src/search/mod.rs`; topbar uses it too.

| File under `src/` | What |
|---|---|
| `mcp.rs` | opt-in read-only stdio MCP server (`rs --mcp`) and JSON builders for `rs --status --json` / `rs --json <term>...` |
| `bookmarks.rs` | offline Chromium bookmarks (`bm:` / `b:` rows of the search card) |
| `content.rs` | `content:` search inside text, OOXML and PDF files (multi-threaded, OneDrive placeholders skipped) |
| `expander.rs` | the text expander's dynamic macros (`{{date+Nd}}`, `{{uuid}}`, `{{clip}}`, …) and CJK trigger normalization |
| `launcher_actions.rs` | `rs-launcher` right-click menu, rename, recycle, and purge actions (extracted from `src/bin/rs-launcher.rs`) |
| `launcher_draw.rs` | `rs-launcher` icon resolution, IME placement, and GDI/GDI+ rendering (extracted from `src/bin/rs-launcher.rs`) |
| `common.rs` | NTFS drive list, the pipe client, and helpers shared by both programs |
| `quick.rs` | instant rows above file results: calculator, Windows tools and settings by name, the commands of the mods |
| `recent.rs` | search history; `gone` / `drop_gone`: the recently opened files that are no longer there leave the card once a worker thread has asked the disks (#2152) |
| `run.rs`, `run/suggest.rs` | Run mode (Win+R through topbar), its history and the suggestion ranking (upstream's split of `run.rs`; the typed-folder rows of `suggest` — `Folder`, `read_folder`, `typed_folder` — are not used by the fork's launcher yet) |
| `regsweep.rs` | registry traces of a deleted file: scan, back up to a `.reg`, then delete |
| `mods_rt.rs`, `mods_rt/pace.rs` | the runtime: `every` / `at` timers, `on` events, text expansion. `pace.rs` keeps an `every` block on its interval and drops runs missed in a sleep (#2041); an `at` block is keyed by the minute, so one moved to a later time still runs that day (#1989) |
| `script.rs`, `script/{host,syntax,engine}.rs`, `script_host.rs` | the Rhai mod language, syntax preprocessor, sandboxed engine, and Win32 host bindings (upstream's split) |
| `signed.rs` | checks `mods/verified.txt` against `mods/verified.sig` ("checked by a moderator") |
| `store_win.rs` | the mod store window, drawn by hand |
| `watch.rs` | breaks off a pipe client that sends no request or does not read its answer (2 s and 10 s); both server loops of `main.rs` go through it |

## Upstream files not wired into this fork

Upstream split `rs.exe` and `rs-launcher.exe` into submodules (ADR-0001). The fork's server (`main.rs`, with its own index,
query engine, memory governor and `WAKE` / `DIR_ONLY` / `CONTENT` protocol) and launcher are the fork's own, so upstream's
parts sit in the tree as references only — they are not declared anywhere and do not compile against the fork's state:
`index.rs` + `index/snapshot.rs`, `ntfs.rs`, `search.rs`, `install.rs` (the fork's `install()` / `uninstall()` are in `main.rs`),
`launcher_edit.rs`, `links.rs`, `apps_win.rs` + `apps_win/paint.rs` (the WinRust app store window), `issue_win.rs` (in-app issue reporting),
`bin/rs-launcher/` (`state`, `lifecycle`, `launch`, `mods`, `hotkeys`, `input`, `wndproc`, `menu`, `purge`, `format`, `ime`,
`render`, `render_purge`; the twin `main.rs` is dropped), `mods_rt/dispatch.rs`, `store_win/{wnd,paint}.rs`. Do not add a `mod.rs` / `main.rs` next to the fork's
flat file of the same name (Rust reports E0761 for two candidates).

Not reached from the crate root (28 reached): the 14 files at the top of `src/` (`apps_win.rs`, `availability.rs`, `coverage.rs`, `index.rs`, `install.rs`, `io_prio.rs`, `issue_win.rs`, `launcher_edit.rs`, `links.rs`, `ntfs.rs`, `repair.rs`, `search.rs`, `store_input.rs`, `store_scroll.rs`); `apps_win/` (`actions`, `paint`); `bin/rs-launcher/` (`drives`, `format`, `hotkeys`, `ime`, `input`, `keys`, `launch`, `lifecycle`, `menu`, `menu_anim`, `mods`, `purge`, `render`, `render_purge`, `state`, `wndproc`); `bin/rs-launcher/drives/` (`elevate`, `labels`); `bin/rs-launcher/launch/tests/` (`drive_root`); `index/` (`snapshot`); `install/` (`cleanup`); `mods_rt/` (`dispatch`, `kb`); `refs/` (`mod`, `tracker`, `walk`, `watch`); `repair/` (`tests`); `search/` (`folders`); `store_win/` (`paint`, `wnd`).

Upstream changes in those parts that the fork has not ported: the typed-folder rows of Run (`C:\Us` lists `C:\Users\`, read off the
card's thread), `on search_opened` / `on search_closed` mod events (#2165), the hotkey that opens the card on its first press (#2161),
Enter right after typing opening the typed text's result (#2043), copying the highlighted path with Ctrl+Shift+C (#1908), the
calculation preview and complete-equation copy (#1843), recalling earlier queries without retyping (#1849), the time budget that ends
a long query, the poisoned-index recovery ("a panic under the index lock no longer ends the search"), the geometric index buffers and
allocation-free ASCII ranking (#1886, #1887), and the store window's "report an issue" button. The fourth merge added `links.rs` and `index/snapshot.rs` to the references and left unported: every name of a hard
linked file in the index, the hardened `may_open` allowlist and URL permission checks (#2844), the mod engine's DoS
guards (#2860 — its `search_rows_enforces_may_open_for` test came along and was removed again), and the COM STA
uninitialization on worker exit (#2891). The fifth merge left unported: the input method's unfinished text drawn inside the search field (#3236/#3250). The sixth merge ported Polish (`Lang::Pl` in `count_text` and strings, #3404) and Spanish (#3409), and left Win+G / immediate Start dismiss (#3292) in the unwired `bin/rs-launcher/`. Ported in the v0.8.9 merge: the pipe
watchdog, the timer pacing and `at` keying, a leading `*` that anchors a name suffix (#1387), the calculator's full-width digits,
percent terms and precedence, the Ukrainian count forms, and the gone recent files. The seventh merge (156 commits past c0e43e7e, 2026-12-28) ported the opposite keyboard layout retry into `quick.rs` (`common::search::flip_layout`, EN/RU queries, #3868, with its test) and left unported: drive coverage and the repair task (`coverage.rs`, `repair/`, the `--add-index` CLI), very-low I/O priority background scans and sequential snapshot I/O (`io_prio.rs` and the unwired `ntfs.rs`, #3951), showing unindexed local drives and adding one from search (#3811), the store window's retry button and scrollbar (`store_win/{wnd,paint}.rs`, `store_scroll.rs`), Start search keys skipped for names with no pinyin reading (#4045), and DeskGrid joining the store index (`common` carries the catalog line; the fork's store window shows it).

Upstream changes of the eighth merge (181 commits past b407cb12, 2026-12-29) not ported: configurable up/down and context-menu shortcuts in the store (#4292 - store_input.rs plus the pending_high chord state; the field merged unused into the fork's store_win.rs and was removed again), the folder source (search/folders.rs), the launcher's key handling split (bin/rs-launcher/keys.rs), and the installer's cleanup split (install/cleanup.rs). Upstream's updates to the unwired store_win/{paint,wnd}.rs, bin/rs-launcher/* and mods_rt/kb.rs merged in place.

Upstream changes of the ninth merge (82 commits past 916b144b, 2026-12-30) not ported: the search card finding pins inside the groups of Start (#4455, upstream's `bin/rs-launcher/menu.rs`), rs-launcher keeping running when another program has the search key (#4529, upstream's `hotkeys.rs`).

Upstream changes of the tenth merge (27 commits past 42b5caf5, 2026-12-30) not ported: waiting for late-mounted volumes at startup (#4619: `availability.rs`, and the fork's `main.rs` still calls `volume_fs` directly), bare drive letters opened at their root in Win+R (#4769: `drive_root` in `run.rs`, unwired).

## Mods

`.rhai` mods run in a sandbox (`script.rs` and `script/{host,engine}.rs` decide what they may do); `.txt` mods (`common/src/mods.rs`) can run any command.
`mods/index.txt` must list every mod. Files in `mods/` are signed by the owner only after review: do not edit `verified.*` or run `scripts\sign-mods.ps1`.
`rs-launcher --check mods/<mod>.rhai` loads a mod in a do-nothing sandbox and prints what it registers (exit code 0 = fine).
