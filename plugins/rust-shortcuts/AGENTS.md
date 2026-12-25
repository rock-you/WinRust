# rust-shortcuts

Standalone Win32 UI to view and remap configurable keyboard shortcuts for installed WinRust tools (`rust-shortcuts.exe`). Reads `winrust_common::shortcuts` (`%APPDATA%\WinRust\shortcuts.txt`) and broadcasts `WinRustShortcutsChanged` so running plugins reload without restart.

## Entry & Key Modules

- `src/main.rs` — Window lifecycle, entry point, CLI arg forwarding.
- `src/state.rs` — Pure UI state, hit-test enums (`Hit`), CLI argument parsing, and shortcut table helpers.
- `src/paint/` (`mod.rs`, `sections.rs`) — GDI painting, font refresh, and layout drawing.
- `src/wndproc/` (`mod.rs`, `input.rs`, `actions.rs`) — Window procedure, mouse/keyboard handling, and shortcut recording.

## Pure / Testable Logic

Unit tests live in `src/state.rs`. New shortcut registration itself happens in `common/src/shortcuts/catalog.rs` — see `docs/agents/shortcuts.md` before adding or changing actions. `rust-shortcuts.exe --list --json` exports the registry read-only without opening a window (wired into `plugin-launcher selftest`).

## Safety Red Lines

- Editing shortcuts via the running UI writes `%APPDATA%\WinRust\shortcuts.txt` and broadcasts to live WinRust processes. Keep tests on in-memory `shortcuts::Table` values.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p rust-shortcuts
```
