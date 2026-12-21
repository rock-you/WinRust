---
name: add-plugin
description: Checklist for adding a new WinRust plugin or payload binary across Cargo.toml, payload.txt, src/install/, PLUGINS, targets(), AGENTS.md, and i18n.
---

# Add a WinRust Plugin

Follow every step so `scripts\agent-lint.ps1` and `scripts\check.ps1` stay green:

1. **Create the crate** under `plugins/<name>/` and add `"plugins/<name>"` to `members` in the root `Cargo.toml`.
   - Use `winrust-common` for shared helpers (`t!`/`tf!`, registry, services, style, shortcuts, MFT).
   - Keep pure, non-Win32 logic in small modules with unit tests.
2. **Register the binary** in `payload.txt` (`<exe> = target/release/<exe>`).
3. **Add installer/uninstaller logic** in `src/install/<name>.rs`:
   - Save old system state via `Journal` **before** every mutation so uninstall/rollback restores it cleanly.
   - Read `src/install/AGENTS.md` and `docs/agents/gotchas.md` first.
   - Put any pure testable installer logic in a file registered under `[[test]]` in root `Cargo.toml`.
4. **Wire metadata**:
   - Add a `Plugin` entry in `PLUGINS` (`src/main.rs`).
   - Add the matching install-path arm in `fn targets` (`src/update/mod.rs`).
5. **Document & localize**:
   - Add `plugins/<name>/AGENTS.md` (purpose, entry & key modules, pure/testable logic, safety red lines, check command).
   - Wrap all user-visible text in `t!`/`tf!` (`common/AGENTS.md`; use `lang!()`/`en!()` inside tested code).
   - Mention the plugin in all language versions of `README*.md`.
6. **Verify**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\agent-lint.ps1
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p <name>
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1
   ```
   Do **not** run `plugin-launcher install` or update a live system unless a person explicitly asks.
