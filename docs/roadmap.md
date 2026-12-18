# Roadmap

[Docs index](README.md) · [Project README](../README.md) · [Architecture decisions](adr/README.md)

This roadmap tracks completed milestones and remaining planned work as the project transitions under the **Slew** name. Detailed historical decisions are archived in [`docs/adr/`](adr/README.md).

## Completed milestones

- **`v0.6.x` — Standalone GPUI desktop & performance foundation** ([ADR 0001](adr/0001-gpui-backend-migration.md)–[ADR 0006](adr/0006-frame-pacing-and-performance.md))
  - Extracted the GUI-free `logisim-editor` crate and replaced the early `egui` frontend with standalone GPUI 0.3.
  - Added cancellable background project loading, per-window frame pacing (`60 Hz` / `120 Hz` / `VSync`), six built-in themes with per-mode custom color overrides, interactive PNG export preview and runtime cache reclamation.
  - Standardized on Wasmtime + ABI 4 plugins exclusively and native `.lrs` v1 examples.
- **`v0.7.0`–`v0.7.2` — Headless simulation, authoring & ABI 4 peripherals** ([ADR 0007](adr/0007-headless-agent-v070-platform.md)–[ADR 0010](adr/0010-plugin-wall-clock-and-audio.md))
  - Added shared compiled templates, checkpoints/forks, multi-core parallel simulation batches, memory governance, Stable acyclic subcircuit inlining, 64-way bit-sliced combinational verification (`truth-table` and `equiv`) and the [LumenOS 1.0](../examples/cli/lumenOS/README.md) showcase.
  - Added optional ABI 4 `wall_clock` and `audio` v1 extensions with live desktop UTC sync and lazy PCM playback.
- **`v0.7.3` — Low-zoom rendering, `logisim-cli` reorganization & Python SDK** ([ADR 0011](adr/0011-low-zoom-rendering-script-sdk-and-routed-authoring.md), [ADR 0012](adr/0012-logisim-cli-reorganization-and-python-sdk.md))
  - Optimized low-zoom dense canvas rendering in `logisim-ui` and `logisim-editor`.
  - Added deterministic layered layout (`layout_circuit`), congestion-aware batch routing (`route_nets`) with hybrid tunnel policies, schematic metrics and atomic hierarchical partitioning (`auto_partition`).
  - Reorganized headless tooling into a seven-group `clap` CLI (`logisim-cli`), removed MCP and embedded documentation generation, moved circuit policies into the strongly-typed `logisim_cli` Python SDK with LSP-ready `.pyi` exports, and added the zero-tunnel hierarchical [interrupt pipeline](../examples/cli/pipeline-interrupt/README.md) showcase.

## Active & upcoming

1. **Slew brand & codebase rename**
   - **Done (current step)**: SVG logo (`assets/logo.svg`), streamlined bilingual READMEs with acknowledgements, and reorganized documentation under `docs/`.
   - **Planned**: Rename workspace crates, binaries (`logisim-rs` / `logisim-cli` → `slew` / `slew-cli`), Python module (`logisim_cli` → `slew`), application bundle metadata, and release artifact names in a dedicated follow-up migration once the docs and branding pass review.
2. **Cross-platform desktop verification & signing**
   - Verify native Windows x86-64 (D3D11 / MSVC) and macOS Apple Silicon (Metal) desktop UI, audio output and packaging interactively.
   - Explore signed/notarized release artifacts where practical.
3. **Interactive schematic & routing ergonomics**
   - Bring deterministic auto-routing, layout and hierarchical extraction capabilities into interactive desktop workflows where appropriate.
   - Continue improving dense schematic readability, routing heuristics and simulation throughput on native `.lrs` workloads.
