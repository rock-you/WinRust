---
name: upstream-merge-sync
description: How Lemxy/WinRust is merged into this fork (which side wins where) and the pass after it — all four Cargo projects, Cargo.lock files, agent-lint, and multi-language docs.
---

# Upstream Merge Sync

## How this fork merges upstream

The fork's architecture is the base; upstream's increments are taken hunk by hunk. The merge is committed locally. Pushing and
deploying are the owner's call.

- **Upstream's split modules next to the fork's flat files.** Where upstream split a file the fork rewrote (`plugins/topbar/src/`
  `main.rs`, `fly.rs`, `hist.rs` and the other flat files; `plugins/rust-explorer/src/*.rs`; `plugins/rust-settings/src/*.rs`;
  `plugins/rtaskmgr-win32/src/*.rs`; `plugins/rust-search/src/` `main.rs`, `mods_rt.rs`, `quick.rs`, `store_win.rs` and
  `bin/rs-launcher.rs`), keep the fork's file and drop upstream's twin `mod.rs` / `main.rs` (Rust reports E0761 for two candidates).
  Upstream's other files stay in the tree as references: declared nowhere, listed in the crate's `AGENTS.md` under "not wired".
  A fix from them is ported by hand into the fork's file, then noted in that `AGENTS.md` and in the `ROADMAP*.md` batch entry.
- **Crates the fork did not rewrite** (the installer `src/`, `common/`, wintools, debloat, rs-du, rust-shortcuts) take upstream's
  layout whole, and the fork's deltas are re-applied on top. Each crate's `AGENTS.md` names them; `src/install/AGENTS.md` lists
  the installer's.
- `git checkout --ours | --theirs <file>` replaces the whole file and silently drops the hunks that had merged cleanly. Resolve
  with a three-way `git merge-file` of HEAD, the merge base and upstream (the commit before upstream's own split, for a file
  the fork rewrote), or by hand.
- A new upstream language (Ukrainian, `Lang::Uk`, in v0.8.9) needs an arm in every fork file that matches on `lang!()`.
- Upstream-only files that do not fit the fork are not kept: `bucket/winrust.json` (it installs upstream's release). Resolve
  their modify/delete conflict with `git rm`. `CODE_SIGNING.md` stays, with a line that says it is upstream's.
- Stash uncommitted work before the merge and pop it after the merge commit; it stays uncommitted.

## After the merge

1. **Run static guardrails**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\agent-lint.ps1 -Json
   ```
   Check and fix:
   - `src-tests-registered`: any new `src/` file with `#[cfg(test)]` needs a `[[test]]` in the root `Cargo.toml`.
   - `payload-targets-sync`: every `payload.txt` exe must map in `src/update/release_targets.rs` `targets()`.
   - `crates-registered`: every `plugins/*` crate must be in `members` or `exclude`.
   - `agents-md-coverage` and `agents-doc-links`: add missing `AGENTS.md` files and fix the paths a split moved.
   - `monolith-size-guard`: new fork code goes into a module of its own. When a listed file changed for structural reasons
     (`vendor/rust-glass` follows upstream), move its number in `scripts/agent-lint-baseline.json`; a listed file that no longer
     exists comes out of the baseline.
   - `msrv-let-chains-advisory`: review new let-chains outside `vendor/rust-glass/` that the fork compiles.
2. **Verify all four Cargo projects**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1
   ```
   Check the standalone projects' manifests and lockfiles (`plugins/rust-search`, `plugins/chrome-rs`, `vendor/rust-glass`). Two
   tests are sensitive to a machine under load: `cookies_redirects_and_methods_over_http` in `chrome-rs` and, in a full parallel
   run, the bar's glass-fade test. Rerun the crate alone before blaming the merge.
3. **Watch for shadowed or duplicate modules**: a local `mod content;` shadowing `winrust_common::content`, a `mod.rs` left beside
   the fork's file of the same name, a `windows-sys` feature a merged call needs (the errors name none of them: E0433 on a `Win32`
   path is one).
4. **Regenerate the "not wired" lists** and sync the docs together:
   ```powershell
   python -X utf8 scripts\unwired-modules.py --all
   ```
   Update `AGENTS.md`, `docs/agents/*`, the crate `AGENTS.md` files, and every language variant of `README*.md` and `ROADMAP*.md`
   (the batch entry goes into `ROADMAP.md`, `ROADMAP.ru.md` and `ROADMAP.fr.md`).
5. **Confirm no live system command ran** (`install`, `uninstall`, `update`, `rollback`, `topbar`, `rs`, `rust-explorer --desktop`).
