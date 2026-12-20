# 0013 — Extract `slew-render` and Add Headless `tiny-skia` Rendering

## Status

Accepted (in progress: Steps 1–2)

## Context

Circuit rendering currently lives inside `crates/slew-ui` alongside GPUI widgets, dialogs, input handling and platform windowing. Auditing the rendering modules shows that most of the stack is already backend-agnostic:

- `slew-editor::scene` defines `DrawOp` and `CanvasSink` with zero rendering or GUI dependencies.
- `slew-ui/src/paint.rs`, `text.rs` (`cosmic-text`), and `export.rs` (`tiny-skia`) have no GPUI dependency.
- `slew-ui/src/raster.rs` and `slew-ui/src/canvas/{sprites,wires,retained}.rs` are predominantly pure CPU code, coupled to GPUI only through `Arc<gpui::RenderImage>`, `ImageDrops` deferred release and RGBA→BGRA swizzling.

Keeping these modules inside `slew-ui` prevents `slew-cli` from rendering circuits headlessly without a windowing stack and entangles future multi-backend experiments (such as `wgpu` for Dioxus Native / Rune / WebGPU) with GPUI 0.3 types.

## Decision

Keep the mature GPUI 0.3 desktop workbench as the primary production frontend, and split rendering cleanly around a pure-Rust, GUI-free, GPU-free core crate (`crates/slew-render`, `#![forbid(unsafe_code)]`):

1. **Step 1 — Extract `crates/slew-render` and slim `crates/slew-ui`**:
   - Create `crates/slew-render` depending only on `slew-editor`, `slew-core`, `slew-preferences`, `slew-plugin-api`, `tiny-skia`, `cosmic-text` and `image` (PNG only) — all already locked in `Cargo.lock`, with zero `gpui`, `wgpu`, windowing or audio crates.
   - Move `paint`, `text`, `raster`, `cpu` (formerly `export.rs`), `scene` (`SceneSink`), and optional CPU-compositing caches `tile::{Sprites, GridCache, Wires, Bodies}` into `slew-render`.
   - Keep `Bitmap` pixel buffers in canonical straight `Rgba8` and replace GPUI's embedded `OnceCell<Texture>` with a backend-agnostic `OnceCell<Box<dyn Any>>` attachment hook so each backend owns lazy upload, pixel swizzling (e.g. BGRA for GPUI) and eviction drops cleanly.
   - Slim `crates/slew-ui` to a thin GPUI adapter wrapping `slew_render::SceneSink`, `slew_render::tile::*`, `Live` (`Target` impl), clipped `wire_run`, `ImageDrops` and `GpuiTexture`.
   - Preserve all crate boundaries: `slew-core`, `slew-sim`, `slew-file`, `slew-editor` remain completely independent of `slew-render`.

2. **Step 2 — Standalone `tiny-skia` headless rendering & `slew-cli render`**:
   - Add `slew-render::headless` providing `RenderOptions`, `RenderedImage`, deterministic auto-fit bounds and `render_project_png(&Project, Option<&SimulationView>, &RenderOptions)` with zero display server dependency.
   - Materialize `SimulationView` from headless `slew-sim` `Hierarchy` state (including visual Wasm plugin graphics and rasters when rendering a simulated frame) so LEDs, displays, probes and plugin peripherals render faithfully.
   - Add `slew-cli render` (stateless file-to-PNG command) plus `project_render` in the stateful `serve` protocol and typed `project.render(...)` in the `slew` Python SDK (`slew.py` / `slew.pyi`).
   - Keep `slew-cli` free of `gpui`, `wgpu`, X11/Wayland/Vulkan/audio libraries and `serde_json/preserve_order`.

3. **Future Steps 3–4 (not implemented in this ADR phase)**:
   - Emit backend-agnostic GPU primitive batches from `slew-render` and add a separate `crates/slew-render-wgpu` crate using a borrowed `&wgpu::Device` / `&wgpu::Queue` / `&wgpu::TextureView` interface (never coupling `wgpu` version into `slew-render`), using `slew-render::cpu` as the golden pixel reference.
   - Experimentally evaluate mounting `slew-editor` + `slew-render-wgpu` inside Dioxus Native (Blitz) or Rune shells while keeping GPUI as the supported desktop baseline.

## Consequences

- **Benefits**: `slew-ui` becomes thinner and cleaner; `slew-cli` gains deterministic, display-free PNG rendering of circuits, appearances and live simulation frames; future `wgpu`/Dioxus Native/Rune experiments share the exact same scene, text shaping, plugin rasters and color logic with a pixel-accurate CPU reference.
- **Costs and Risks**: `slew-cli` gains pure-Rust dependencies (`tiny-skia`, `cosmic-text`, `image`), which must stay strictly GUI-free, audio-free and free of `serde_json/preserve_order`. Generic `tile::{Wires, Bodies}` and type-erased `Bitmap` attachments must preserve exact LRU eviction and `ImageDrops` release semantics in GPUI.
- **Rollback**: Steps 1 and 2 land in separate reviewable commits with zero changes to `.lrs` format, Wasm ABI 4 or existing desktop behavior.

## Verification

- Step 1: Dependency audits (`cargo tree -p slew-render`, `cargo tree -p slew-editor`), workspace formatting/check/Clippy, serial workspace and isolated `slew-cli`/`slew-file`/`slew-render` tests, and live Linux GPUI smoke check confirming visual parity and cache drop reclamation.
- Step 2: `cargo tree -p slew-cli` audit (zero GUI/GPU/display/audio crates, no `serde_json/preserve_order`), `slew-cli render` PNG outputs (static, simulated, dark theme, Wasm plugin raster, subcircuit appearance), Python SDK `project.render(...)` test, AST/Ruff/Pyright checks, workspace/isolated tests and reproducible Linux package verification.
