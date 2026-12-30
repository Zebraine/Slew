# 0016 — Prepare framework-agnostic host runtime, GPU atlas, and UI ViewModels for multi-backend shells

## Status

Accepted, implemented. [ADR 0019](0019-rune-desktop-cutover.md) retains the shared runtime, ViewModels and input protocol and retires the standalone wgpu backend.

Builds on [ADR 0013](0013-slew-render-extraction-and-headless-rendering.md) and [ADR 0015](0015-gpu-batch-and-wgpu-backend.md).

## Context

`slew-render` and `slew-render-wgpu` separate pure-Rust scene batching from `wgpu` rendering, and GPUI 0.3 remains the production desktop shell. Three obstacles complicated work on alternative shells in isolated `experiments/` directories.

1. Fourteen GUI-free desktop runtime subsystems (`simulation`, `background`, `audio`, `plugins`, `preferences`, `recovery`, `storage`, `files`, `analysis`, `clocks`, `generation`, `library_import`, `memory_import`, `runtime_rates`) lived inside the `apps/slew-desktop` binary crate, while shared host/dialog data (`CanvasModel` state, `HostDialog`, `Picker`, `ExportPreview`, `PreferenceRequest`, `WorkspaceLayout`) lived inside GPUI-coupled `slew-ui`.
2. `slew-render-wgpu` bound one `BindGroup` per small text or path bitmap (1,080 draw calls on LumenOS 0.25×) and lacked interactive `RasterMode::Live` and editing-overlay parity tests as well as multi-canvas shared-device VRAM cleanup coverage.
3. Pure-Rust UI ViewModels (`inspector/`, dialog state machines, menu/toolbar descriptors) and the canvas pointer/key/IME interaction controller lived inside `slew-ui` alongside GPUI widget rendering.

## Decision

Keep GPUI as the production shell and prepare for additional shells in three steps. Preserve existing behavior and keep alternative GUI frameworks outside the workspace lockfile.

### Step 1 — Extract GUI-free `crates/slew-app` runtime

`DesktopSession` coordinates the fourteen host services, workspace transactions, wakeups and shutdown. `WorkspaceState` owns workbench data shared by the circuit and appearance views. Versioned snapshots, host-dialog data, pickers, export preview, preference requests and layout are also available without a window.

`apps/slew-desktop` connects the GPUI window to the session. `slew-ui` depends on `slew-app`, never the reverse.

### Step 2 — Dynamic texture atlas and live parity in `slew-render-wgpu`

The standalone backend packs small text and path bitmaps up to 256 × 256 pixels into a dynamic atlas. Oversized and Wasm rasters retain dedicated textures. Adjacent textured quads on the same page share a draw. Canvases can share a device cache and reclaim textures with `clear_textures()`.

Vulkan parity tests cover `RasterMode::Live`, selection boxes, dashed wire previews and hover and drag overlays.

### Step 3 — Framework-agnostic UI ViewModels and standardized input controller

`slew-app` builds inspector forms, menu and toolbar descriptors and workbench actions. It manages settings, shortcut capture, analysis and generation, memory and PLA drafts, project options, file picking, preview framing and focus traversal. A shared input protocol handles pointer gestures, scrolling, keys, hover feedback and UTF-16 composition.

`slew-ui` converts GPUI events, manages widgets, focus, scrolling and clipboard access, and paints the resulting views. Its background executor returns results to the shared dialog state for validation and installation.

## Consequences

- A shell prototype can reuse the desktop session, toolkit-independent ViewModels and input protocol. New shell experiments stay under `experiments/`.
- GPUI remains the production shell. The standalone GPU backend stays outside the desktop dependency tree.
- These changes add no external crates to `Cargo.lock`. The CLI, editor and headless renderer retain their existing dependency boundaries.

## Verification

**Step 1.** The desktop host now connects its window to `DesktopSession` and `WorkspaceState`. The shared runtime owns all fourteen services, ordered requests and worker shutdown. The normal dependency tree of `slew-app` excludes GPUI, wgpu, the UI and GPU backend crates, and window systems.

**Step 2.** All 15 renderer tests passed, covering atlas eviction, shared cache reclamation, live rendering and editing overlays. The release Vulkan measurements on the Radeon RX 7700 XT compared the original renderer with the atlas and batching changes.

| Project and zoom | Draws before → after | GPU time before → after |
| --- | ---: | ---: |
| Pipeline 0.25× | 447 → 239 | 0.774 → 0.648 ms |
| LumenOS 0.25× | 1,080 → 532 | 1.406 → 1.093 ms |

**Step 3.** The `input`, `inspector`, `dialogs`, `menus`, `toolbar` and `workspace` modules run without a display. With both display variables unset, 244 `slew-app` tests passed and one was ignored. All 38 tests moved from `slew-ui` passed in that run. The full workspace passed 1,171 tests with three existing ignores and no failures, including 38 GPUI adapter tests and 51 desktop integration tests. The isolated CLI, file and headless renderer suites passed 267 tests. The dependency audits found no forbidden edges or CLI `preserve_order` feature. Step 3 left `Cargo.lock` unchanged.

The separately built CLI and desktop release binaries reported the same ABI 5 and private disk cache support on Linux. The Wayland desktop opened the original CLI `counter.lrs` and closed normally with no remaining processes.
