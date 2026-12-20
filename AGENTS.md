# Project Collaboration Rules

Current features are documented in [README.md](README.md). Checks, branching, commits and releases follow [CONTRIBUTING.md](CONTRIBUTING.md).

## Behavioral Basis

- Logisim-ITA v2.16.2.2 is a historical behavioral source. Run black-box comparisons against it only when needed to diagnose legacy `.circ` defects. New features are implemented independently from project specifications and acceptance cases without running, screenshotting or replicating ITA.
- New features and performance benchmarks target native `.lrs` only. Legacy `.circ` support is frozen: continue maintaining read/write, explicit export, conversion and recovery for existing user projects, and keep compatibility regression tests.
- Examples and release archives use `.lrs`. Keep only the ten archived legacy course projects under `examples/course/circ/`; other XML regression cases use inline data or temporary files.
- Never read reference source code or patches, never decompile or inspect JAR internal classes, and never assume compatibility behavior from external docs, third-party ports or model memory.
- Keep unknowns explicit when evidence is missing, and record any accidental exposure to reference implementation details honestly. Read relevant project specifications (`docs/architecture/`), [architecture decisions](docs/adr/) and local materials first. `experiments/` and `specs/` store untracked experiment notes and drafts that do not participate in builds.
- UI styling may be modernized while region layout follows the project layout specification. Close test windows and clean up background test processes spawned for the current run once verification finishes.

## Architecture and State

- `core` must not depend on GUI, filesystem or simulation runtime crates. `sim`, `file` and `ui` each depend on `core` and are assembled by the desktop host.
- `slew-editor` owns editing transactions, interactions and the canvas scene contract. It stays GUI-free and independent of `slew-render`. The headless `slew-render` crate owns scene recording and replay, document text, raster and tile caches, and CPU export. Keep it free of GUI, GPU, windowing and audio dependencies. `slew-ui` owns platform input, widgets, live GPUI painting and texture lifetimes.
- Desktop uses Rust 1.100.0 and standalone GPUI 0.3.0 with native per-platform backends and project-owned widgets. Linux build dependencies and Vulkan driver requirements are listed in [Build from source](README.md#build-from-source).
- Build release `slew-cli` binaries in a separate Cargo invocation so GPUI's `serde_json/preserve_order` feature does not alter CLI JSON key ordering.
- Reuse modules along existing responsibilities and extend general mechanisms rather than patching around specific test circuits. Reused dependencies such as `craft-libs` must be version-pinned, retain licenses and verify GUI compatibility.
- Separate document data from runtime state; runtime state is isolated per instance and never written to project files. ROM contents, PLA programming tables and slider values belong to the document.
- Property and appearance edit wire/state retention rules follow observed contracts; modifying custom ports or restoring default appearance preserves existing wire coordinates.
- Simulation runs on a dedicated thread; the GUI communicates through ordered commands and latest-only snapshots. Live canvas updates and camera motion share the window's `60 Hz`, `120 Hz` (default) or `VSync` pacing policy, bounded by the display refresh rate. Hidden windows suspend periodic presentation while preserving clocks, faults and diagnostics. Contexts are versioned and reject stale snapshots; never coalesce clock edges or single steps, and join the thread cleanly on close.
- Desktop is fixed to Stable mode and requires combinational convergence before advancing the next clock edge. State commits atomically per batch and preserves budgets across batches. Unsupported topologies fall back to event propagation at preflight; runtime plugin faults pause simulation and report errors. Manual single-step while paused (`Ctrl+I`) propagates exactly one event batch.

## Files and Libraries

- Imports containing unsupported content must report omissions, protect the original file and save only implemented features. Unknown appearances, invalid port bindings or unsupported interface pins must never silently fall back to default port coordinates.
- `.circ` libraries are imported as whole editable snapshots with isolated namespaces, remapped IDs and preserved port bindings; validate completeness and budgets first, reject the whole library on any omission, and restore the pre-import project with one undo.
- Saving embeds all circuit definitions while Wasm modules remain external dependencies resolved relative to the library directory on import. Do not simulate `file#` live links.

## Plugins

- Desktop, CLI and tools use Wasmtime exclusively and follow `slew-plugin-api` Wasm32 ABI 4. Graphics, ports, properties, actions and behavior are plugin-defined and handled generically by the host without exposing host Rust or GUI framework types.
- No Java/JAR execution, WASI or host imports; resources, inputs/outputs, graphics and state must undergo bounded validation. Host pointers never cross the boundary, and linear-memory references never outlive a guest call.
- Negotiate Stable support and caching explicitly via ABI capabilities. Missing or unknown linear-memory extensions may fall back to JSON; errors in a recognized extension must fail explicitly without silent fallback.
- Opening a circuit resolves persisted plugin paths relative to the circuit directory first and absolute fallback second, without borrowing modules from other circuits to hide missing files. Missing or mismatched identity/version/definitions trigger centralized relinking; unresolved items render static graphics, report property errors and output `E`.
- Paths are dependency metadata stored as absolute paths in memory and rebased relative to the target directory when saving a copy; valid relinking is undoable.
- Bundled plugins live under `plugins/`. RegisterFile, RiscV Probe and TTL components are provided solely by standalone Wasm modules, stay out of the desktop dependency tree, and have no host-side specialized components or fallbacks. Explicit legacy circuit migration uses actual module definitions, refuses unknown components or attributes, and never overwrites the source file.
- The SDK permits unsafe attributes only inside ABI export macros (no `unsafe` blocks); all other crates maintain `forbid(unsafe_code)`.

## UI, Documentation and Workflow

- English and Simplified Chinese UI strings live in `crates/slew-editor/locales/`; translate application chrome only, never user content or `.circ` identifiers. Plugin copy uses each plugin's own dictionary with source fallback, and control IDs are language-independent.
- Keep all project documentation and dispatched task specifications in English; `README.zh-CN.md` is the sole Chinese documentation file retained in the repository.
- Host preferences are stored in the user configuration directory and never enter documents, undo history or Git. Switching UI language preserves instance state, pause state and clock statistics. Chinese text uses system fonts.
- Preferences are saved as v19. When loading v18 and earlier supported versions, use the Default scheme and empty overrides for missing color settings. Resolve Default, Ayu, Gruvbox, Nord, Catppuccin and Solarized in the editor. Keep Light and Dark workbench, canvas and signal overrides separate. Custom accents override the scheme signature or the Default scheme’s quick accent. Loading v17 or earlier supported versions defaults a missing `appearance.max_frame_rate` to `120 Hz`. Retired `simulation.mode` and `plugins.wasm_engine` keys are accepted on load only and dropped on save. `slew-cli` sessions select execution mode independently via `--mode auto|stable|event`.
- Current user instructions take priority. Follow [Git Branch and Commit Rules](CONTRIBUTING.md#git-branch-and-commit-rules) and the repository whitelist; never use `git add -f`. By default, commit minimal verified changes per step and push to `origin` without force-pushing or overwriting remote changes.
- Prioritize thorough, complete engineering implementation of planned changes and optimizations over excessive test loops or oversized verification matrices. Run targeted checks appropriate to the change, report only actually executed verification, never treat compilation alone as functional acceptance, and never add placeholder tests.
