# 0013 — Extract `slew-render` and Add Headless `tiny-skia` Rendering

## Status

Accepted, implemented

## Context

Before Step 1, circuit rendering lived inside `crates/slew-ui` alongside GPUI widgets, dialogs, input handling and platform windowing. Most of the stack was already backend-independent.

- `slew-editor::scene` defines `DrawOp` and `CanvasSink` with zero rendering or GUI dependencies.
- The original `paint.rs`, `text.rs` (`cosmic-text`) and `export.rs` (`tiny-skia`) used no GPUI rendering primitives.
- The original `raster.rs` and `canvas/{sprites,wires,retained}.rs` used GPUI for `Arc<gpui::RenderImage>`, deferred release through `ImageDrops` and RGBA→BGRA conversion at upload.

Depending on `slew-ui` would pull a windowing stack into `slew-cli` and tie future rendering backends to GPUI 0.3 types.

## Decision

Keep the mature GPUI 0.3 desktop workbench as the primary production frontend, and split rendering cleanly around a pure-Rust, GUI-free, GPU-free core crate (`crates/slew-render`, `#![forbid(unsafe_code)]`):

1. **Step 1 — Extract `crates/slew-render` and slim `crates/slew-ui`**:
   - Create `crates/slew-render` depending only on `slew-editor`, `slew-core`, `slew-preferences`, `slew-plugin-api`, `tiny-skia`, `cosmic-text` and `image` (PNG only) — all already locked in `Cargo.lock`, with zero `gpui`, `wgpu`, windowing or audio crates.
   - Move `paint`, `text`, `raster`, `cpu` (formerly `export.rs`), `scene` (`SceneSink`), and optional CPU-compositing caches `tile::{Sprites, GridCache, Wires, Bodies}` into `slew-render`.
   - Keep `Bitmap` pixel buffers in canonical straight `Rgba8` and replace GPUI's embedded `OnceCell<Texture>` with a backend-agnostic `OnceCell<Box<dyn Any>>` attachment hook so each backend owns lazy upload, pixel swizzling (e.g. BGRA for GPUI) and eviction drops cleanly.
   - Keep `slew_render::SceneSink` and the optional tile caches behind a GPUI adapter with `Live` (`Target` impl), clipped `wire_run`, `ImageDrops` and `Texture` in `crates/slew-ui`.
   - Preserve all crate boundaries: `slew-core`, `slew-sim`, `slew-file`, `slew-editor` remain completely independent of `slew-render`.

2. **Step 2 — Standalone `tiny-skia` headless rendering & `slew-cli render`**:
   - Add `slew-render::headless` providing `RenderOptions`, `RenderedImage`, deterministic auto-fit bounds and `render_project_png(&Project, Option<&SimulationView>, &RenderOptions)` with zero display server dependency.
   - Materialize `SimulationView` from headless `slew-sim` `Hierarchy` state (including visual Wasm plugin graphics and rasters when rendering a simulated frame) so LEDs, displays, probes and plugin peripherals render faithfully.
   - Add `slew-cli render` (stateless file-to-PNG command) plus `project_render` in the stateful `serve` protocol and typed `project.render(...)` in the `slew` Python SDK (`slew.py` / `slew.pyi`).
   - Keep `slew-cli` free of `gpui`, `wgpu`, X11/Wayland/Vulkan/audio libraries and `serde_json/preserve_order`.

3. **Future Steps 3–4 (not implemented in this ADR phase)**:
   - Emit backend-agnostic GPU primitive batches from `slew-render` and add a separate `crates/slew-render-wgpu` crate using a borrowed `&wgpu::Device` / `&wgpu::Queue` / `&wgpu::TextureView` interface (never coupling `wgpu` version into `slew-render`), using `slew-render::cpu` as the golden pixel reference.
   - Experimentally evaluate mounting `slew-editor` + `slew-render-wgpu` inside Dioxus Native (Blitz) or Rune shells while keeping GPUI as the supported desktop baseline.

### Step 1 implementation

The [scene sink](../../crates/slew-render/src/scene.rs) records full-detail editor operations and shares a font inventory across workbench sinks. Each sink has its own text, raster, geometry and hover caches. The [GPUI canvas](https://github.com/Zebraine/slew/blob/2d918bc071a2cbe66019ab6c1fb4b5c7cc3c1253/crates/slew-ui/src/canvas.rs) intercepts live body and geometry hooks. The desktop export API delegates to the [CPU target](../../crates/slew-render/src/cpu.rs) with exact text rasterization.

The [tile caches](../../crates/slew-render/src/tile/) pass straight RGBA wire pixels or a premultiplied body pixmap to backend upload callbacks. Body stamps keep a submission handle while the cache owns the release guard. For text, plugin, grid and sprite bitmaps, a lazy attachment owns the guard. The [GPUI texture helpers](https://github.com/Zebraine/slew/blob/2d918bc071a2cbe66019ab6c1fb4b5c7cc3c1253/crates/slew-ui/src/gpu.rs) convert pixels to straight BGRA and queue each evicted image for release once. CPU-only replay allocates no texture.

Step 1 added one local package and no external packages. Step 2 reused only locked packages.

### Step 2 implementation

The [standalone API](../../crates/slew-render/src/headless.rs) measures circuit geometry and recorded ink, including shaped labels and custom appearance artwork. It fits a centered camera or accepts an explicit logical crop. Desktop and headless PNG exports share the same full-detail drawing functions, exact text rasterization, bounded CPU pixmap and straight sRGBA8 encoder. Font availability can affect measured text and pixels.

The [CLI projection](../../crates/slew-cli/src/simulation/view.rs) reads one hierarchy instance and uses [editor formatting](../../crates/slew-editor/src/simulation/values.rs) for signals and probes. A [plugin frame](../../crates/slew-sim/src/plugins.rs) uses an isolated Wasmtime instance to request Stable outputs from committed inputs and state. Event uses the last update’s vector drawing, preserved across checkpoints. Both paths request rasters on demand. Rendering leaves live guest stores, clocks, propagation and audio untouched.

[`slew-cli render`](../cli.md#render-a-png) opens a simulation only for `--simulate` or `--ticks`. The same `project_render` request backs [Python `project.render()`](../python-sdk.md#render-a-png) for unsaved edits and live instances. The CLI retains independent dependency and feature resolution from the desktop.

## Consequences

- **Benefits**: `slew-ui` becomes thinner and cleaner; `slew-cli` gains deterministic, display-free PNG rendering of circuits, appearances and live simulation frames; future `wgpu`/Dioxus Native/Rune experiments share the exact same scene, text shaping, plugin rasters and color logic with a pixel-accurate CPU reference.
- **Costs and Risks**: `slew-cli` gains pure-Rust dependencies (`tiny-skia`, `cosmic-text`, `image`), which must stay strictly GUI-free, audio-free and free of `serde_json/preserve_order`. Generic `tile::{Wires, Bodies}` and type-erased `Bitmap` attachments must preserve exact LRU eviction and `ImageDrops` release semantics in GPUI.
- **Rollback**: Steps 1 and 2 land in separate reviewable commits with zero changes to `.lrs` format, Wasm ABI 4 or existing desktop behavior.

## Verification

Step 1 passed the editor and renderer dependency audits, formatting, workspace check and Clippy. The workspace suite passed 1,102 tests with 3 ignored, including 15 renderer and 81 UI tests. The separate CLI, file and renderer run passed all 248 tests. Tests cover identical operations from both sinks, exact PNG pixels, live cache reuse, eviction and release across circuit and project changes.

The CLI and desktop release builds succeeded in separate Cargo invocations. At 1280 × 720 on Linux Xwayland, the original and extracted desktops produced identical pixels for the pipeline main circuit, its controller, the return to main and the counter. Both builds reported a median 59.9 FPS across three samples with a 128 Hz tick target. Automatic ticks updated both examples. In an extended run of 64 circuit switches, RSS varied by 156 KiB and stayed flat for the last 29 samples.

Step 2 passed the CLI, renderer and editor dependency audits. The release builds succeeded separately. The workspace suite passed 1,107 tests with 3 ignored, and the isolated CLI, file and renderer suite passed all 253 tests. With no display server, the counter showed 3 after six ticks. The dark interrupt pipeline and ◆ALU appearance rendered successfully. The LumenOS shell and art demo produced terminal glyphs and the expected RGB332 sunset pixels. Stable and Event checkpoint restores reproduced the same plugin frames.

The Python SDK and stub ASTs matched. Managed scripts captured an unsaved circuit, a running counter and a nested instance without changing simulation state. Two Linux packages were byte-identical and the extracted CLI produced the same counter PNG as the standalone binary.
