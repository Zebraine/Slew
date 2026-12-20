# 0016 — Prepare framework-agnostic host runtime, GPU atlas, and UI ViewModels for multi-backend shells

## Status

Accepted (in progress). Builds on [ADR 0013](0013-slew-render-extraction-and-headless-rendering.md) and [ADR 0015](0015-gpu-batch-and-wgpu-backend.md).

## Context

`slew-render` and `slew-render-wgpu` now separate pure-Rust scene batching from `wgpu` rendering, and GPUI 0.3 remains the production desktop shell. Before prototyping alternative shells (such as Dioxus Native or Rune) under isolated `experiments/`, three layers remain unnecessarily coupled to `apps/slew-desktop` or `crates/slew-ui`:

1. Fourteen GUI-free desktop runtime subsystems (`simulation`, `background`, `audio`, `plugins`, `preferences`, `recovery`, `storage`, `files`, `analysis`, `clocks`, `generation`, `library_import`, `memory_import`, `runtime_rates`) live inside the `apps/slew-desktop` binary crate, while shared host/dialog data (`CanvasModel` state, `HostDialog`, `Picker`, `ExportPreview`, `PreferenceRequest`, `WorkspaceLayout`) lives inside GPUI-coupled `slew-ui`.
2. `slew-render-wgpu` currently binds one `BindGroup` per small text or path bitmap (1,080 draw calls on LumenOS 0.25×) and lacks interactive `RasterMode::Live` and editing-overlay parity tests as well as multi-canvas shared-device VRAM cleanup coverage.
3. Pure-Rust UI ViewModels (`inspector/`, dialog state machines, menu/toolbar descriptors) and the canvas pointer/key/IME interaction controller still live inside `slew-ui` alongside GPUI widget rendering.

## Decision

Prepare the codebase for minimal multi-backend shell integration in three sequential steps without altering production GPUI behavior or introducing alternative GUI frameworks into the workspace `Cargo.lock`:

### Step 1 — Extract GUI-free `crates/slew-app` runtime

Extract a GUI-free, `gpui`-free, `wgpu`-free desktop runtime crate `crates/slew-app` owning:

- All fourteen host subsystems currently under `apps/slew-desktop/src/` (`simulation`, `background`, `audio`, `plugins`, `preferences`, `recovery`, `storage`, `files`, `analysis`, `clocks`, `generation`, `library_import`, `memory_import`, `runtime_rates`) plus `workspace` transactions and a shell-agnostic runtime controller with wakeup callbacks and clean shutdown.
- Pure-Rust shared workbench, host-dialog, and picker models extracted from `slew-ui` (`WorkspaceState`, `SnapshotSender`/`SnapshotReceiver`, `HostInfo`, `HostDialog`, `PluginRow`, `Response`, `Picker`, `Format`, `Mode`, `ExportPreview`, `PreferenceRequest`, `WorkspaceLayout`).

Slim `apps/slew-desktop` to a thin GPUI shell (`main.rs`, `window.rs`, GPUI-window integration tests). `slew-ui` depends on `slew-app`, never the reverse. Add zero new external crates to `Cargo.lock`.

### Step 2 — Dynamic texture atlas and live parity in `slew-render-wgpu`

- Add a dynamic texture atlas packing small (≤ 256×256) text and path bitmaps while keeping oversized/Wasm rasters as dedicated textures, batching adjacent textured quads referencing the same atlas page.
- Support multi-canvas shared-device texture caching and explicit `clear_textures()` reclamation.
- Add Vulkan parity coverage for `RasterMode::Live` and editing overlays (selection boxes, dashed wire previews, hover/drag overlays) and re-run RX 7700 XT release benchmarks.

### Step 3 — Framework-agnostic UI ViewModels and standardized input controller

- Move the already GPUI-free `Inspector` ViewModel, core dialog state machines (`settings`, `generation`, `memory`, `pla`, `preview`, `bindings`, `project_options`, `picker`), pure-data menu/toolbar descriptors, and a standardized canvas Pointer/Scroll/Key/IME input controller from `crates/slew-ui` into `crates/slew-app`.
- Leave `crates/slew-ui` as thin GPUI painting, widget, and event adapters. Update `AGENTS.md`, `docs/roadmap.md`, and close this ADR as `Accepted, implemented`.

## Consequences

- Future Dioxus Native or Rune shell prototypes can reuse the entire runtime, simulation thread, plugin relinking, audio, recovery, preferences, ViewModels, and input controller as a thin UI layer.
- Zero new external crates enter `Cargo.lock` across Steps 1–3, and the GPUI desktop remains unchanged in features and visual output.
- `slew-cli`, `slew-editor`, `slew-render`, and `slew-app` maintain strict acyclic separation.
- Each step lands independently with clear verification gates and clean rollback boundaries.

## Verification

- Step 1 verifies zero `gpui`/`wgpu`/`slew-ui`/`slew-render-wgpu`/windowing dependencies in `slew-app`, zero new external packages in `Cargo.lock`, clean separation in `slew-cli`/`slew-editor`/`slew-render`, all workspace and isolated test suites passing without losing migrated tests, separate release builds, `--print-plugin-runtime` output, and a desktop smoke test.
- Step 2 verifies reduced draw calls and GPU frame times via release RX 7700 XT benchmarks, atlas eviction/reclamation, multi-canvas sharing, and live-overlay Vulkan parity.
- Step 3 verifies all ViewModels and standardized input handlers reside in `slew-app` with unit tests, `slew-ui` stays thin and GPUI-tested, and docs/rules accurately reflect the layered architecture.
