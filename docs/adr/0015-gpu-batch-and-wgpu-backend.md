# 0015 — Backend-agnostic GPU batch IR and standalone wgpu renderer

## Status

Accepted (in progress). Builds on [ADR 0013](0013-slew-render-extraction-and-headless-rendering.md).

## Context

[ADR 0013](0013-slew-render-extraction-and-headless-rendering.md) extracted `slew-render` as a pure-Rust, GUI-free crate owning scene recording, document text shaping, raster/tile caches, and `tiny-skia` CPU export, while GPUI 0.3 remains the production desktop frontend.

An evaluation of `wgpu` and alternative multi-backend desktop shells showed:

- `wgpu = "=31.0.1"`, `bytemuck = "=1.25.2"`, and `pollster = "=0.4.0"` are already locked in `Cargo.lock` via Linux GPUI (`gpui_platform_linux` → `gpui_renderer_wgpu`), so a standalone `wgpu` canvas backend can be added and verified on Vulkan with zero new external crates.
- Alternative shells under consideration currently introduce dependency friction: Dioxus Native (Blitz + Vello) tracks incompatible `wgpu` versions relative to `31.0.1`, and Rune (`anomalyco/rune`) tracks git revisions and requires root `[patch.crates-io]` overrides on `wgpu`/`wgpu-hal`/`naga`. Neither should enter the main workspace `Cargo.lock` yet.
- The entire circuit canvas already replays through `slew_render::paint::Target`, which maps cleanly to three GPU pipelines: instanced SDF shapes, procedural dot-grid quads, and straight-RGBA8 textured quads (avoiding GPUI's current CPU RGBA→BGRA swizzle on upload).

Splitting GPU batching into a pure-Rust, `wgpu`-free intermediate representation in `slew-render` plus a standalone `crates/slew-render-wgpu` crate using borrowed host resources (`&wgpu::Device`, `&wgpu::Queue`, `&wgpu::TextureView`) decouples rendering performance and pixel-parity work from any GUI framework decision.

## Decision

Implement the GPU rendering path in two sequential steps:

### Step 1 — Backend-agnostic GPU batch IR (`slew-render::gpu_batch`)

Add a pure-Rust, GPU-free batch recording module in `crates/slew-render` that replays `SceneSink` display lists into an ordered `GpuFrame`:

- Deduplicate and index logical clip rectangles (`clips: Vec<RectF>`).
- Coalesce consecutive solid rectangles, circles, and butt-capped solid line segments (axis-aligned and angled) under the same active clip into `ShapeInstance` ranges (`DrawBatch::Shapes`), stored in viewport-relative logical points with 16-byte-aligned POD layout (no `wgpu` or `bytemuck` dependency in `slew-render`).
- Emit procedural `GridInstance` quads aligned to `GridDots::centers()`.
- Share `Rc<Bitmap>` zero-copy across text glyphs, Wasm plugin rasters, and a bounded `tiny-skia` `PathCache` (keyed by relative path geometry, paint style, dash pattern, and quantized scale) for curved, dashed, elliptical, or polygonal paths.
- Keep `slew-render` free of `wgpu`, `gpui`, GUI, GPU, windowing, audio, and simulation dependencies, and add zero external packages to `Cargo.lock`.

### Step 2 — Standalone `crates/slew-render-wgpu` crate

Add an isolated workspace crate `crates/slew-render-wgpu` pinned to the already-locked `wgpu = "=31.0.1"` and `bytemuck = "=1.25.2"` (zero new external crates):

- Implement three WGSL pipelines: instanced SDF shapes (rects, rounded rects, circles, butt-capped segments), procedural dot grid, and straight-RGBA8 textured quads using `Bitmap::attachment` for lazy GPU texture upload and cache-eviction cleanup.
- Accept borrowed host resources (`&wgpu::Device`, `&wgpu::Queue`, `&wgpu::TextureView`, caller `wgpu::RenderPass`) so any future `wgpu` shell can mount the canvas zero-copy without owning a separate device.
- Support both non-sRGB (`Rgba8Unorm` / `Bgra8Unorm` with sRGB-encoded blending for `tiny-skia` parity) and sRGB (`is_srgb()`) target formats.
- Include an offscreen headless Vulkan pixel-parity and low-zoom frame-time benchmark comparing `slew-render-wgpu` against `slew-render::cpu` on real `.lrs` projects.
- Keep `slew-cli`, `slew-editor`, `slew-render`, `slew-ui`, and `apps/slew-desktop` completely free of `slew-render-wgpu` dependencies. Future Dioxus Native or Rune shell prototypes stay isolated under `experiments/` until upstream dependencies stabilize.

## Consequences

- `slew-render` stays lightweight, CPU-only, and decoupled from `wgpu` semver churn.
- Step 1 and Step 2 add zero new external crates to `Cargo.lock` and do not alter the production GPUI desktop, CLI, or plugin ABI.
- Offscreen Vulkan parity and low-zoom benchmark data establish objective evidence before investing in any alternative desktop shell.
- Each step lands independently with clean rollback boundaries.

## Verification

- Step 1 verifies `slew-render::gpu_batch` coalescing, clip splitting, `GridInstance` alignment, `PathCache` reuse/eviction, zero-copy `Rc<Bitmap>` sharing, `slew-ui` compatibility, clean workspace checks/tests, and zero new packages or GPU dependencies in `slew-render`.
- Step 2 verifies `slew-render-wgpu` offscreen Vulkan rendering against `slew-render::cpu` on `counter`, `pipeline-interrupt`, and `lumen_soc` (including Wasm rasters), inspects parity PNGs, measures low-zoom frame times, verifies clean workspace checks/tests, and audits that existing desktop/CLI/editor/render crates do not depend on `slew-render-wgpu`.
