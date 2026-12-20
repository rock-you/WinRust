# rust-glass

Standalone GPU-rendered Liquid Glass immediate-mode UI framework (`rust-glass`, v0.4.0) used by `plugins/topbar` and `plugins/oxid-settings`. **Separate Cargo project** (not in the root workspace; own `Cargo.lock` and `target\`, requires Rust 1.90+).

## Entry & Key Modules

- `src/lib.rs` — Public crate entry point and prelude.
- `src/app.rs`, `src/context.rs`, `src/ui.rs` — Frame loop, immediate-mode `Context`, and widget layout/state.
- `src/gpu/` — `wgpu` backend (`mod.rs`) and WGSL shaders (`blur.wgsl`, `common.wgsl`, `glass.wgsl`, `shape.wgsl`, `stats.wgsl`).
- `src/widgets/` — Built-in widgets (`button.rs`, `scroll.rs`, `text_edit.rs`, `thumb.rs`, `window.rs`, etc.).
- `src/headless.rs` — Headless rendering support for off-screen tests/snapshots.
- `src/animation.rs`, `src/color.rs`, `src/geometry.rs`, `src/icon.rs`, `src/input.rs`, `src/material.rs`, `src/paint.rs`, `src/text.rs`, `src/theme.rs`, `src/accessibility.rs` — Core primitives.

## Pure / Testable Logic

Unit tests live across `animation.rs`, `color.rs`, `context.rs`, `geometry.rs`, `gpu/mod.rs`, `icon.rs`, `input.rs`, `text.rs`, and `widgets/`.

## Safety Red Lines

- Do not move this crate into the root workspace or lower its `rust-version = "1.90"` without checking `wgpu`/`winit`/`cosmic-text` compatibility.
- Changing public APIs affects `plugins/topbar` and `plugins/oxid-settings`; run checks for those consumers too.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p rust-glass
```
