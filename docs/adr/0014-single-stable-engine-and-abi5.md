# 0014 — Single Stable simulation engine, plugin ABI 5, and removal of retired Event and legacy shims

## Status

Accepted (in progress). Supersedes [ADR 0005](0005-wasmtime-only-abi4-plugin-runtime.md) and the remaining Event-propagation rules in [ADR 0001](0001-gpui-backend-migration.md) and [ADR 0007](0007-headless-agent-v070-platform.md).

## Context

The desktop already retired the Event mode selector, the `wasmi` runtime, and the saved `simulation.mode` and `plugins.wasm_engine` preference keys. However, the workspace still carries multiple legacy layers from those retired features:

- `slew-sim` retains the Event propagation engine as a fallback because Stable previously rejected ten built-in component kinds (`Switch`, `DipSwitch`, `Slider`, `Joystick`, `Latch(D/SR)`, `Keyboard`, `Tty`, `DotMatrix`, `DisplayDecoder`, and `Ram(SharedAsync)`), level-triggered sequential elements (`Trigger::High | Low`), width-mismatched nets, and combinational feedback cycles.
- The desktop still exposes `Step` (`Ctrl+I`), advancing a single Event batch.
- `slew-plugin-api` ABI 4 still keeps `Execution` / `FuelMeter` / `Runtime` (`engines: "wasmtime"`) on `Manifest`, `Event::Propagate`, and an optional `Response::StableContract(Option<StableContract>)`.
- `slew-cli`, the Python SDK, `slew-bench`, and `slew-preferences` still expose or silently accept retired mode and engine identifiers (`--mode auto|stable|event`, `mode`, `engine`, `fallback_reason`, `wasm_engine`, and v17 `simulation.mode` / `plugins.wasm_engine` compatibility structs).

Maintaining a dual execution model across the simulator, plugin ABI, desktop, CLI, SDK, and benchmarks complicates correctness guarantees, checkpoint restoration, and documentation.

## Decision

Standardize the entire project on the single Stable simulation engine, upgrade the plugin contract to ABI 5, and remove retired Event, `wasmi`, desktop `Step`, and legacy preference shims across four sequential waves:

### Wave 1 — Complete Stable engine coverage in `slew-sim`

Extend Stable execution in `crates/slew-sim` so every built-in circuit feature runs natively under Stable while keeping zero extra overhead on acyclic width-matched circuits and keeping pure-combinational proof tools (`analysis.rs`, `bitslice.rs`, `Schedule::flatten`) strict about cycles and width mismatches:

- Support the remaining ten built-in component kinds: `DipSwitch`, `Slider`, `Joystick`, `Switch`, `Keyboard`, `Tty`, `DotMatrix`, `DisplayDecoder` (with explicit held segment state in `Simulator` and `ProjectCheckpoint`), `Latch(D/SR)`, and `Ram(MemoryInterface::SharedAsync)`.
- Support level-triggered sequential elements (`Trigger::High | Low`) inside `stable_sample_state`, re-converging until fixed point or `PROPAGATION_LIMIT`.
- Tolerate per-net `WidthMismatch` at runtime in Stable by placing excluded pure components into an `iterative` list evaluated against committed `self.values`, preventing those circuits from being inlined into ancestor pure expression programs.
- Support bounded fixed-point convergence for combinational `Feedback` cycles (both local pure SCCs and cross-hierarchy / RAM / plugin / `Switch` cycles), pausing with `limited = true` and `Failure::PropagationLimit` when non-convergent. Preserve exact inlining and topological visit ordering whenever `feedback` is empty.

### Wave 2 — Plugin ABI 5 and bundled module rebuilds

- Bump `slew-plugin-api` to `ABI_VERSION = 5` and `ABI_ENTRY = "slew_abi5"`.
- Remove `Execution`, `FuelMeter`, and `Runtime` (`engines: "wasmtime"`) from `Manifest`, remove `Event::Propagate`, and make `Response::StableContract(StableContract)` mandatory (non-optional).
- Update `slew-plugin-sdk` and `slew-plugin` to require ABI 5, reject ABI 4, remove Event `Propagate` host calls, and bump the Linux private disk cache domain.
- Update desktop `--print-plugin-runtime` to emit `{"abi": 5, "private_disk_cache": ...}` and update `.github/workflows/ci.yml`, `.github/scripts/package.py`, and `.github/scripts/test_package.py`.
- Reproducibly rebuild all seven bundled `.wasm` modules (`course`, `ttl`, `ttl-combinational`, `ttl-sequential`, `input`, `display`, `lumen-io`), preserving their `id`, `version`, and `tools` definitions so existing native `.lrs` projects remain compatible.

### Wave 3 — Remove Event propagation engine and desktop `Step` (`Ctrl+I`)

- Delete the Event propagation engine from `slew-sim` (`step`, `resume_event`, `restore_event_drives`, Event-only `schedule_components`, `event_dirty`, `event_graphics`, and obsolete `Failure::UnsupportedComponent`, `LevelTriggered`, and runtime `Topology` rejections).
- Simplify `Simulator` and `ProjectSimulator` public APIs around the single Stable engine.
- Remove `Propagation::Event` from the desktop worker.
- Remove desktop `Step` (`Ctrl+I`, `SimulationAction::Step`, `Command::Step`, toolbar button, menu item, shortcut, and locale entries), leaving Run/Pause, Tick, and Reset.

### Wave 4 — Remove CLI/SDK `--mode` and `wasm_engine`, v17 preference shims, bench leftovers, and update docs

- Remove `SimulationMode`, `--mode`, `mode`, `engine`, `fallback_reason`, and `wasm_engine` from `slew-cli`, the Python SDK (`slew.py` / `slew.pyi`), examples, and `slew-bench`.
- Remove v17 retired preference compatibility shims (`simulation.mode` and `plugins.wasm_engine`) from `slew-preferences`, `crates/slew-cli/src/settings.rs`, and preference tests.
- Update `AGENTS.md`, `CONTRIBUTING.md`, `README.md`, `README.zh-CN.md`, user guides, mark [ADR 0005](0005-wasmtime-only-abi4-plugin-runtime.md) superseded by this record, and close this ADR as `Accepted, implemented`.

## Consequences

- Every host (`slew`, `slew-cli`, `slew-bench`) executes every built-in component and plugin through a single deterministic Stable contract with bounded convergence.
- Older ABI 4 plugin binaries are rejected and must be rebuilt with the ABI 5 SDK; saved `.lrs` projects remain compatible because bundled plugin identities, versions, and tool definitions are preserved.
- Retired v17 `simulation.mode` and `plugins.wasm_engine` preference keys are rejected as unknown fields after Wave 4 instead of being silently ignored.
- Removing `Step` (`Ctrl+I`) eliminates Event-batch stepping from the desktop; interactive debugging uses Run/Pause, Tick, and Reset.
- Each wave lands as verified, self-contained commits so regressions can be isolated per wave.

## Verification

- Across each wave, run formatting, workspace check, Clippy with `-D warnings`, the full workspace test suite, and the isolated `slew-cli` / `slew-file` / `slew-render` test suite serially.
- Wave 1 verifies all ten newly supported built-in kinds, level-triggered elements, live `WidthMismatch` tolerance, cross-coupled latch convergence, ring oscillator `PropagationLimit`, and parity/performance on existing `.lrs` examples (including `lumen_soc.lrs`, `pipeline-interrupt.lrs`, `game.lrs`, `ping-pong.lrs`, and all ten course projects).
- Wave 2 verifies ABI 5 admission (rejecting ABI 4 and non-Stable plugins), reproducible rebuilds of all seven bundled plugins, `slew-plugin-check`, CI runtime output, and reproducible Linux archives.
- Wave 3 verifies removal of Event APIs and desktop `Step` (`Ctrl+I`), checkpoint restoration, and clean desktop simulation controls.
- Wave 4 verifies removal of `--mode`, `wasm_engine`, and v17 preference shims across CLI, SDK, preferences, benchmarks, examples, and documentation, plus clean release packaging.
