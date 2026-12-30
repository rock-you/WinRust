# WinRust: notes for coding agents

`plugin-launcher.exe` installs and removes plugins that replace parts of Windows. User docs: `README.md`, plans: `ROADMAP.md`.

## Read first, by task

Nested `AGENTS.md` files are loaded by most tools when you work in that folder; if yours does not, open the file yourself.

| If you work on | Read |
|---|---|
| anything that touches the registry, services, files outside the repo, or UAC | `docs/agents/gotchas.md` |
| how the parts fit (installer, payload, journal, updates) | `docs/agents/architecture.md` |
| build, tests, updating an installed plugin, adding a plugin | `docs/agents/build-and-test.md` |
| `src/install/` | `src/install/AGENTS.md` |
| adding or changing keyboard shortcuts | `docs/agents/shortcuts.md` |
| shell windows, DWM, undocumented COM, UCPD on Windows 11 24H2+, or disk I/O on HDDs | `docs/agents/windows-internals-and-hdd.md` |
| `common/` (texts, style, registry, MFT) | `common/AGENTS.md` |
| `plugins/topbar`, `plugins/rust-capture`, `plugins/rust-explorer`, `plugins/rs-shell`, `plugins/rust-search`, `plugins/rtaskmgr-win32`, `plugins/rust-settings`, `plugins/rust-shortcuts`, `plugins/oxid-settings`, `plugins/photoview`, `plugins/wiztree`, `plugins/wintools`, `plugins/rs-butler`, `plugins/chrome-rs`, `ReShell`, `vendor/rust-glass` | the `AGENTS.md` in that folder |
| `mods/` | `mods/README.md` |

## Check every change

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1              # agent-lint + clippy (warnings are errors) + tests, all four Cargo projects
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p topbar    # one package (also works for rust-search, chrome-rs, rust-glass)
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -Json        # compact JSON summary
powershell -ExecutionPolicy Bypass -File scripts\agent-lint.ps1         # static guardrails (tests, payload/targets, doc links, file sizes)
powershell -ExecutionPolicy Bypass -File scripts\shot-window.ps1 rust-settings out.png -Json   # look at a window (JSON checks blank/crash)
```

- Do **not** run `cargo fmt` expecting anything: the code is hand-formatted and `rustfmt.toml` disables it. Match the lines around yours.
- `cargo test` alone tests only the installer's test targets. Use `--workspace`, or `check.ps1`.
- File sizes: `scripts\agent-lint.ps1` guards this fork's own files against `scripts\agent-lint-baseline.json` (no new file over 1000
  lines; a listed file may not grow by more than 50). Modules that come from upstream follow ADR-0001 (300 lines, see "Code shape");
  `python -X utf8 scripts/check-adr-lines.py` is upstream's check for them and is not run in this fork's CI (the fork's monoliths are
  not in its `GRANDFATHERED` list).
- The installer has `test = false` (its manifest demands admin). A testable installer module gets its own `[[test]]` in `Cargo.toml`.
- In unit tests texts are always Russian: use `lang!()` / `en!()` there, not `lang()`.
- One chrome-rs HTTP test (`cookies_redirects_and_methods_over_http`) fails now and then; rerun before blaming your change.

## Never without a person asking

These change the live system: `plugin-launcher install | uninstall | update | rollback`, `scripts\update-plugin.ps1`, starting `topbar`
(hides the taskbar), `rs` (replaces Windows Search) or `rust-explorer --desktop`. Do not bypass UAC.

To see what installing a plugin touches, read the source: `scripts\install-touches.ps1 topbar -Json`, or `plugin-launcher install topbar --dry-run --json`
for the component list. Before changing system state in `src/install/`, save the old value so that uninstall restores it.

If your shell runs inside a packaged (MSIX) app, its HKCU writes and reads go to a private copy of the registry, not the real one:
start the installer through `explorer.exe` (details in `docs/agents/gotchas.md`).

## Map

| Path | What |
|---|---|
| `src/main.rs` | the `PLUGINS` table and shared state |
| `src/install/` | what each plugin changes and how it is undone, a file or folder per plugin (`search.rs`, `taskmgr.rs`, `topbar.rs`, `explorer/`, `tools/`) |
| `src/cli.rs`, `src/ui/`, `src/update/` | command line, window (`ui/desk.rs` draws the desktop of components, `ui/layout.rs` places them), self update (`release_targets.rs` lists where each exe lives) |
| `common/` | `winrust-common`: `t!`/`tf!` translations, style, registry, services, processes, MFT. Look here before writing a helper |
| `plugins/*`, `ReShell/` | the programs; the big ones have their own `AGENTS.md` (see the table above) |
| `vendor/rust-glass/` | glass renderer, an own Cargo project |
| `mods/` | rust-search mods and the signed list of reviewed ones |
| `docs/agents/` | architecture, gotchas, build and test notes for agents |
| `.agents/skills/` | repo-local SOP skills (`add-plugin`, `add-shortcut`, `upstream-merge-sync`, `ui-verify`, `safe-install-edit`) |
| `scripts/` | build, check, update and screenshot scripts (PowerShell) |
| `payload.txt` | the only list of embedded exes |

One Cargo workspace (`target\`), except `plugins/rust-search`, `plugins/chrome-rs` and `vendor/rust-glass` (separate projects with their own `target\` and `Cargo.lock`). More in `docs/agents/gotchas.md`.

Full build: `scripts\build-all.ps1`. Adding a plugin: `docs/agents/build-and-test.md`.

## Code shape

- New code follows `docs/adr/0001-module-size-and-structure.md` (ADR-0001): a Rust source file at or below 300 lines (excluding `#[cfg(test)]`, static/generated data tables, and necessary cohesive tables or FFI/Win32 glue), and a feature that outgrows one file becomes a folder of submodules. Upstream split all of its programs this way (v0.8.9).
- This fork keeps its own big files (`plugins/topbar/src/main.rs` and `fly.rs`, `plugins/rust-explorer/src/main.rs`, `plugins/rust-settings/src/main.rs`, `plugins/rust-search/src/main.rs` and `bin/rs-launcher.rs`, the flat task manager). Do not grow them past the baseline and do not split them as a side effect of a merge: new fork code goes into a module of its own.
- Upstream's modules that the fork does not compile stay in the tree as references for porting (each crate's `AGENTS.md` lists them under "not wired"). A merge that brings both upstream's `X/mod.rs` and the fork's `X.rs` keeps the fork's file and drops the twin: Rust reports E0761 for two candidates.
- A large program is `main.rs` (types, shared state, entry point) plus modules by feature (using `use super::*;` or `use crate::*;` in nested submodules).
  Put a new function in the module of its feature, not in `main.rs`. State used by one module lives in that module.
- A long `match` arm of a window procedure or painter becomes its own function (`handlers.rs`, `pages.rs`).
- Keep logic that needs no Windows call in small pure modules with tests (see `plugins/topbar/src/fit.rs`, `slider.rs`).
- User-visible texts go through `t!` / `tf!` (15 languages, see `common/AGENTS.md`).
- Configurable shortcuts go through `common::shortcuts` (see `docs/agents/shortcuts.md`), not hardcoded VK checks.
- `README*.md` and `ROADMAP*.md` exist in several languages: change them together.
- Core workspace aims for Rust 1.85 idioms (edition 2024): avoid let-chains (`if let ... && let ...`, Rust 1.88) in core crates and use nested `if` blocks; `vendor/rust-glass` (used by `topbar` and `oxid-settings`) requires Rust 1.90.
