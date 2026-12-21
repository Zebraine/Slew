# 0015 — Backend-agnostic GPU batch IR and standalone wgpu renderer

## Status

Partially superseded by [ADR 0019](0019-rune-desktop-cutover.md). Rune still uses `slew-render::gpu_batch` from Step 1. The standalone `slew-render-wgpu` backend from Step 2 was retired. Its commands and measurements below refer to the pre-cutover workspace.

Builds on [ADR 0013](0013-slew-render-extraction-and-headless-rendering.md).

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
- Support both non-sRGB (`Rgba8Unorm` / `Bgra8Unorm` with sRGB-encoded blending for `tiny-skia` parity) and sRGB target formats. On sRGB targets, detected by `TextureFormat::has_srgb_suffix()` in wgpu 31, convert straight colors to linear light before premultiplication.
- Include an offscreen headless Vulkan pixel-parity and low-zoom frame-time benchmark comparing `slew-render-wgpu` against `slew-render::cpu` on real `.lrs` projects.
- Keep `slew-cli`, `slew-editor`, `slew-render`, `slew-ui`, and `apps/slew-desktop` completely free of `slew-render-wgpu` dependencies. Future Dioxus Native or Rune shell prototypes stay isolated under `experiments/` until upstream dependencies stabilize.

## Consequences

- `slew-render` stays lightweight, CPU-only, and decoupled from `wgpu` semver churn.
- Step 1 and Step 2 add zero new external crates to `Cargo.lock` and do not alter the production GPUI desktop, CLI, or plugin ABI.
- Offscreen Vulkan parity and low-zoom benchmark data establish objective evidence before investing in any alternative desktop shell.
- Each step lands independently with clean rollback boundaries.

## Verification

- Step 1 verifies `slew-render::gpu_batch` coalescing, clip splitting, `GridInstance` alignment, `PathCache` reuse/eviction, zero-copy `Rc<Bitmap>` sharing, `slew-ui` compatibility, clean workspace checks/tests, and zero new packages or GPU dependencies in `slew-render`.
- Step 2 tests upload layouts and clamped scissors on every host. Live checks run when a primary adapter and device are available. They exercise fractional DPI, transparent readback, sRGB blending, bitmap filtering and reuse across renderer generations.

### Vulkan pixel parity

The [release example](https://github.com/Zebraine/slew/blob/2d918bc071a2cbe66019ab6c1fb4b5c7cc3c1253/crates/slew-render-wgpu/examples/parity_bench.rs) and [live tests](https://github.com/Zebraine/slew/blob/2d918bc071a2cbe66019ab6c1fb4b5c7cc3c1253/crates/slew-render-wgpu/src/tests.rs) replay the same full-detail display list through `cpu::render` and `GpuBatcher::record` with `RasterMode::Exact`. The [offscreen target](https://github.com/Zebraine/slew/blob/2d918bc071a2cbe66019ab6c1fb4b5c7cc3c1253/crates/slew-render-wgpu/src/offscreen.rs) uses `Rgba8Unorm`. Exact and ±4 percentages require all four straight RGBA channels to pass per pixel. Maximum and mean absolute errors use RGB channels in 8-bit units.

Run `cargo run --release --locked --offline -p slew-render-wgpu --example parity_bench` to export both PNGs for each scene under the system temporary directory in `slew-wgpu-check/` and print the measurements. Font availability, antialiasing and GPU rounding can affect results.

| Scene | Pixels | Exact | Within ±4 | Max RGB error | Mean RGB error |
| --- | ---: | ---: | ---: | ---: | ---: |
| `counter-t6` | 991 × 806 | 99.3382% | 99.4321% | 25 | 0.10402 |
| `pipeline-dark` | 3184 × 2543 | 96.0822% | 99.6796% | 81 | 0.04207 |
| `lumen-t100` | 1942 × 2973 | 99.0740% | 99.4004% | 112 | 0.11483 |
| `alu-symbol` | 1232 × 978 | 99.7465% | 99.9355% | 34 | 0.00567 |

The counter showed 3 after six ticks. The dark pipeline and LumenOS ran for 100 ticks each. The latter included live Wasm rasters for the ANSI TTY (480 × 250) and Pixel Array (160 × 120). At tick 100 the terminal showed its cursor and the array was black. The symbol is the pipeline’s custom ◆ALU appearance. All four PNG pairs were visually inspected.

### Release frame times

Measured on Linux with Rust 1.100.0, an Intel Core i5-12600KF and AMD Radeon RX 7700 XT (RADV NAVI32, Mesa 26.3.2, Vulkan). Each 1280 × 720 crop starts at the upper left of the padded project bounds. Times are medians in milliseconds over 41 frames after five warmups per zoom. Both paths reuse the same display list and exact text cache.

CPU measures `cpu::render`. GPU includes batch recording, preparation, submission and waiting for completion. Readback separately includes copy, mapping, row unpadding and conversion to straight RGBA. Timings exclude simulation, scene construction and PNG encoding. Shape counts show instances / batches. Texture counts show quads / distinct shared bitmaps. Draws exclude clip commands.

| Project | Zoom | CPU ms | GPU ms | Readback ms | Draws | Shapes | Textures |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Pipeline | 0.25× | 5.028 | 0.774 | 0.728 | 447 | 625 / 120 | 326 / 194 |
| Pipeline | 0.50× | 4.926 | 0.496 | 0.706 | 181 | 466 / 60 | 120 / 83 |
| Pipeline | 1.00× | 4.526 | 0.394 | 0.706 | 95 | 341 / 41 | 53 / 36 |
| Pipeline | 2.00× | 2.316 | 0.316 | 0.698 | 50 | 275 / 25 | 24 / 10 |
| LumenOS | 0.25× | 6.936 | 1.406 | 0.734 | 1080 | 1071 / 269 | 810 / 226 |
| LumenOS | 0.50× | 8.642 | 0.975 | 0.750 | 617 | 800 / 161 | 455 / 180 |
| LumenOS | 1.00× | 9.029 | 0.543 | 0.730 | 223 | 506 / 63 | 159 / 65 |
| LumenOS | 2.00× | 5.994 | 0.348 | 0.726 | 53 | 168 / 15 | 37 / 24 |

At 0.25× the CPU-to-GPU time ratio was 6.5 for the pipeline and 4.9 for LumenOS, excluding readback. These measurements cover offscreen replay on this adapter. Desktop frame pacing and presentation are outside the benchmark.
