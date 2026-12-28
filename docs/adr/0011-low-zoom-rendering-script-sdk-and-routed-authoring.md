# 0011 — Low-Zoom Dense Canvas Rendering, Script SDK and Configurable Auto-Routing

## Status

Accepted, implemented

[ADR 0021](0021-cli-protocol-v2-and-explicit-sdk.md) updates the CLI and SDK contracts. Earlier protocol examples are historical.

## Context

The tunnel-free rebuild of `examples/agent/pipeline-interrupt/pipeline-interrupt.lrs` (649 non-tunnel components and 3,200 normalized wire segments on the main sheet) exposed four coupled bottlenecks across the desktop renderer and headless authoring stack:

1. **Low-zoom dense wire stutter**: At low zoom (including Fit view), viewport culling admits thousands of wire segments, hundreds of junction markers, and hundreds of components in a single frame. `logisim-ui`'s `wire_run` splits every segment through 2D subpixel `coverage()` into up to nine GPUI quads per segment, turning 3,200 segments into tens of thousands of quads every frame, while hundreds of tiny junction markers emit individual image stamps.
2. **Script authoring boilerplate and schema drift**: Python builders (`build_lumen_soc.py`, `build_pipeline_interrupt.py`) repeat subprocess framing, JSONL plumbing, session lifecycle, and hand-copied tool schemas. Tool documentation in `docs/agent.md` can drift from Rust request types unless generated or validated from a single source of truth.
3. **Single-pass router and all-or-nothing tunneling**: `logisim-core::routing` runs a single sequential pass with no congestion negotiation, no post-route collinear simplification, and no selective thresholds. Authors face an extreme choice between hundreds of manual tunnels or thousands of long cross-sheet wires.
4. **Manual floor-planning in external scripts**: Large sheets still require hundreds of lines of ad-hoc coordinate placement in Python instead of reusable layout and hierarchical partitioning primitives.

## Decision

Deliver four coordinated phases while preserving all existing crate boundaries (`logisim-core` and all 18 headless crates remain GUI-free and `#![forbid(unsafe_code)]`; `logisim-agent` stays standalone from GPUI):

1. **Phase 1 — Low-zoom dense canvas rendering (`logisim-ui` & `logisim-editor`)**:
   - Optimize dense wire submission (viewport clipping, reduced quad amplification, and bounded cached/composited dense wire layers for steady/moving low-zoom views while preserving settled-frame sharpness and live signal coloring).
   - Apply low-zoom LOD for tiny junction markers and unreadable sub-threshold labels without hiding large section headers or affecting CPU PNG export fidelity.
   - Verify frame pacing and low-zoom interactivity on `examples/agent/pipeline-interrupt/pipeline-interrupt.lrs` alongside existing course and LumenOS circuits.

2. **Phase 2 — Canonical API schema & managed Python script host (`logisim-agent`)**:
   - Add `logisim-agent schema --format json|markdown|python-stubs` generated from the single-source Rust tool/parameter registry, keeping `docs/agent.md` synchronized and verifiable in tests.
   - Add `logisim-agent script run <script.py>` (Option A: supervised host `python3` execution with zero embedded CPython/PyO3 dependencies) plus `logisim-agent sdk python` to emit/inject the stdlib-only typed `logisim_agent` Python SDK.
   - Forward structured authoring/routing policy flags (`--tunnel-policy`, `--max-wire-span`, `--max-crossings`, `--max-fanout-direct`, `--auto-subcircuits`, `--output`, `--wasm-cache`, `--timeout`) cleanly into the managed script session.

3. **Phase 3 — Congestion-aware routing, hybrid tunnels & auto-subcircuits (`logisim-core` & `logisim-agent`)**:
   - Upgrade `logisim-core::routing` with bounded multi-pass congestion-aware rip-up/reroute, trunk-and-branch bus awareness, and post-route collinear segment merging / redundant bend cleanup.
   - Add `route_nets` to `project_patch` (batch routing under a configurable `RoutingPolicy`: `tunnel_policy: never | global_only | congested | auto`, `max_wire_span`, `max_crossings`, `max_fanout_direct`, crossing/turn weights, congestion passes) and `project_metrics` (wire count, total Manhattan length, crossing count, tunnel count, max span, top longest nets).
   - Add `auto_partition` to `project_patch` with an `auto_subcircuits` policy built atop atomic `extract_subcircuit` and `set_appearance` to extract cohesive dense clusters into labeled subcircuits under bounded component/port budgets.

4. **Phase 4 — Reusable layout engine & multi-policy `pipeline-interrupt` showcase**:
   - Add a reusable `layout_circuit` primitive (topological/staged flow placement, adjacent single-fanout constants, reserved horizontal/vertical routing corridors, collision-free bounds).
   - Upgrade `examples/agent/pipeline-interrupt/build_pipeline_interrupt.py` to run through `logisim-agent script run` with the typed `logisim_agent` SDK and selectable authoring presets (`zero-tunnels`, `balanced-tunnels`, `hierarchical`), preserving full combinational and Stable simulation equivalence against `examples/course/pipeline-interrupt.lrs`.

### Phase 1 implementation

Below 75% zoom the live canvas clips solid orthogonal runs in display-list order. Runs of at least 128 segments can use one device-pixel image. The upload limit is 512 pixels per segment at rest and 320 in motion, when snapping end caps makes quads cheaper. Dashes, clips, retained bodies and other operations break runs. Exact segment rectangles and colors, camera, clip, scale, theme and geometry generation govern reuse. Replacements and resets release textures through `ImageDrops`.

This updates [ADR 0006](0006-frame-pacing-and-performance.md). Low zoom reserves up to 16 MiB for bodies and 23 MiB for wire images, keys and reusable pixels within 112 MiB per sink. Normal zoom retains the original 32 MiB body allowance. Fit stops at 20%. Wheel steps that land one representable float above a low zoom level reuse its tiles. The editor caches port positions and refreshes measured bounds after zoom changes.

Low-zoom contacts use aligned squares. Live text below 3 physical pixels per em is skipped, including in retained bodies. Standalone annotations with authored sizes of at least 16 keep a minimum of 7 physical pixels per em. Normal zoom and CPU export retain full detail.

In a 1256 × 997 Linux Xwayland release window at a 32,000 Hz clock target, the tunnel-free pipeline stayed near 60 canvas paints/s. Median canvas preparation plus submission changed from 2.74 to 2.31 ms during pan, 1.96 to 1.75 ms in a 20–35% wheel sweep, and 2.78 to 2.14 ms at 26.6%. At steady 20% Fit it changed from 3.55 to 3.62 ms. Peak RSS changed from 246.6 to 244.9 MiB. These are local observations on an i5-12600KF and RX 7700 XT.

### Phase 2 implementation

The [Agent API exports](https://github.com/Zebraine/slew/blob/12a333c7349800d914d159eb6594e53304bc127e/docs/agent.md#api-exports) share the MCP catalog, CLI command summaries, error registry and typed policy definitions. Markdown and JSON expose the same tools. The stub generator combines public declarations from the embedded SDK with catalog-derived overloads. Tests compare Python signatures, policy fields and defaults, guide entries and all three formats. Exporting the SDK and schema requires no interpreter.

The [script host](https://github.com/Zebraine/slew/blob/12a333c7349800d914d159eb6594e53304bc127e/docs/agent.md#python-scripts) launches trusted Python 3.10+ code with an SDK in a per-run temporary directory. An OS-random token authenticates the first line of every loopback connection. Each run shares one in-process Agent service, preserving startup root, cache and memory settings. The supervisor drains both pipes concurrently, retains 64 KiB per stream, reaps the interpreter on timeout and closes sockets before joining workers. The root restricts Agent paths only. Scripts run with the caller's permissions and manage their own descendants.

Policy flags override a validated policy file or inline object. Scripts can inspect all options. Passing a policy to the SDK builder opts into the existing blocked-route tunnel fallback for `congested` or `auto` unless the preset is `zero_tunnel`. Direct requests retain their existing defaults. Core routing, automatic partitioning and the native document format are unchanged in Phase 2.

### Phase 3 implementation

The Agent exposes [batch routing and partitioning](https://github.com/Zebraine/slew/blob/12a333c7349800d914d159eb6594e53304bc127e/docs/agent.md#batch-routing) as atomic patch operations. Both share the existing alias, identity, normalization and rollback machinery. The read-only [metrics tool](https://github.com/Zebraine/slew/blob/12a333c7349800d914d159eb6594e53304bc127e/docs/agent.md#schematic-metrics) measures each selected definition once. A sweep of open wire intervals excludes contacts and same-net crossings.

Core orders nets by endpoint span, distinct endpoint count and request index. It reuses existing trees for branch taps and simplifies new legs before further taps. Later passes raise crossing costs and penalize previously crossed cells, retrying blocked legs, nearby routes, crossed wires and unusually long detours. A dependent tap moves with its trunk. Candidate comparison minimizes blocked nets, crossings, added segments and length in that order. The planner recovers blocked legs before increasing crossing penalties. Automatic tunnels can share a wired branch where individual labels cannot fit. Search is bounded to 40,000 heap removals per leg during initial routing and recovery, 12,000 during crossing optimization and 16 passes, stopping after two passes without improvement.

Automatic partitioning grows deterministic groups along shared nets and reserves one Pin per cut signal. It leaves interactive devices and all Wasm components on the parent because plugins own their UI. Each group uses the existing directional cut and electrical partition verification on both sides. The generated appearance fixes the instance ports before the parent batch is routed. A child may still need explicit grouping or positioning where no legal directional cut or clear placement exists.

### Phase 4 implementation

The GUI-free [core layout engine](../../crates/slew-core/src/layout.rs) infers signals from wire and tunnel connectivity or uses caller-supplied nets for unwired components. An iterative strongly connected component traversal keeps feedback groups together. Longest-path levels separate inputs, logic and outputs. Four alternating barycenter sweeps use component IDs to break ties. Placement reserves inclusive grid bounds, including ports, skips pinned obstacles and tries local positions for single-use Constant, Ground and Power sources. Text has a separate header. The plan is applied only after validating all coordinates.

[`layout_circuit`](https://github.com/Zebraine/slew/blob/12a333c7349800d914d159eb6594e53304bc127e/docs/agent.md#component-layout) joins the atomic patch API, MCP catalog, schema exports and SDK. It can clear wires after inference. Batch routing retries a blocked initial or recovery search with the opposite endpoint order. Automatic extraction negotiates child boundary routes together as well as parent routes. Its old-to-new component mapping lets the verifier follow nested registers. The SDK exposes explicitly supplied policy fields so host flags can override script presets even when the value equals the host default.

The [interrupt pipeline builder](../../examples/cli/pipeline-interrupt/README.md) uses the same SDK in standalone and managed runs. Measured after reopening, components include tunnels and annotations, total length is in canvas units and errors come from `project_check`. Each definition contributes once.

| Project | Circuits | Main components | Main wires | Main crossings | Total tunnels | Total wires | Total length | Total crossings | Errors |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Course | 10 | 1,932 | 1,694 | 28 | 1,603 | 4,118 | 387,990 | 651 | 1 |
| `zero-tunnels` | 10 | 649 | 3,138 | 4,858 | 0 | 4,759 | 1,016,950 | 5,872 | 0 |
| `balanced-tunnels` | 10 | 936 | 2,565 | 2,034 | 414 | 4,090 | 666,610 | 2,891 | 0 |
| `hierarchical` | 13 | 95 | 194 | 5 | 0 | 4,924 | 1,096,970 | 5,140 | 0 |

We ship the hierarchical version. Its 25,420 units of main-sheet wiring and five crossings leave all stage readouts, controls, LEDs and disassemblers visible together. The previous direct build had 3,200 segments and 4,839 crossings on that sheet. The additional interfaces increase total wire length. The balanced version has the shortest total length among the three rebuilds.

The course project connects both copies of the same IF/ID register output to one parent net. The builder checks the shared source and leaves the redundant parent terminal open. The original file stays unchanged. The hierarchical extraction preserves the four combinational definitions from the direct rebuild verbatim.

## Consequences

- **Benefits**: Smooth low-zoom navigation on dense 3,000+ wire sheets; zero-drift machine-readable API schemas and ergonomic Python scripting for both humans and LLMs; configurable trade-offs between strict zero-tunnel wiring, selective global tunnels, and hierarchical subcircuit extraction.
- **Costs and Risks**: Managed `python3` execution requires Python 3.10+ on the host for `script run` (JSONL CLI, MCP, and `test` remain completely Python-free). Congestion passes and auto-partitioning must remain strictly bounded and deterministic so builds stay fast and byte-reproducible.
- **Rollback**: Each phase lands in self-contained commits with additive CLI/MCP operations and preserved defaults (`fallback: "error"` on existing `connect_net` calls, unchanged `.lrs` schema).

## Verification

- Phase 1: Release Linux GPUI benchmarks and live low-zoom pan/zoom/tick checks on `examples/agent/pipeline-interrupt/pipeline-interrupt.lrs`, plus workspace tests and CPU export parity tests.
- Phase 2: Schema determinism/sync tests, managed `script run` lifecycle/timeout/policy tests, and isolated `logisim-agent` tests with zero GUI dependencies.
- Phase 3: Deterministic routing unit tests, crossing/wire-count reductions, `project_metrics` accuracy, hybrid tunnel and auto-subcircuit equivalence checks.
- Phase 4: All three managed builds passed electrical checks and returned zero counterexamples. Three control definitions used exhaustive binary inputs plus four-state corners (1,046, 2,056 and 1,046 vectors). The ALU matched 65,688 sampled and corner vectors. Each build matched 85 watched signals and 16 display inputs for 6,704 Stable ticks, including three nested interrupts and returns. Two consecutive default builds were byte-identical. A release Linux GPUI window showed the complete dashboard at 24% Fit with auto ticks enabled at a 128 Hz target.
