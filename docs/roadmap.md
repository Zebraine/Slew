# Roadmap

[Docs index](README.md) · [Project README](../README.md) · [Architecture decisions](adr/README.md)

The [architecture decision records](adr/README.md) describe the design choices behind each milestone and retain the names used at the time.

## Completed milestones

- **`v0.6.x` — Standalone GPUI desktop & performance foundation** ([ADR 0001](adr/0001-gpui-backend-migration.md)–[ADR 0006](adr/0006-frame-pacing-and-performance.md))
  - Extracted the GUI-free `slew-editor` crate and replaced the early `egui` frontend with standalone GPUI 0.3.
  - Added cancellable background project loading, per-window frame pacing (`60 Hz` / `120 Hz` / `VSync`), six built-in themes with per-mode custom color overrides, interactive PNG export preview and runtime cache reclamation.
  - Standardized on Wasmtime for plugins and native `.lrs` v1 for examples.
- **`v0.7.0`–`v0.7.2` — Headless simulation, authoring & Wasm peripherals** ([ADR 0007](adr/0007-headless-agent-v070-platform.md)–[ADR 0010](adr/0010-plugin-wall-clock-and-audio.md))
  - Added shared compiled templates, checkpoints/forks, multi-core parallel simulation batches, memory governance, Stable acyclic subcircuit inlining, 64-way bit-sliced combinational verification (`truth-table` and `equiv`) and the [LumenOS 1.0](../examples/cli/lumenOS/README.md) showcase.
  - Added optional `wall_clock` and `audio` v1 extensions with live desktop UTC sync and lazy PCM playback.
- **`v0.7.3` — Low-zoom rendering, CLI reorganization & Python SDK** ([ADRs 0011 and 0012](adr/README.md))
  - Optimized low-zoom dense canvas rendering in `slew-ui` and `slew-editor`.
  - Added deterministic layered layout (`layout_circuit`), congestion-aware batch routing (`route_nets`) with hybrid tunnel policies, schematic metrics and atomic hierarchical partitioning (`auto_partition`).
  - Reorganized headless tooling into a seven-group `clap` CLI (`slew-cli`), removed MCP and embedded documentation generation, moved circuit policies into the strongly-typed `slew` Python SDK with LSP-ready `.pyi` exports, and added the zero-tunnel hierarchical [interrupt pipeline](../examples/cli/pipeline-interrupt/README.md) showcase.
- **Slew branding and codebase rename**
  - Introduced the [Slew logo](../assets/logo.svg), bilingual READMEs and [user guides](README.md).
  - Renamed workspace crates, the desktop (`slew` or `Slew.app`), the CLI (`slew-cli`), the Python module (`slew`) and release archives (`slew-v<version>-<target>`).
  - Rebuilt the seven [Wasm plugins](plugins.md) with `slew_` exports and `org.slew.*` IDs. Regenerated native [examples](../examples/cli/README.md) with the `slew-project` payload tag.
- **Headless PNG rendering** ([ADR 0013](adr/0013-slew-render-extraction-and-headless-rendering.md))
  - Extracted scene recording, text, raster caches and CPU export into `slew-render`, shared with the GPUI desktop.
  - Added `slew-cli render`, `project_render` and Python `project.render()` for native circuits, custom appearances and live simulation frames with Wasm displays.
- **Shared Stable simulation and plugin ABI 5** ([ADR 0014](adr/0014-single-stable-engine-and-abi5.md))
  - Extended Stable to every built-in component, including level-triggered elements. Width mismatches stay local to each net and feedback is bounded by the propagation limit.
  - Rebuilt all seven Wasm modules with the `slew_abi5` export and mandatory `StableContract` responses, preserving saved tool definitions.
  - Unified simulation across the desktop, CLI, Python SDK and benchmarks. Removed desktop batch stepping, runtime selectors and obsolete preference handling.
- **Standalone GPU rendering** ([ADR 0015](adr/0015-gpu-batch-and-wgpu-backend.md)) — Added the backend-independent `slew-render::gpu_batch` IR and `slew-render-wgpu` with borrowed host resources, Vulkan pixel comparisons and low-zoom benchmarks. The desktop continues to use GPUI.
- **Multi-backend shell preparation** ([ADR 0016](adr/0016-multi-backend-shell-preparation.md))
  - Moved desktop services, workbench state and the session controller into GUI-free `slew-app`.
  - Added a dynamic texture atlas, shared device cache and adjacent quad batching to the standalone `slew-render-wgpu` backend. Verified Vulkan parity for live rendering and editing overlays.
  - Moved inspector and dialog ViewModels, menu and toolbar descriptors, and canvas input, hover and IME handling into `slew-app`. The production shell continues to use GPUI.
- **Linux Rune desktop shell** ([ADR 0017](adr/0017-shared-canvas-replay-and-workspace-dispatch.md), [ADR 0018](adr/0018-linux-rune-desktop-shell.md))
  - Completed Linux feature and workbench layout parity in the [standalone Rune workspace](../apps/slew-rune/README.md). The shell shares canvas replay, editor commands and simulation services, with monitor-bounded camera updates and an optional Performance Overlay.
  - Verified Wayland, Xwayland, fractional scaling, AT-SPI, PCM playback and repeated project and circuit changes. GPUI 0.3 remains the default production desktop.

## Active & upcoming

1. **Cross-platform desktop verification & signing**
   - Verify native Windows x86-64 (D3D11 / MSVC) and macOS Apple Silicon (Metal) desktop UI, audio output and packaging interactively.
   - Before considering a switch to Rune, verify it on native Windows DX12 and macOS Metal hardware and adopt a public Rune monitor refresh-rate API.
   - Explore signed/notarized release artifacts where practical.
2. **Interactive schematic & routing ergonomics**
   - Bring deterministic auto-routing, layout and hierarchical extraction capabilities into interactive desktop workflows where appropriate.
   - Continue improving dense schematic readability, routing heuristics and simulation throughput on native `.lrs` workloads.
