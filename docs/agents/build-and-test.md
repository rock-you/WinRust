# Build and test

## The check that decides if a change is good

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1                  # agent-lint + clippy (warnings are errors) + tests, all four Cargo projects
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p topbar        # one workspace package (also works for rust-search, chrome-rs, rust-glass)
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -Json            # compact JSON summary
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -Selftest        # also run target\release\plugin-launcher.exe selftest
powershell -ExecutionPolicy Bypass -File scripts\agent-lint.ps1             # static repository guardrails (also supports -Json)
```

It covers the workspace, `plugins/rust-search`, `plugins/chrome-rs` and `vendor/rust-glass`. If `payload\` has no exes it builds the
plugins first, because the installer embeds them (`build.rs`) and does not compile with an empty payload.

Headless binary selftests (after a full build):

```powershell
target\release\plugin-launcher.exe selftest          # runs capture, capture-gif, capture-stop, capture-monitor, capture-window, taskmgr, photoview, rs-shell
target\release\plugin-launcher.exe selftest --json   # structured JSON report (ok, pass, fail, skip, results[])
target\release\plugin-launcher.exe selftest taskmgr  # one named selftest
```
`rc.exe` from the Windows SDK has to be reachable: `plugins\rust-explorer\build.rs` compiles `app.rc` with it. When the
check stops with `Are you sure you have RC.EXE in your $PATH or ${RC_$TARGET} or $RC is set?`, add the SDK's
`bin\<version>\x64` folder to `PATH` or set `RC` to the full path of `rc.exe` for the session.

`vendor/rust-glass` is a separate project: run `cargo test` inside it if you change it.

## Build

| Goal | Command |
|---|---|
| Everything (plugins, then `payload\`, then the installer) | `powershell -ExecutionPolicy Bypass -File scripts\build-all.ps1` |
| Only the plugins | `scripts\build-plugins.ps1` |
| Only the installer (needs a filled `payload\`) | `cargo build --release -p plugin-launcher` |

Every workspace exe lands in `target\release`. Close a running `plugin-launcher.exe` before rebuilding. The embedded exe list is
`payload.txt`.

## Tests

- `cargo test --workspace` for the workspace, `cargo test` inside `plugins\rust-search`, `plugins\chrome-rs` and `vendor\rust-glass`.
- Plain `cargo test` at the root runs only the installer's extra test targets (see `docs/agents/gotchas.md`).
- Put logic that needs no Windows call in small pure modules with tests (examples: `plugins/topbar/src/fit.rs`, `slider.rs`).
- Tests expect Russian texts: use `lang!()` / `en!()`.
- A test process that makes windows while another of its threads activates COM objects out of process (a WMI query is one) hangs forever in `DestroyWindow` when its last window goes: the input methods' monitor never finishes starting behind such a race. topbar's unit tests disable the input method before `main` (`main_tests.rs`) and must keep doing so; the details are in `plugins/topbar/AGENTS.md`.

## Look at a window

```powershell
powershell -ExecutionPolicy Bypass -File scripts\shot-window.ps1 rust-settings out.png
powershell -ExecutionPolicy Bypass -File scripts\shot-window.ps1 rust-shortcuts out.png -Json
powershell -ExecutionPolicy Bypass -File scripts\shot-window.ps1 rust-explorer out.png C:\Windows
```

Supports `rust-settings`, `rust-explorer`, `wintools`, `photoview`, `wiztree`, `rust-shortcuts`, `oxid-settings` (native `--shot`), and `rtaskmgr-win32`. With `-Json`, returns dimensions, sampled distinct color count, `is_blank`, and `crash_detected`.

All of them in light and dark at once, into `target\shots`: `scripts\shot-all.ps1`. The QA checklist is in `qa.md`.

## Machine-readable JSON interfaces

Read-only commands and verification scripts that emit structured JSON for coding or desktop agents:

| Command | Output |
|---|---|
| `scripts\agent-lint.ps1 -Json` | static guardrails (`ok`, `checks[]`, `warnings[]`) |
| `scripts\check.ps1 -Json` | build/clippy/test summary (`ok`, `steps[]`) |
| `scripts\shot-window.ps1 <app> <out.png> -Json` | window snapshot + blank/crash checks |
| `scripts\install-touches.ps1 <plugin\|all> -Json` | source-level Windows touch points |
| `plugin-launcher install <plugin>...\|all --dry-run --json` | ordered component preview and warnings |
| `plugin-launcher selftest [names...] --json` | headless binary selftest summary (`results[]`) |
| `rust-shortcuts --list --json` | installed tools and shortcuts (`current`, `default`, `overridden`, `disabled`) |
| `Task manager --snapshot --json [--top N]` | CPU count, memory KB, process count, and top-N processes |
| `rs --status --json` / `rs [-d X] --json <term>...` / `rs --mcp` | search drives, MCP gate, exclude count, JSON hits, and opt-in stdio MCP server |

## Update an installed plugin (needs a person)

```powershell
powershell -ExecutionPolicy Bypass -File scripts\update-plugin.ps1 <rust-search|rtaskmgr-win32|topbar|rust-explorer|wiztree|photoview|rust-settings|debloat>
```

It rebuilds the plugins, refreshes `payload\` and runs `plugin-launcher update <plugin>` through `explorer.exe`. A UAC window opens:
the person presses Yes. Do not bypass UAC or change its settings. Afterwards:

1. Read the end of `%ProgramData%\plugin-launcher\install.log` (UTF-8). Success is `<plugin>: updated`; warnings follow `|`; failure is `ERROR`.
2. Check the process runs (`Get-Process topbar,reshell` and so on).
3. If there is no `updated` or there is an error, show the text to the person. Do not delete files or repair the registry yourself.

`update` is only for a plugin that is already installed. `install`, `uninstall` and `rollback` only on a direct request.

## Add a plugin

1. A crate in `plugins/` and a line in `members` of the root `Cargo.toml`.
2. A line in `payload.txt`.
3. A file in `src/install/` with the install and uninstall pair; save old values in the journal before changing anything.
4. An entry in `PLUGINS` (`src/main.rs`), plus `targets()` and (if `bulk: true`) `plugin_files()` in `src/update/release_targets.rs`, and its window on the installer's desktop: a place in `src/ui/layout.rs` (a test asks for it), a picture in `art()` of `src/ui/desk.rs`.
5. Texts through `t!`/`tf!`; mention the plugin in the READMEs.
