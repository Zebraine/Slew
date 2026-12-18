# Slew Documentation

[Project README](../README.md) · [简体中文 README](../README.zh-CN.md)

Slew (formerly `logisim-rs`) provides a GPUI desktop workbench and a scriptable headless CLI sharing the same Rust circuit, simulation, file and Wasm plugin core.

## Guides

| Document | Covers |
| --- | --- |
| [Desktop workbench](desktop.md) | First circuit, keyboard shortcuts, Stable simulation, frame pacing, themes and custom colors, preferences and PNG export. |
| [Headless CLI](cli.md) | Command groups, host options, Wasmtime cache, declarative tests and the stateful JSON protocol. |
| [Python SDK](python-sdk.md) | Typed authoring with `logisim_cli`, LSP `.pyi` setup, script-owned routing/layout/partition policies and simulation verification. |
| [Wasm plugins](plugins.md) | ABI 4 loading, dependency resolution, resource/fuel limits, Lumen I/O peripherals and Wasmtime module caching. |
| [Project formats](formats.md) | Native `.lrs` v1 binary CBOR contract, frozen legacy `.circ` XML support, saving, recovery and conversion. |
| [Roadmap](roadmap.md) | Completed milestones and upcoming work for Slew. |

## Architecture & Development

- [Architecture Decision Records (ADRs)](adr/README.md) — recorded design decisions (`0001`–`0012`).
- [Examples showcase](../examples/cli/README.md) — [Interrupt pipeline](../examples/cli/pipeline-interrupt/README.md), [LumenOS 1.0](../examples/cli/lumenOS/README.md), course CPUs and G16 games.
- [Contributing](../CONTRIBUTING.md) — toolchain checks, plugin checkers, benchmarks and release packaging (repository).
- [Project rules](../AGENTS.md) — architectural boundaries and collaboration constraints (repository).
