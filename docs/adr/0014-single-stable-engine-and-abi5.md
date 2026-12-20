# 0014 — Single Stable simulation engine, plugin ABI 5, and removal of retired Event and legacy shims

## Status

Accepted, implemented

Supersedes [ADR 0005](0005-wasmtime-only-abi4-plugin-runtime.md) and the remaining Event-propagation rules in [ADR 0001](0001-gpui-backend-migration.md) and [ADR 0007](0007-headless-agent-v070-platform.md). The runtime rules for feedback and width mismatches also replace the preflight restrictions in [ADR 0009](0009-stable-hierarchy-scheduling.md).

## Context

Before this decision, desktop users could no longer select a simulator or Wasm runtime. Stable still rejected ten built-in component kinds, level-triggered sequential elements, width mismatches and combinational feedback. The desktop could fall back to Event propagation at preflight and exposed a shortcut for advancing one event batch. ABI 4 allowed plugins to omit their Stable contract.

The CLI and Python SDK exposed simulation choices. Benchmarks reported runtime identifiers and the preferences reader silently accepted obsolete keys. Keeping two execution paths made it harder to guarantee consistent state sampling, fault handling and checkpoint restoration across hosts.

## Decision

Use one Stable simulator across the desktop, CLI and tools. Require Wasmtime and plugin ABI 5. The migration proceeded in four waves.

### Wave 1 — Complete Stable engine coverage in `slew-sim`

Run every built-in component under Stable. Preserve the acyclic, width-matched scheduling path and keep combinational analysis, flattening and `bitslice64` proofs strict about cycles and width mismatches.

- Add support for `DipSwitch`, `Slider`, `Joystick`, `Switch`, `Keyboard`, `Tty`, `DotMatrix`, `DisplayDecoder` (with explicit held segment state in `Simulator` and `ProjectCheckpoint`), `Latch(D/SR)`, and `Ram(MemoryInterface::SharedAsync)`.
- Sample level-triggered elements (`Trigger::High` and `Trigger::Low`) in `stable_sample_state`. Repeat until the circuit reaches a fixed point or the simulator reaches `PROPAGATION_LIMIT`.
- Handle `WidthMismatch` per net. Evaluate affected components iteratively against committed values and keep their circuits out of ancestor expression programs.
- Bound combinational feedback, including cycles across subcircuits, RAM, plugins and switches. Pause with `limited = true` and `Failure::PropagationLimit` if the circuit fails to converge within 1,024 passes.

### Wave 2 — Plugin ABI 5 and bundled module rebuilds

- Bump `slew-plugin-api` to `ABI_VERSION = 5` and `ABI_ENTRY = "slew_abi5"`.
- Remove `Execution`, `FuelMeter`, and `Runtime` (`engines: "wasmtime"`) from `Manifest`, remove `Event::Propagate`, and make `Response::StableContract(StableContract)` mandatory.
- Update `slew-plugin-sdk` and `slew-plugin` to require ABI 5, remove Event propagation calls and change the Linux private disk cache domain.
- Report the ABI and private disk cache support through `--print-plugin-runtime`. Check both values in CI, during packaging and after extraction.
- Reproducibly rebuild all seven bundled `.wasm` modules (`course`, `ttl`, `ttl-combinational`, `ttl-sequential`, `input`, `display`, `lumen-io`), preserving their `id`, `version`, and `tools` definitions so existing native `.lrs` projects remain compatible.

### Wave 3 — Remove Event propagation and unify host controls

- Delete the Event scheduler, handoff state and presentation caches. Use `Simulator::settle` and `ProjectSimulator::{prepare, step_batch, settle}` for Stable execution.
- Remove the desktop Step command, shortcut, menu and toolbar entries. Keep Run/Pause, Tick and Reset. CLI and Python step operations advance one cooperative Stable batch.
- Remove simulation mode selection and runtime metadata from CLI requests, replies, help, the Python SDK and its type stubs. Keep the `bitslice64` identifier for combinational verification.

### Wave 4 — Enforce the preference schema and update benchmarks and guides

- Deserialize the simulation and plugin sections directly with defaults and strict unknown-field checks. A CLI settings patch must validate the original file before editing it.
- Remove runtime identifiers from benchmark reports and comparison scripts. Keep the plugin ABI, four-state trace digests, tick and step counts, cache statistics and diagnostics.
- Update the project rules, contributor instructions, user guides and native examples to use the same Stable and ABI 5 contracts.

## Consequences

- Combinational logic settles before state sampling. Commits are atomic across a batch. Unavailable plugins retain static graphics, report errors and drive `E`. Runtime plugin faults pause simulation and discard pending state changes.
- Rebuild older plugin binaries with the ABI 5 SDK. The bundled modules preserve IDs, versions and tool definitions, so existing native projects need no format migration.
- Remove the retired v17 keys `simulation.mode` and `plugins.wasm_engine` before loading or patching a configuration. Both are unknown fields. Valid older files still receive missing appearance defaults.
- Remove the old `--mode` option and `mode` request argument from simulation scripts. Sequential replies and benchmark reports no longer supply `engine`, `fallback_reason` or `wasm_engine`. The interrupt pipeline generator retains its separate layout presets.

## Verification

All four waves passed formatting, workspace checks and Clippy with warnings denied on Linux. The isolated run covers `slew-cli`, `slew-file` and `slew-render` without desktop feature unification. Each workspace run had three ignored tests (two release benchmarks and the full boot chime). No tests failed.

| Wave | Workspace passed | Isolated passed | Evidence |
| --- | ---: | ---: | --- |
| 1 | 1,126 | 253 | Tests covered all ten added kinds, level triggers, local width errors, latch convergence and nonconvergent loops. All 14 native comparison projects matched the baseline at initial settle and after each of 64 ticks. |
| 2 | 1,130 | 254 | Two builds reproduced all seven modules byte for byte. The generic and dedicated checkers passed, all 34 tool definitions matched and the new host rejected all seven older binaries. Two Linux archives matched. |
| 3 | 1,133 | 255 | Checkpoint, plugin fault and unavailable-module tests passed. On Xwayland, a paused tick stayed pending until Run and Reset restored the counter. The CLI rejected the retired selector. LumenOS and the 6,704-tick pipeline comparison passed. |
| 4 | 1,135 | 256 | Desktop and CLI tests rejected both retired preference fields. Valid v17–v19 inputs retained their settings and received missing defaults. All eight benchmark tests passed. |

The final release CLI, desktop and plugin checker built separately. The desktop reported `{"abi":5,"private_disk_cache":true}` on Linux. All seven rebuilt Wasm modules matched the committed bytes. Two independent Linux staging runs produced byte-identical archives. The extracted package passed all seven plugin checks, inspection of 17 native projects, 12 course and game simulations, the CLI showcase, LumenOS and the interrupt pipeline verification.

The CLI dependency and feature trees contained no GUI, GPU, display or audio libraries and no `serde_json/preserve_order`. SDK and benchmark scripts passed Python compilation and the SDK passed Ruff. One, two and four CLI sessions matched the sequential trace. Cache comparisons reproduced both expected benchmark digests across 54 project opens.
