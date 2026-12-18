# 0008 — Native project authoring in the headless Agent

## Status

Accepted, implemented for Phase 5A of the [Agent roadmap](0007-headless-agent-v070-platform.md).

## Context

Building LumenSoC required a temporary project, several rounds of ID discovery and a second pass through the migration codec to stabilize document IDs. Scripts could read port positions but had no shared component bounds. Importing editor geometry into the Agent would introduce a dependency across two independent clients of core.

## Decision

Keep inclusive world bounds and locale-independent terminal names on the core component. The editor uses the same bounds for picking. The Agent exposes these values through `project_snapshot` while retaining existing netlist names.

Give a newly created session a native path with a canonical parent and no disk hash. It participates in normal worker admission and resolves Wasm dependencies from that parent. First save checks for an absent target or a caller-specified revision under the existing writer lock. Only successful publication establishes a disk baseline. Conversion keeps the original binding.

An optional seed replaces the session nonce for document ID derivation. The initial ID incorporates the main name. Later allocations include the edit context and respect all previously issued IDs. Each preview owns a fresh alias table with typed, circuit-scoped bindings. Aliases expire at the end of the patch.

## Consequences

The native format stays unchanged. The same inputs and operation sequence can regenerate identical bytes. Editing a reopened file uses the existing session identity policy. A generator that changes its patch sequence may change IDs. Removing these authoring tools would leave generated documents readable.

## Verification

Core tests cover port uniqueness and containment for every component family. Agent tests cover first publication, unsaved conversion, deterministic previews, rollback, root checks and both transports. Rebuild [LumenSoC](../../examples/agent/lumenOS/README.md) twice, compare file digests, inspect dependency paths and run its boot and checkpoint workloads.
