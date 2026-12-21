# 0001 — Migrate the desktop to standalone GPUI

## Status

Superseded by [ADR 0019](0019-rune-desktop-cutover.md). The GPUI migration was completed in Phase 6.

The [desktop host](https://github.com/Zebraine/slew/tree/v0.7.3/apps/logisim-desktop) used the standalone GPUI [workbench](https://github.com/Zebraine/slew/tree/v0.7.3/crates/logisim-ui). Phase 5 switched the host. Phase 6 removed the old adapter, promoted the GPUI crate to `logisim-ui` and retained the [shared editor](../../crates/slew-editor/). The roadmap below records the original sequence. See [ADR 0003](0003-gpui-rendering-and-platform-architecture.md) for platform verification limits.

## Context

At the start of the migration the desktop used `eframe` and `egui`. Its workbench combined a zoomable circuit canvas, dense inspectors, keyboard commands and live simulation feedback. Editing and rendering shared framework types in `logisim-ui`. Replacing the whole workbench at once would make changes to circuit behavior hard to distinguish from changes to input handling or painting.

Only `apps/logisim-desktop` and `crates/logisim-ui` depended on the GUI in the starting workspace. The Agent, file codecs, simulator and plugin tools also run without a window. Those entry points must keep working throughout the migration.

## Decision

Use standalone `gpui` 0.3.x for the desktop. Build compact engineering widgets in this project for the catalogue, property grid, controls and dialogs. Keep the existing workbench regions and keyboard workflows. Exclude third-party widget libraries such as `gpui-kit`. Pin the selected GPUI version and review its dependencies and licenses. If standalone GPUI 0.3 requires newer Rust, raise the pin in `rust-toolchain.toml` and align the workspace minimum, lockfile, CI and build instructions as needed. The starting pin is 1.99.0.

Extract the [GUI-free editor](0002-editor-core-extraction.md) before building the replacement frontend. Keep egui usable as the behavior baseline until the new shell passes the same workflows.

### Contracts to preserve

- Keep all 17 existing GUI-free packages independent of both frameworks, including transitive dependencies. These are `logisim-core`, `logisim-sim`, `logisim-file`, `logisim-preferences`, `logisim-agent`, `logisim-bench`, `logisim-examples`, `logisim-plugin-api`, `logisim-plugin`, `logisim-plugin-sdk`, `logisim-course` and the six bundled plugin crates (course, TTL, combinational TTL, sequential TTL, input and display).
- Preserve v17 preferences, shortcut identifiers, both languages, host-local settings, recovery and the Agent's settings contract. Continue to read and write native `.lrs` v1 and the frozen legacy `.circ` subset.
- [ADR 0005](0005-wasmtime-only-abi4-plugin-runtime.md) supersedes the original two-runtime and archived-module retention requirements and retires two preference keys. Keep external modules, private Linux caching and the GUI-free boundary.
- Keep simulation on its own thread with ordered commands and versioned snapshots at up to 60 Hz. Reject stale snapshots, preserve every step and clock edge, and join the worker at shutdown. Preserve per-instance state and the existing propagation, fault and reset semantics.

### Roadmap

| Phase | Work | Evidence before proceeding |
| --- | --- | --- |
| Phase 0 | Record decisions, capture the current behavior and test standalone GPUI feasibility in isolation. | Document toolchain and platform constraints, baseline checks and unresolved risks. |
| Phase 1 | Extract `logisim-editor` incrementally under egui. | Existing editor and interaction tests pass through the adapter. The editor builds headlessly. |
| Phase 2 | Build the GPUI window, workbench regions, focus model and compact widget primitives. | Verify keyboard navigation, scaling, themes and both languages in a real window. |
| Phase 3 | Connect the shared canvas scene, viewport and editing gestures to GPUI. | Compare selection, routing, undo, zoom, labels and live signal overlays on the same circuits. |
| Phase 4 | Connect inspectors, appearance editing, dialogs, file and library workflows, plugins, settings and simulation controls. | Exercise editing through save, reopen, recovery and simulation in both shells. |
| Phase 5 | Qualify parity, performance and release packaging on supported platforms. | Record regressions, compare representative circuits against the baseline and verify the packaged Agent and desktop. |
| Phase 6 | Switch the default desktop to GPUI and retire egui/eframe after acceptance. | Recheck dependency boundaries, builds, tests, archives and documentation after removal. |

## Consequences

Both adapters need maintenance during the transition. Custom widgets also make the project responsible for focus, input methods, text selection, clipping and accessibility. A shared editor lets the existing desktop continue shipping if the GPUI build, rendering or interaction checks fail. Defer the switch until those failures are resolved.

## Verification

Follow the [workspace and release checks](../../CONTRIBUTING.md) at each relevant phase. Inspect Cargo dependency trees for GUI leakage. Run the existing tests and exercise the [example circuits](../../examples/) in real windows, covering four-state signals, single steps, clock edges, plugin faults, saving and recovery. Confirm a v17 configuration survives opening and saving in both shells. Compare packaged module inventories and the desktop engine report, and replay the Agent showcase. Record which platforms were actually exercised.
