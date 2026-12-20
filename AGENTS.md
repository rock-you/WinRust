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
| `common/` (texts, style, registry, MFT) | `common/AGENTS.md` |
| `plugins/topbar`, `plugins/rust-capture`, `plugins/rust-explorer`, `plugins/rs-shell`, `plugins/rust-search`, `plugins/rtaskmgr-win32`, `plugins/rust-settings`, `plugins/rust-shortcuts`, `plugins/oxid-settings`, `plugins/photoview`, `plugins/wiztree`, `plugins/wintools`, `plugins/chrome-rs`, `ReShell`, `vendor/rust-glass` | the `AGENTS.md` in that folder |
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
| `src/install/` | what each plugin changes and how it is undone, a file per plugin |
| `src/cli.rs`, `src/ui.rs`, `src/update/` | command line, window, self update |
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

- A large program is `main.rs` (types, shared state, entry point) plus modules by feature that start with `use super::*;`.
  Put a new function in the module of its feature, not in `main.rs`. State used by one module lives in that module.
- A long `match` arm of a window procedure or painter becomes its own function (`handlers.rs`, `pages.rs`).
- Keep logic that needs no Windows call in small pure modules with tests (see `plugins/topbar/src/pinmatch.rs`, `fit.rs`).
- User-visible texts go through `t!` / `tf!` (12 languages, see `common/AGENTS.md`).
- Configurable shortcuts go through `common::shortcuts` (see `docs/agents/shortcuts.md`), not hardcoded VK checks.
- `README*.md` and `ROADMAP*.md` exist in several languages: change them together.
- Core workspace aims for Rust 1.85 idioms (edition 2024): avoid let-chains (`if let ... && let ...`, Rust 1.88) in core crates and use nested `if` blocks; `vendor/rust-glass` (used by `topbar` and `oxid-settings`) requires Rust 1.90.
