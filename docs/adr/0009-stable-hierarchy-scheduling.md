# 0009 — Stable hierarchy scheduling

## Status

Accepted, implemented for [Phase 6B](0007-headless-agent-v070-platform.md).

## Context

Gathering all bridge values after every instance runs adds whole-design passes for each level a signal crosses. A single parent can both feed and consume its child through independent ports. Sorting instances by tree depth cannot order those paths or distinguish register feedback from combinational cycles.

## Decision

Compile one schedule per root in `CompiledTemplate`. Preserve the original definition plans and check the full graph of raw drivers, including RAM read dependencies, declared plugin dependencies and directional bridges. Reject width mismatches and combinational cycles at preflight. State sampling remains simultaneous after convergence.

Select children bottom up. Every pin must match the instance interface, every output bit must have a source or pull, and all descendants must qualify. Admit pure expression nodes, wires, splitters, tunnels, resistors, pins, text and probes. Keep state, clocks, interaction, displays, plugins and RAM outside the expansion. A three-state input with a pin pull can retain its initial X until the first change and therefore also stays on a bridge. Limit each parent to 16 levels and 32,768 units of expansion, charging each hidden instance, raw driver and interface pin. Excess children retain their ordinary runtime.

Lower the selected nodes in driver order through the existing four-state compiler. Resolve both sides of each interface separately. Direct reads can share slots, while distinct parent drives retain separate change notifications. Hidden slots feed the same incremental evaluator without entering the parent's network. Order active visits by the number of remaining bridge crossings on the longest dependency path. Forward outgoing changes immediately and revisit an instance when a later input requires it. RAM and plugin reads can publish pending drives before forwarding. Further pending work retains the cooperative convergence budget.

Keep every path addressable. A per-runtime cache projects a requested child's raw drives from evaluator slots and reconstructs its canonical network resolution. Exclusive access at the next pass invalidates the cache. Descendant diagnostics, checkpoints and rollback snapshots use this same path. Event handoff and topology edits first restore canonical child simulators. The document and shared template contain no mutable signals.

## Consequences

Pure children need no separate Stable evaluator, dense scheduler or bridge propagation. The template stores additional instructions and slot mappings. Inspecting all nested paths on every tick pays the cost of materializing all their nets. Stable pass counts can decrease. Event stepping retains the original instance and bridge topology. Removing a child from selection restores bridge evaluation without changing its document or path.

## Verification

Compare nested Stable, forced-bridge Stable and Event signals and diagnostics across four-state buses, splitters, pulls, conflicting drivers and ROMs. Exercise independent and cyclic paths, RAM reads, shared outputs, expansion limits, lazy views, checkpoints, edits and Event handoff. Compare full hierarchy traces and pinned release throughput on native course, game and LumenOS projects.
