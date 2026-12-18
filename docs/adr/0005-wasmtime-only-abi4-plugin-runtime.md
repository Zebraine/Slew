# 0005 — Use Wasmtime and ABI 4 for all plugin hosts

## Status

Accepted. Supersedes the plugin compatibility decision and two preference keys in [ADR 0001](0001-gpui-backend-migration.md).

## Context

The desktop and Agent could run the same project with different fuel accounting. A computation could finish on one host and fault on the other. Keeping alternate execution paths also required separate builds, settings, restart handling and duplicate release artifacts. During active development the project prioritizes one execution contract across hosts.

## Decision

Use Wasmtime 36.0.20 with Cranelift for every host. Require the single `logisim_abi4_wasmtime` ABI entry returning 4 and matching Describe metadata. Reject unsupported exports and declarations. The SDK emits this entry directly. Keep saved plugin identities, tool definitions and external paths independent of the runtime.

Validate the complete binary with an explicit wasmparser feature set before native compilation, including disk cache restores. Allow core Wasm32, mutable globals, sign extension, saturating conversions, multiple values, bulk memory and padded indirect call indices. Reject imports, multiple memories or tables, SIMD, threads, reference types, GC and memory64. Limit modules to 4 MiB, linear memory to 16 MiB, tables to 10,000 elements, requests to 10 million fuel units, messages to 256 KiB and explicit state to 64 KiB. For many simultaneous Agent sessions, reserve 16 MiB per memory with no additional growth reservation. Desktop and benchmark simulations retain Wasmtime’s default virtual reservation to avoid the extra per-access cost measured with compact reservations. Retain guard pages, bounds checks and traps on failed growth.

Preserve [background preparation](0004-desktop-project-preparation.md), at most six compiler threads, the Linux desktop’s private two-way disk cache and a 16-entry, 64 MiB process cache of immutable modules. The original Agent policy uses only memory reuse. [ADR 0007](0007-headless-agent-v070-platform.md) extends it with opt-in disk caching in Phase 3. Recheck source paths and definitions on every open. Never share guest state. Keep stable preflight fallback, paused event steps and fault handling separate from plugin admission.

Read v17 preferences, omitting `plugins.wasm_engine` and `simulation.mode` when saving. Keep Agent session modes independent of preferences.

## Consequences

Older binaries require a rebuild with the current SDK. Release archives ship one module per library. JIT compilation adds cold-start cost and requires native execution support. Virtual memory includes guards in addition to the guest reservation. A rollback must restore the matching host, SDK and bundled modules together.

## Verification

Run the [workspace checks](../../CONTRIBUTING.md), including malformed binaries, disabled proposals, resource limits, fault replay, cache corruption, collision and isolation tests. Compare four-state traces and throughput. Exercise 64 live plugin sessions, v17 preference upgrades, all six release modules, G16 and packaged Agent round trips. Check plugin projects and Simulation settings in a real desktop window.
