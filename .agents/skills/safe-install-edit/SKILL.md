---
name: safe-install-edit
description: Safety procedure for editing src/install/, src/update/, or any code touching Windows registry, services, scheduled tasks, or UAC.
---

# Safe Installer & System-State Edits

1. **Read first**: `docs/agents/gotchas.md` and `src/install/AGENTS.md`.
2. **Inspect current blast radius** (read-only):
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\install-touches.ps1 <plugin> -Json
   ```
   (Use `all -Json` to inspect the full `src/install/` tree. If a built launcher is available, `plugin-launcher install <plugin> --dry-run --json` shows component order and warnings.)
3. **Preserve full reversibility**:
   - Record the previous registry value, service state, or file state in `Journal` (`src/install/journal.rs`) **before** every mutation.
   - First-install failures must roll back immediately; updates must leave a working copy intact.
   - Remember MSIX caveat: inside a packaged app, HKCU writes/reads hit a private copy unless started via `explorer.exe`.
4. **Keep installer logic testable**:
   - `plugin-launcher` has `test = false` (manifest demands admin).
   - Put pure logic in standalone modules (using only `std`, `winrust-common`, `t!`/`tf!`) and register them under `[[test]]` in root `Cargo.toml`.
   - Note: `scripts\agent-lint.ps1` fails if any `src/` file with `#[cfg(test)]` is not registered.
5. **Verify without mutating the live machine**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\agent-lint.ps1
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p plugin-launcher
   ```
   **Never** execute `install`, `uninstall`, `update`, `rollback`, or `scripts\update-plugin.ps1` unless a person explicitly asks.
