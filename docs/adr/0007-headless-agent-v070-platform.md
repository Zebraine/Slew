# 0007 — Headless `logisim-agent` v0.7.0 platform roadmap

## Status

Accepted, implemented. Phases 1–6 are complete. Phases 1–4 are implemented for `v0.7.0`. The `v0.7.x` work adds [native authoring](0008-agent-native-authoring.md), headless plugin execution, [Stable hierarchy scheduling](0009-stable-hierarchy-scheduling.md) and [combinational verification](../cli.md#simulation-and-combinational-checks).

[ADR 0021](0021-cli-protocol-v2-and-explicit-sdk.md) updates the CLI and SDK contracts. Earlier protocol examples are historical.

## Context

`logisim-agent` originally provided 20 JSON CLI and MCP operations with per-session thread isolation in MCP (up to 64 sessions) and a shared process-level `ModuleMemoryCache` for Wasmtime ABI 4 modules. Four structural limits restrict both LLM agent workflows and headless simulation throughput:

1. **Per-tick IPC and JSON overhead**: Running long clock sequences requires one request per tick, each serializing the entire root circuit state into JSON.
2. **Shallow observability and rigid addressing**: `simulation_state` inspects only the root circuit (`path: []`), requires numeric IDs or persistent UUIDs instead of labels or hierarchy paths, cannot read/write runtime RAM or load `.hex` images during a session, and `project_snapshot` requires inferring connectivity from raw canvas coordinates.
3. **Duplicated compilation across concurrent runs**: Multiple sessions over the same `.lrs` project independently parse, validate and compile Stable plans; CLI sessions execute strictly sequentially and do not reuse the Linux private Wasmtime disk cache.
4. **Unused simulation capacity**: Multi-core vector/firmware batch execution, fast state checkpoint/fork, headless plugin graphics elision, and bit-sliced combinational verification remain unexploited.

## Decision

The first four phases improve Agent usability and throughput in `v0.7.0`. Phases 5 and 6 extend authoring, simulation and verification in `v0.7.x`.

### v0.7.0 Scope (Phases 1–4)

1. **Phase 1 — Tight-loop execution & deep observability**:
   - `simulation_run`: execute up to `max_ticks` / `max_steps` inside a single tight Rust loop with declarative `until` stop predicates and `watch` signal filtering.
   - Semantic target resolution by component label and subcircuit hierarchy path (with structured disambiguation errors on ambiguity).
   - Nested subcircuit signal observation (`path`) and runtime RAM/ROM word/range reads, writes and `.hex` image loading without mutating saved project files.
2. **Phase 2 — Circuit comprehension, diagnostics & declarative testing**:
   - `project_netlist` logical connectivity summary (nets, named ports, widths, clock domains, hierarchy tree).
   - `project_check` static electrical rule diagnostics (floating inputs, width mismatches, multi-driver conflicts, unpulled tri-state buses, combinational loops, missing plugins).
   - Declarative `simulation_test` (and CLI `test` runner) with timed vectors, four-state assertions, failure trace context, direct non-main subcircuit harnesses, and bounded IEEE 1364 `.vcd` waveform export.
3. **Phase 3 — Shared immutable compilation cache, checkpoint/fork & CLI disk cache**:
   - Split immutable `Arc<CompiledTemplate>` (topology, direct-net tables, combinational expression programs, bridge templates, read-only ROM pages) from lightweight mutable per-instance runtime state in `logisim-sim`.
   - In-memory `checkpoint`, `restore` and `fork` for settled simulation sessions sharing compiled templates.
   - Opt-in Linux private Wasmtime disk cache (`0700`/`0600`) for short-lived `logisim-agent` CLI invocations.
4. **Phase 4 — Multi-core parallel batch execution & memory governance**:
   - `simulation_batch` multi-core fan-out across test cases, `.hex` images or forked branches sharing `Arc<CompiledTemplate>` and `ModuleMemoryCache`.
   - Parallel execution in `logisim-agent cli` and `logisim-agent test --jobs N`.
   - Process-wide resident memory budget governance across concurrent sessions, forks, RAM buffers and Wasmtime stores with explicit admission rejection.

The session router owns each live simulator on one thread. Parallel CLI dispatch limits active commands, preserves each session’s order and buffers completed replies until all earlier lines have been written. A batch validates paths and checkpoint handles and resolves shared templates before distributing cases to scoped workers. Outputs retain their input indices. Each case owns its runtime and Wasmtime stores.

A host-configured budget defaults to 512 MiB. Shared source and template allocations retain their leases while referenced. Private runtimes, checkpoints, batch cases and VCD buffers hold separate leases. Admission retries after evicting idle cache entries. The budget is an estimate of resident allocations and excludes virtual address reservations.

### v0.7.x scope (Phases 5–6)

5. **Phase 5 — LLM circuit authoring ergonomics**: `connect_ports` collision-aware Manhattan auto-routing and structured subcircuit interface/extraction helpers.
6. **Phase 6A — Headless plugin execution (complete)**. The Agent and simulator benchmarks skip raster rendering. Stable skips output evaluation for tools with no electrical outputs and caches the rest by electrical dependencies. All sampling, state commits and actions still run under the existing contract. Checkpoints preserve the mode. Returning to visual mode invalidates the output cache.
7. **Phase 6B — Stable hierarchy scheduling (complete)**. The shared template inlines bounded, stateless acyclic subcircuits into the nearest active ancestor's expression program. A driver-level topological schedule forwards remaining bridges during the pass. Immutable child views, diagnostics, checkpoints and Event handoff resolve internal nets from the committed expression slots. [ADR 0009](0009-stable-hierarchy-scheduling.md) specifies eligibility and observability.
8. **Phase 6C — Combinational verification (complete)**. `simulation_truth_table` and `circuit_equivalence` share the validated Stable template and reuse its driver ordering to flatten acyclic pure hierarchies. Safe Rust represents each bus bit with three `u64` planes for ones, unknowns and errors. Each lane is an independent stimulus. The interpreter resolves raw drivers before applying pulls and invokes the existing scalar operation for less common kernels. A combined difference mask identifies the first mismatching lane without decoding matching outputs.

Verification is read-only. It runs against document definitions, with no guest execution or live runtime state. The host checks the second project against its root and admits shared compilations and private buffers under the process budget. Enumerate up to 4,096 table rows or supply explicit vectors. For equivalence, exhaust binary assignments through 16 free bits and sample wider inputs deterministically. Both modes add four-state corners by default. Only the binary subspace is exhaustive.

In ABI 4, `StableContract.no_graphics` defaults to false. Only opted-in LSF1 v1 tools receive request bit 0 on headless `Outputs`. They must return identical four-state signals and empty graphics. Transition requests retain zero flags. The host validates ordinary JSON and legacy frame responses before discarding graphics. Desktop simulation stays visual by default.

### Stable Contracts

- Keep `logisim-agent` and all 18 headless crates GUI-free and build release `logisim-agent` separately from GPUI so `serde_json/preserve_order` never alters Agent JSON key ordering.
- Maintain `#![forbid(unsafe_code)]`, Wasmtime + ABI 4 exclusivity, native `.lrs` focus, exact four-state semantics (`0`/`1`/`X`/`E`), `--root` path containment, and atomic save/lock protocols.
- Preserve existing CLI/MCP operations and response envelopes as the catalog expands to 33 tools.

## Consequences

- Phase 1 delivers an immediate 10×–100× end-to-end speedup for multi-tick LLM sessions and cuts JSON token payloads by over 95% via `watch` filtering.
- Separating `Arc<CompiledTemplate>` in Phase 3 cleanly unifies single-session checkpoint/fork with Phase 4's multi-core batch runner without duplicating compilation memory.
- Keeping Phases 5–6 in `v0.7.x` prevents auto-routing heuristics and ABI extensions from delaying the core `v0.7.0` verification and multi-core platform.

## Verification

Verify each phase with targeted unit, CLI and MCP integration tests in `logisim-agent`, `logisim-sim` and `logisim-file` (keeping the standalone `cargo test -p logisim-agent -p logisim-file` gate green), four-state parity against existing single-step/single-tick traces on native `.lrs` course and game circuits, bounded resource/error checks, and paired before/after throughput and RSS measurements for Phases 1, 3 and 4.

Compare all four output states against `ProjectSimulator::settle_compiled()` on full and partial batches. Verify flat and extracted hierarchies, exact counterexamples, isolated sessions and root containment through CLI and MCP. Measure 65,536-vector release comparisons on an adder pair and a LumenSoC combinational definition against scalar Stable evaluation.
