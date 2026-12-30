# Architecture decision records

Record major architectural changes here. Number each record in sequence and use a descriptive lowercase kebab-case filename. Link the record from this index. When a decision changes, add a new record and link it from the superseded one so the original rationale remains available.

| ADR | Status | Decision |
| --- | --- | --- |
| [0001](0001-gpui-backend-migration.md) | Superseded by [ADR 0019](0019-rune-desktop-cutover.md) | Migrate the desktop to standalone GPUI in phases |
| [0002](0002-editor-core-extraction.md) | Accepted, implemented | Extract a GUI-free editor before replacing the desktop shell |
| [0003](0003-gpui-rendering-and-platform-architecture.md) | Partially superseded by [ADR 0019](0019-rune-desktop-cutover.md) | Pin GPUI 0.3.0, CPU export, Rust 1.100.0 and native platform crates |
| [0004](0004-desktop-project-preparation.md) | Accepted, implemented | Prepare project loads on a cancellable desktop worker |
| [0005](0005-wasmtime-only-abi4-plugin-runtime.md) | Superseded by [ADR 0014](0014-single-stable-engine-and-abi5.md) | Use Wasmtime and ABI 4 for all plugin hosts |
| [0006](0006-frame-pacing-and-performance.md) | Accepted | Pace snapshots and camera motion per window and retain ordered circuit ink |
| [0007](0007-headless-agent-v070-platform.md) | Accepted, implemented | Complete Agent phases 1–6 with shared templates, parallel simulation, native authoring and 64-lane combinational verification |
| [0008](0008-agent-native-authoring.md) | Accepted, implemented | Share geometry and connectivity for reproducible Agent authoring, routing, symbol layout and extraction |
| [0009](0009-stable-hierarchy-scheduling.md) | Accepted, implemented | Inline stateless Stable subcircuits and schedule remaining bridges in dependency order |
| [0010](0010-plugin-wall-clock-and-audio.md) | Accepted | Exchange explicit wall clock actions and state-derived audio commands through optional ABI 4 extensions |
| [0011](0011-low-zoom-rendering-script-sdk-and-routed-authoring.md) | Accepted, implemented | Optimize low-zoom rendering and provide schema exports, a managed Python SDK, deterministic layout, batch routing and automatic partitioning |
| [0012](0012-logisim-cli-reorganization-and-python-sdk.md) | Accepted, implemented | Rename to `logisim-cli`, adopt `clap` progressive help, remove MCP and embedded docs, and move circuit policies into typed Python scripts |
| [0013](0013-slew-render-extraction-and-headless-rendering.md) | Accepted, implemented | Extract pure-Rust `slew-render` and add standalone `tiny-skia` headless rendering and `slew-cli render` |
| [0014](0014-single-stable-engine-and-abi5.md) | Accepted, implemented | Use one Stable simulator across hosts, require plugin ABI 5 and reject retired preference fields |
| [0015](0015-gpu-batch-and-wgpu-backend.md) | Partially superseded by [ADR 0019](0019-rune-desktop-cutover.md) | Introduce `slew-render::gpu_batch`, retained by Rune, and the now-retired standalone wgpu backend |
| [0016](0016-multi-backend-shell-preparation.md) | Accepted, implemented | Extract the GUI-free `slew-app` runtime, ViewModels and input protocol and verify texture atlasing and live overlays |
| [0017](0017-shared-canvas-replay-and-workspace-dispatch.md) | Accepted, implemented | Share canvas atlas and replay planning, observe session snapshot revisions and route workspace actions across shells |
| [0018](0018-linux-rune-desktop-shell.md) | Superseded by [ADR 0019](0019-rune-desktop-cutover.md) | Verify the independent Linux Rune shell and record performance and resource baselines |
| [0019](0019-rune-desktop-cutover.md) | Accepted | Make Rune the sole desktop host, replay shared GPU batches and inject desktop audio into the simulation worker |
| [0020](0020-stationary-canvas.md) | Accepted | Retain stationary circuit frames and patch live ink between simulation snapshots |
| [0021](0021-cli-protocol-v2-and-explicit-sdk.md) | Accepted, implemented | Cut over to explicit CLI Protocol 2 and matching Python SDK contracts |
| [0022](0022-unified-libraries-and-portable-bundles.md) | Accepted, implemented | Unify circuit snapshots and Wasm dependencies and transfer them in portable bundles |
| [0023](0023-export-frame-and-render-policy.md) | Partially superseded by [ADR 0024](0024-live-image-preview.md) | Resolve document ink before caching and produce exact CPU export proofs |
| [0024](0024-live-image-preview.md) | Accepted | Replay the export frame on the GPU and encode only on request |
| [0025](0025-external-plugin-repositories-and-split.md) | Accepted, implemented | Distribute plugins from external repositories and pin official release assets |
| [0026](0026-staged-library-changes.md) | Accepted, implemented | Validate a library draft and commit project changes together |

Acceptance records a design choice. The [project README](../../README.md) describes the desktop users can run today.

## Template

```markdown
# NNNN — Decision title

## Status

Proposed, Accepted, Rejected, or Superseded by a linked record.

## Context

What problem, constraints and evidence motivate this change?

## Decision

What will change? Which contracts must remain stable?

## Consequences

What benefits, costs and risks follow? How can the change be rolled back?

## Verification

Which tests and observations establish success?
```
