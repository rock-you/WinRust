---
name: upstream-merge-sync
description: Post-merge checklist for WinRust after integrating upstream commits — catches drift across all four Cargo projects, Cargo.lock files, agent-lint, and multi-language docs.
---

# Upstream Merge Sync

Run this checklist immediately after merging upstream commits:

1. **Run static guardrails**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\agent-lint.ps1 -Json
   ```
   Check and fix:
   - `src-tests-registered`: any new `src/` file with `#[cfg(test)]` needs a `[[test]]` in root `Cargo.toml`.
   - `payload-targets-sync`: every `payload.txt` exe must map in `src/update/mod.rs` `targets()`.
   - `crates-registered`: every `plugins/*` crate must be in `members` or `exclude`.
   - `agents-md-coverage` & `agents-doc-links`: add missing `AGENTS.md` files and fix stale paths.
   - `monolith-size-guard`: extract new code into focused modules rather than expanding baselined monoliths.
   - `msrv-let-chains-advisory`: review new let-chains outside `vendor/rust-glass/`.
2. **Verify all four Cargo projects**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1
   ```
   Check standalone project manifests and lockfiles (`plugins/rust-search`, `plugins/chrome-rs`, `vendor/rust-glass`). Note: `cookies_redirects_and_methods_over_http` in `chrome-rs` is occasionally flaky — rerun once before blaming a change.
3. **Watch for shadowed/duplicate modules** (e.g., local `mod content;` shadowing `winrust_common::content`, or missing `windows-sys` features such as `Win32_UI_Shell_Common`).
4. **Sync docs together**: update `AGENTS.md`, `docs/agents/*`, affected crate `AGENTS.md` files, and all language variants of `README*.md` / `ROADMAP*.md`.
5. **Confirm no live system commands ran** (`install`/`uninstall`/`update`/`rollback`, `topbar`, `rs`, `rust-explorer --desktop`).
