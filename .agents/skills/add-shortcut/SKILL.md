---
name: add-shortcut
description: Workflow for adding, changing, or debugging configurable WinRust keyboard shortcuts in common/src/shortcuts.rs and plugin dispatch paths.
---

# Add or Change a Configurable Shortcut

1. **Read `docs/agents/shortcuts.md` first** and verify the key belongs in `shortcuts.txt` (standard clipboard/dialog keys, OS preset families, and excluded tools stay out).
2. **Register the action** in `common/src/shortcuts.rs` (`actions! { ... }`):
   - `global: true` shortcuts must satisfy `Shortcut::valid_global()`.
   - `id` strings must be unique and defaults must not conflict within the same scope.
   - If adding a new `Tool`, update `Tool`, `TOOLS`, `id`, `name`, `glyph`, `color`, and `is_installed`.
   - `rust-shortcuts` picks up new actions on existing tools automatically.
3. **Wire dispatch using the plugin's pattern**:
   - **Window-local (`WM_KEYDOWN | WM_SYSKEYDOWN`)**: handle both messages, call `shortcuts::current_mods()`, guard text inputs, ignore auto-repeat (`lParam & (1 << 30) == 0`) where appropriate.
   - **Global `RegisterHotKey`**: call `shortcuts::allow_broadcast(hwnd as _)`, register with `MOD_NOREPEAT`, reload and re-register changed `pack()` values on `shortcuts::msg()`.
   - **Low-level hook (`WH_KEYBOARD_LL`)**: never touch the filesystem inside the hook; read only `shortcuts::cached()` / `shortcuts::cached_table()` and reload on the UI thread.
4. **Guard legacy fallbacks** so they yield when the primary action is remapped or disabled (`NONE`). Show dynamic hints with `.display()`.
5. **Add pure unit tests** taking `&shortcuts::Table` covering defaults, custom remaps, `NONE`, and context guards.
6. **Verify**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p winrust-common
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p <plugin>
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p rust-shortcuts
   ```
