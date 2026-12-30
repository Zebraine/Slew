# Roadmap

[Docs index](README.md) · [Project README](../README.md) · [Architecture decisions](https://github.com/Zebraine/slew/blob/main/docs/adr/README.md)

The architecture decision records in the source repository describe the design choices behind each milestone and retain the names used at the time.

## Completed milestones

- **`v0.6.x` — Standalone GPUI desktop & performance foundation** ([ADR 0001](https://github.com/Zebraine/slew/blob/main/docs/adr/0001-gpui-backend-migration.md)–[ADR 0006](https://github.com/Zebraine/slew/blob/main/docs/adr/0006-frame-pacing-and-performance.md))
  - Extracted the GUI-free `slew-editor` crate and replaced the early `egui` frontend with standalone GPUI 0.3.
  - Added cancellable background project loading, per-window frame pacing (`60 Hz` / `120 Hz` / `VSync`), six built-in themes with per-mode custom color overrides, interactive PNG export preview and runtime cache reclamation.
  - Standardized on Wasmtime for plugins and native `.lrs` v1 for examples.
- **`v0.7.0`–`v0.7.2` — Headless simulation, authoring & Wasm peripherals** ([ADR 0007](https://github.com/Zebraine/slew/blob/main/docs/adr/0007-headless-agent-v070-platform.md)–[ADR 0010](https://github.com/Zebraine/slew/blob/main/docs/adr/0010-plugin-wall-clock-and-audio.md))
  - Added shared compiled templates, checkpoints/forks, multi-core parallel simulation batches, memory governance, Stable acyclic subcircuit inlining, 64-way bit-sliced combinational verification (`truth-table` and `equiv`) and the [LumenOS 1.0](../examples/README.md#boards) showcase.
  - Added optional `wall_clock` and `audio` v1 extensions with live desktop UTC sync and lazy PCM playback.
- **`v0.7.3` — Low-zoom rendering, CLI reorganization & Python SDK** ([ADRs 0011 and 0012](https://github.com/Zebraine/slew/blob/main/docs/adr/README.md))
  - Optimized low-zoom rendering of dense schematics in the editor and desktop.
  - Added deterministic layered layout (`layout_circuit`), congestion-aware batch routing (`route_nets`) with hybrid tunnel policies, schematic metrics and atomic hierarchical partitioning (`auto_partition`).
  - Reorganized headless tooling into a `clap` CLI (`slew-cli`), removed MCP and embedded documentation generation, moved circuit policies into the strongly-typed `slew` Python SDK with LSP-ready `.pyi` exports, and added the original zero-tunnel interrupt pipeline showcase.
- **Slew branding and codebase rename**
  - Introduced the [Slew logo](../assets/logo.svg), bilingual READMEs and [user guides](README.md).
  - Renamed workspace crates, the desktop (`slew` or `Slew.app`), the CLI (`slew-cli`), the Python module (`slew`) and release archives (`slew-v<version>-<target>`).
  - Rebuilt the seven [Wasm plugins](plugins.md) with `slew_` exports and `org.slew.*` IDs. Regenerated native [examples](../examples/README.md) with the `slew-project` payload tag.
- **Headless PNG rendering** ([ADR 0013](https://github.com/Zebraine/slew/blob/main/docs/adr/0013-slew-render-extraction-and-headless-rendering.md))
  - Extracted scene recording, text, raster caches and CPU export into `slew-render`, shared with the desktop.
  - Added `slew-cli render`, `project_render` and Python `project.render()` for native circuits, custom appearances and live simulation frames with Wasm displays.
- **Shared Stable simulation and plugin ABI 5** ([ADR 0014](https://github.com/Zebraine/slew/blob/main/docs/adr/0014-single-stable-engine-and-abi5.md))
  - Extended Stable to every built-in component, including level-triggered elements. Width mismatches stay local to each net and feedback is bounded by the propagation limit.
  - Rebuilt all seven Wasm modules with the `slew_abi5` export and mandatory `StableContract` responses, preserving saved tool definitions.
  - Unified simulation across the desktop, CLI, Python SDK and benchmarks. Removed desktop batch stepping, runtime selectors and obsolete preference handling.
- **Standalone GPU rendering** ([ADR 0015](https://github.com/Zebraine/slew/blob/main/docs/adr/0015-gpu-batch-and-wgpu-backend.md)) — Added backend-independent `slew-render::gpu_batch` and tested a standalone wgpu backend with Vulkan pixel comparisons and low-zoom benchmarks.
- **Multi-backend shell preparation** ([ADR 0016](https://github.com/Zebraine/slew/blob/main/docs/adr/0016-multi-backend-shell-preparation.md))
  - Moved desktop services, workbench state and the session controller into GUI-free `slew-app`.
  - Added a dynamic texture atlas, shared device cache and adjacent quad batching to the standalone backend. Verified Vulkan parity for live rendering and editing overlays.
  - Moved inspector and dialog ViewModels, menu and toolbar descriptors, and canvas input, hover and IME handling into `slew-app`.
- **Linux Rune desktop shell** ([ADR 0017](https://github.com/Zebraine/slew/blob/main/docs/adr/0017-shared-canvas-replay-and-workspace-dispatch.md), [ADR 0018](https://github.com/Zebraine/slew/blob/main/docs/adr/0018-linux-rune-desktop-shell.md))
  - Completed Linux feature and layout parity in an independent Rune shell with shared canvas replay, editor commands and simulation services. Added monitor-bounded camera updates and the [Performance Overlay](desktop.md#performance-overlay).
  - Verified Wayland, Xwayland, fractional scaling, AT-SPI, PCM playback and repeated project and circuit changes.
- **Rune desktop cutover** ([ADR 0019](https://github.com/Zebraine/slew/blob/main/docs/adr/README.md))
  - Made Rune the sole `slew` host in the root workspace. Retired GPUI and the standalone wgpu backend. Rune replays shared canvas batches through `rune-gpu`.
  - Moved CPAL playback into the desktop so the shared runtime stays independent of audio libraries.
  - Verified offscreen rendering on software Vulkan and reproduced the Linux release archive byte for byte.
- **Unified Libraries and Portable Bundles** ([ADR 0022](https://github.com/Zebraine/slew/blob/main/docs/adr/0022-unified-libraries-and-portable-bundles.md)) — Unified circuit and Wasm discovery, added read-only snapshots with update previews and enabled [portable `.lrsb` transfers](formats.md#portable-bundles) across the desktop, CLI and Python SDK.
- **Reproducible examples** — Added [17 runnable boards and three shared libraries](../examples/README.md) with relative dependency hints, source assets and Python SDK builders in both the repository and release packages.
- **`v0.9.0` — Unified libraries, external plugin registry, native v4 primitives & desktop polish** ([ADRs 0022–0025](https://github.com/Zebraine/slew/blob/main/docs/adr/README.md))
  - Split the seven official Wasm plugins into [Zebraine/slew-plugins](https://github.com/Zebraine/slew-plugins) with reviewed release lock synchronization (`plugins.lock.json`) and desktop/CLI remote repository browsing, fetch and installation.
  - Added native `.lrs` v3/v4 built-in tools (`Frame`, `BitSlice`, `ReductionGate`, `ResetPulse`, `LedBar`, multi-digit `HexDisplay`, `Breakpoint` and `Callout`), rebuilt all 17 runnable boards and 3 shared libraries from typed Python SDK scripts, and added routing tidiness metrics and orientation comparison helpers.
  - Unified all desktop popup dialogs around the fixed-header shell, simplified GPU-backed PNG export, defaulted to the system file dialog with mutual one-shot fallback, added `Auto-wire` and base-annotation visibility toggles, retired redundant live chrome readouts, and added silent quiescence sleep for settled automatic clocks (including periodic plugin state comparison).

## Active & upcoming

1. **Cross-platform desktop verification & signing**
   - Confirm native linking and packaging on Windows x86-64 (DX12 / MSVC) and macOS Apple Silicon (Metal). Exercise input, rendering, pacing, accessibility, audio and shutdown on native hardware.
   - Replace the pinned Rune host hooks for monitor refresh and redraw pacing when upstream provides public APIs.
   - Explore signed/notarized release artifacts where practical.
2. **Interactive schematic & routing ergonomics**
   - Bring deterministic auto-routing, layout and hierarchical extraction capabilities into interactive desktop workflows where appropriate.
   - Continue improving dense schematic readability, routing heuristics and simulation throughput on native `.lrs` workloads.
