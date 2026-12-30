# src/install

What each plugin changes in Windows and how that is undone. Used by the window and the command line, so both do the same thing.
**Changing this code changes real systems**: read `docs/agents/gotchas.md` first and do not run `install`, `uninstall`, `update` or
`rollback` unless a person asked. To see what a plugin touches: `scripts\install-touches.ps1 <plugin>` or
`plugin-launcher install <plugin> --dry-run --json`.

| File | What |
|---|---|
| `mod.rs` | helpers (`out`, `run`, `child_command`, `soft`, `log`, `reg_dword`, `reg_str`), the embedded payload (`with_payload`), `install_plugin`, `uninstall_plugin`, `rollback` |
| `winreg.rs`, `sweep.rs` | native Win32 registry calls replacing `reg.exe`/`sc.exe` (#3467), leftover sweep (#3353) |
| `journal.rs`, `journal/ops.rs` | `Journal`: writes the old value down before every change (`set_reg`, services, files); uninstall replays it (`ops.rs`: `install-journal` test target) |
| `session.rs` | whose HKCU to write when UAC was answered by another administrator |
| `put.rs` | copies an unpacked exe into place (test target) |
| `stage_dir.rs` | the payload staging folder name under `%ProgramFiles%\WinRust` and its sweep shape (test target) |
| `stage.rs`, `staging.rs` | staging folder upkeep: plain-`home` check, leftover sweeps (current and legacy names), fresh folder per run; per-target `.new`/`.old*` bookkeeping (test target) |
| `search.rs` | rust-search: service task, Alt+Space launcher, disables Windows Search (`SearchUI.exe` / `SearchApp.exe` / `SearchHost.exe` by Windows build) unless `KeepWindowsSearch` keeps it |
| `taskmgr.rs` | rtaskmgr-win32: IFEO Debugger for `taskmgr.exe`, rs-du next to it |
| `butler.rs` | rs-butler: the exe into `ProgramFiles\rs-butler`, a limited logon task (`rs-butler`) started at once, the toast AUMID `WinRust.Butler` under HKCU; uninstall deletes the task and the key |
| `topbar.rs` | topbar, reshell hotkeys, PowerShell profile block (`profile.ps1`), optional journal-backed HKLM Feeds/Widgets policy (`EnableFeeds` / `AllowNewsAndInterests`, deleted on uninstall if absent beforehand) |
| `explorer/` | rust-explorer as folder handler and (with rs-shell) shell (`mod.rs`, `service_trim.rs`, `folder_bindings.rs`, `folder_backup.rs`, `service_control.rs`, `service_state.rs`, `dword_snapshot.rs`, `guests.rs`) |
| `tools/` | wiztree, photoview, rust-settings, debloat, purge, wintools: one exe each in its own Program Files folder (`mod.rs` shared helpers, `assoc.rs` Default Apps/`SHChangeNotify`, `wintools.rs`, `apps.rs`) |
| `wintools_links.rs` | the Start menu shortcut names of the wintools tools in every UI language (`wintools-links` test target; the shortcuts themselves are made by `wintools-link.ps1`) |
| `trial.rs` | topbar trial: runs for a while, then the taskbar is put back |

The ownership-check helpers live in `common/src/install/owned.rs` now (upstream moved them in the eighth merge); the
`install-owned` test target points there. This fork does not take `lyrics.rs` (upstream's Rusty lyrics installer): the
fork's payload carries no `rusty-lyrics.exe`, and `install/topbar.rs` skips `lyrics_install`.

## Rules

- Save the old value in the journal **before** you write a new one (`Journal::set_reg` and friends). A change with no journal entry cannot be undone.
- An install that fails on a first install is rolled back by `install_plugin`; on an update it must leave the working copy alone.
- Non-fatal problems go to `soft(what, result)`: they become a warning count and a line in `install.log`.
- In `journal/ops.rs`, `ucpd_soft` degrades `ERROR_ACCESS_DENIED` to a soft warning only for UCPD-protected entries (`SearchboxTaskbarMode`, `TaskbarDa`, and exact key path segments `UserChoice` / `UserChoiceLatest`); failed forward writes are truncated from the journal before returning.
- The installer is elevated. Anything a user could write (temp folders, a user-owned journal) must not decide what runs as SYSTEM:
  the payload is unpacked under Program Files and the journal lives there too.
- Reverse install order matters in `rollback`: rust-explorer (which switched Explorer off) goes before topbar.
- Pure logic that can be tested goes in its own file with a `[[test]]` entry in the root `Cargo.toml` (only `std` and `t!`/`tf!` inside).
- A new plugin: file here, `mod`/`pub(crate) use` lines in `mod.rs`, entry in `PLUGINS` (`src/main.rs`), `targets()` and (if `bulk: true`) `plugin_files()` in `src/update/release_targets.rs`.

## This fork's additions (kept through every upstream merge; re-apply them when a file is taken from upstream)

- `mod.rs` holds `child_command` (keeping upstream's PowerShell `PSModulePath` hardening without wiring `shell.rs`), the fork's native registry helpers next to `reg_dword` / `reg_str` (`reg_create_key`, `reg_set_sz`, `reg_set_dword`, `reg_del_val`, `reg_del_key`), and `wer_dumps` / `wer_dumps_clear` (crash dumps of a component's exes; updated to `i18n::reg::create_key`'s `Result`).
- `taskmgr.rs` registers/unregisters `file_locksmith`'s Explorer context menu when enabled in config.
- `explorer/mod.rs` and `tools/apps.rs` use them: the folder bindings and the blocked-list of `st_uninstall` are read through
  `i18n::reg`, `photoview`'s associations are restored from `photoview-assoc-bak.json` in `pv_uninstall`, `tools/mod.rs` clears WER dumps on uninstall.
- `search.rs` stops and starts the Windows Search service through `i18n::svc::*` (`start_mode` saves the start type before it is changed) and
  reads its `KeepWindowsSearch` switch itself; `rust-capture.exe` is an update target (`src/update/release_targets.rs`).
- System programs are started through `winrust_common::sys_exe` (the icacls call in `mod.rs`, `explorer.exe` in `explorer/mod.rs` and `ui/input.rs`).
- `src/cli/selftest.rs` and the `selftest` command line check the built installer without installing anything.
