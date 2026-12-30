# Slew Documentation

[Project README](../README.md) · [Simplified Chinese README](../README.zh-CN.md)

Slew’s Rune desktop workbench and scriptable headless CLI share the same Rust circuit, simulation, file and Wasm plugin core.

## Guides

| Document | Covers |
| --- | --- |
| [Desktop workbench](desktop.md) | First circuit, keyboard shortcuts, [libraries](desktop.md#libraries), Stable simulation, frame pacing, [Performance Overlay](desktop.md#performance-overlay), themes, preferences and PNG export. |
| [Headless CLI](cli.md) | Command groups, host options, Wasmtime cache, declarative tests and the stateful JSON protocol. |
| [Python SDK](python-sdk.md) | Typed authoring with `slew`, LSP `.pyi` setup, script-owned routing/layout/partition policies and simulation verification. |
| [Wasm plugins](plugins.md) | ABI 5 loading and Stable contracts, dependency resolution, resource/fuel limits, Lumen I/O peripherals and Wasmtime module caching. |
| [Project formats](formats.md) | Native `.lrs` v1/v2/v3 CBOR, [portable `.lrsb` bundles](formats.md#portable-bundles), `.circ` XML support, saving, recovery and conversion. |
| [Roadmap](roadmap.md) | Completed milestones and upcoming work for Slew. |

## Architecture & Development

- [Architecture decision records](https://github.com/Zebraine/slew/blob/main/docs/adr/README.md) — design history through unified libraries and portable bundles (ADR 0022).
- [Example guide](../examples/README.md) — [Interrupt pipeline](../examples/pipeline-interrupt.lrs), [LumenOS 1.0](../examples/README.md#boards), course CPUs, G16 games and Python SDK rebuilds.
- [Contributing](https://github.com/Zebraine/slew/blob/main/CONTRIBUTING.md) — toolchain checks, native Linux probes, plugin checkers, benchmarks and release packaging.
- [Project rules](https://github.com/Zebraine/slew/blob/main/AGENTS.md) — architectural boundaries and collaboration constraints.
