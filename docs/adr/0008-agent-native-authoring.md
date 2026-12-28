# 0008 — Native project authoring in the headless Agent

## Status

Accepted, implemented for Phases 5A through 5C of the [Agent roadmap](0007-headless-agent-v070-platform.md).

[ADR 0021](0021-cli-protocol-v2-and-explicit-sdk.md) updates the CLI and SDK contracts. Earlier protocol examples are historical.

## Context

Building LumenSoC required a temporary project, several rounds of ID discovery and a second pass through the migration codec to stabilize document IDs. Scripts could read port positions but had no shared component bounds. Importing editor geometry into the Agent would introduce a dependency across two independent clients of core.

## Decision

Keep inclusive world bounds and locale-independent terminal names on the core component. The editor uses the same bounds for picking. The Agent exposes these values through `project_snapshot` while retaining existing netlist names.

Give a newly created session a native path with a canonical parent and no disk hash. It participates in normal worker admission and resolves Wasm dependencies from that parent. First save checks for an absent target or a caller-specified revision under the existing writer lock. Only successful publication establishes a disk baseline. Conversion keeps the original binding.

An optional seed replaces the session nonce for document ID derivation. The initial ID incorporates the main name. Later allocations include the edit context and respect all previously issued IDs. Each preview owns a fresh alias table with typed, circuit-scoped bindings. Aliases expire at the end of the patch.

Phase 5B keeps electrical net partitioning in core so the simulator and router share the same wire, terminal and tunnel rules. The simulator retains bit-level splitter aliases. A bounded Manhattan A* search tracks the incoming axis to distinguish a straight crossing from a bend. It grows a tree in endpoint order and plans the entire connection before assigning document IDs. An optional tunnel plan starts from the original partition if a leg fails. The Agent resolves aliases and names, applies the plan to the patch clone and reports surviving segments after normalization.

Phase 5C builds symbols directly from core artwork, with the anchor at the top left and bindings keyed by Pin identity. Explicit positions take precedence over automatic spacing. Refreshing a custom or restored interface preserves parent wire coordinates. A layout-only refresh skips wire normalization because a new port on a wire interior could otherwise split that segment.

Extraction runs on the same patch clone. Normalize the source at terminals and junctions, classify core nets, and use simulator bit aliases to identify indirect drives through splitters. Keep external terminals fixed while pruning unused branches. Move internal wiring with the selected components, generate directional Pins and route both sides with the existing router. An immediately following appearance operation sets the new instance geometry before the parent routes exist. Check the correspondence between old and new terminal groups on each sheet to detect splits and accidental contacts. Validate expanded hierarchy budgets after final segment normalization.

For example, send the following requests in one CLI session, substituting the returned session ID for `ID_FROM_CREATE`. The patch supplies only component positions.

```jsonl
{"tool":"project_create","arguments":{"path":"lights.lrs","id_seed":"lights/v1"}}
{"tool":"project_patch","arguments":{"session":"ID_FROM_CREATE","dry_run":false,"ops":[{"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,0]},{"op":"add_component","circuit":1,"kind":"NOT Gate","alias":"inv","position":[100,0]},{"op":"add_component","circuit":1,"kind":"LED","alias":"top","position":[200,-40]},{"op":"add_component","circuit":1,"kind":"LED","alias":"bottom","position":[200,40]},{"op":"connect_ports","circuit":1,"from":{"alias":"a","port":"io"},"to":{"alias":"inv","port":"in0"}},{"op":"connect_net","circuit":1,"endpoints":[{"alias":"inv","port":"out"},{"alias":"top","port":"in"},{"alias":"bottom","port":"in"}]}]}}
```

## Consequences

The native format stays unchanged. The same inputs and operation sequence can regenerate identical bytes. Editing a reopened file uses the existing session identity policy. A generator that changes its patch sequence may change IDs. A legal route may exceed the search window or budget. Callers can request tunnels or adjust placement after a `route_blocked` response. Changing an existing symbol may require the caller to reconnect wires. Extraction rejects cuts with incompatible widths, opposing drivers or a named tunnel group split between sheets. Moved items receive new identities in the definition. Removing these authoring tools would leave generated documents readable.

## Verification

Routing tests check body clearance, foreign contacts, clean crossings in simulator topology, fan-out and tunnel fallback. CLI and MCP build a full adder from the same seed, check all eight inputs before and after extracting a styled half adder and compare native bytes. Regression cases cover symbol reset and native round trips, branch retention across all four signal states, splitter direction, register ticks, blocked routing and atomic rollback. Core tests cover port uniqueness and containment for every component family. Agent tests cover first publication, unsaved conversion, deterministic previews, rollback, root checks and both transports. Rebuild [LumenSoC](../../examples/cli/lumenOS/README.md) twice, compare file digests, inspect dependency paths and run its boot and checkpoint workloads.
