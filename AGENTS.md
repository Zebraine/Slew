# Project Collaboration Rules

Current features are documented in [README.md](README.md). Checks, branching, commits and releases follow [CONTRIBUTING.md](CONTRIBUTING.md).

## Behavioral Basis

- Logisim-ITA v2.16.2.2 is a historical behavioral source. Run black-box comparisons against it only when needed to diagnose legacy `.circ` defects. New features are implemented independently from project specifications and acceptance cases without running, screenshotting or replicating ITA.
- New features and performance benchmarks target native `.lrs` only. Legacy `.circ` support is frozen: continue maintaining read/write, explicit export, conversion and recovery for existing user projects, and keep compatibility regression tests.
- Examples and release archives use `.lrs`. Keep only the ten archived legacy course projects under `examples/course/circ/`; other XML regression cases use inline data or temporary files.
- Never read reference source code or patches, never decompile or inspect JAR internal classes, and never assume compatibility behavior from external docs, third-party ports or model memory.
- Keep unknowns explicit when evidence is missing, and record any accidental exposure to reference implementation details honestly. Read the [architecture decisions](docs/adr/README.md), relevant specifications in `docs/architecture/` when present and local materials first. `experiments/` and `specs/` store untracked experiment notes and drafts that do not participate in builds.
- UI styling may be modernized while region layout follows the project layout specification. Close test windows and clean up background test processes spawned for the current run once verification finishes.

## Architecture and State

- `slew-core` owns circuit data and logic primitives. Keep it independent of GUI, filesystem and simulation runtime crates. `slew-sim` runs the Stable simulator and `slew-file` reads and writes projects. Both depend on `slew-core`.
- `slew-editor` owns editing transactions, interactions and the canvas scene contract. Keep it independent of `slew-render`, `slew-app` and `slew-sim`.
- Headless `slew-render` owns scene recording and replay, document text, raster and tile caches, CPU export and backend-independent GPU batches. Keep GUI, GPU, windowing, audio, simulation and Wasmtime dependencies out of it.
- `slew-app` owns the desktop runtime and workbench state, ViewModels, dialog state machines, menu and toolbar descriptors, and the shared pointer, scroll, key, hover and IME protocol. Keep it free of GUI, GPU, windowing and audio libraries. The simulation worker accepts an injected `AudioSink`.
- `apps/slew-desktop` (`slew`) owns the Rune window lifecycle, platform events, widgets, focus, `rune-gpu` canvas replay, texture lifetimes and CPAL audio sink. Keep `slew-cli` independently buildable without the desktop or audio stack.
- Desktop builds use Rust 1.101.0 and [Rune](https://github.com/anomalyco/rune) pinned in `Cargo.lock`. Recheck monitor refresh and redraw pacing hooks on Rune upgrades. See [Build from source](README.md#build-from-source) for Linux dependencies and Vulkan driver requirements.
- Reuse modules along existing responsibilities and extend general mechanisms rather than patching around specific test circuits. Reused dependencies such as `craft-libs` must be version-pinned, retain licenses and verify GUI compatibility.
- Separate document data from runtime state; runtime state is isolated per instance and never written to project files. ROM contents, PLA programming tables and slider values belong to the document.
- Property and appearance edit wire/state retention rules follow observed contracts; modifying custom ports or restoring default appearance preserves existing wire coordinates.
- Desktop simulation runs on a dedicated thread. The GUI communicates through ordered commands and latest-only snapshots. Live canvas updates and camera motion share the window's `60 Hz`, `120 Hz` (default) or `VSync` pacing policy, bounded by the display refresh rate. Hidden windows suspend periodic presentation while preserving clocks, faults and diagnostics. Contexts are versioned and reject stale snapshots. Preserve every clock edge and join the thread cleanly on close.
- Desktop, CLI and tools use one Stable simulation engine for all built-in components, including level-triggered elements. Handle width mismatches per net and bound combinational feedback. Require convergence before advancing the next clock edge, commit state atomically per batch and preserve budgets across batches. Unavailable plugins render static graphics, report errors and output `E`. Runtime plugin faults pause simulation and report errors. Keep desktop controls to Run/Pause, Tick and Reset, with no Event fallback or manual batch stepping.

## Files and Libraries

- Imports containing unsupported content must report omissions, protect the original file and save only implemented features. Unknown appearances, invalid port bindings or unsupported interface pins must never silently fall back to default port coordinates.
- `.circ` libraries are imported as whole editable snapshots with isolated namespaces, remapped IDs and preserved port bindings; validate completeness and budgets first, reject the whole library on any omission, and restore the pre-import project with one undo.
- Native `.lrs` saves use v1 for public local circuits with no circuit sources and v2 otherwise. Refuse lossy XML export. Embed read-only snapshots with hidden transitive helpers. Match upstream circuit and Pin agent IDs, preview parent contacts before updates and keep update and detach undoable.
- Resolve imported Wasm hints relative to the library directory. Modules stay external to `.lrs`. Portable `.lrsb` bundles include required modules and optional locked sources. Validate the full frame, SHA-256 and ABI 5 dependencies before local or global publication. Do not simulate `file#` live links.

## Plugins

- Desktop, CLI and tools use Wasmtime exclusively and follow `slew-plugin-api` Wasm32 ABI 5 (`slew_abi5`). Require a `StableContract` for every tool configuration. Use `StableOutputs` and `StableTransition` for simulation. Do not use `Event::Propagate` or include `Execution` or `engines` in the manifest. Graphics, ports, properties, actions and behavior are plugin-defined and handled generically by the host without exposing host Rust or GUI framework types.
- No Java/JAR execution, WASI or host imports; resources, inputs/outputs, graphics and state must undergo bounded validation. Host pointers never cross the boundary, and linear-memory references never outlive a guest call.
- Honor explicit dependency and caching promises in the Stable contract and state transitions. Missing or unknown linear-memory extensions may fall back to JSON; errors in a recognized extension must fail explicitly without silent fallback.
- Resolve circuit and Wasm sources in order by project hint, user store (`$CONFIG/slew/libraries/` then configured directories), bundled directories and saved absolute fallback. Wasm can also try the configured plugin fallback directory by basename last. CLI user search paths require `--library-config FILE`. Never borrow modules from other projects. Missing or mismatched identity/version/definitions trigger centralized relinking; unresolved items render static graphics, report property errors and output `E`.
- Keep circuit source hints relative and desktop Wasm paths absolute in memory. Rebase dependency paths to the target directory when saving a copy. Valid relinking is undoable.
- Bundled plugins live under `plugins/`. RegisterFile, RiscV Probe and TTL components are provided solely by standalone Wasm modules, stay out of the desktop dependency tree, and have no host-side specialized components or fallbacks. Explicit legacy circuit migration uses actual module definitions, refuses unknown components or attributes, and never overwrites the source file.
- The SDK permits unsafe attributes only inside ABI export macros (no `unsafe` blocks); all other crates maintain `forbid(unsafe_code)`.

## UI, Documentation and Workflow

- English and Simplified Chinese UI strings live in `crates/slew-editor/locales/`; translate application chrome only, never user content or `.circ` identifiers. Plugin copy uses each plugin's own dictionary with source fallback, and control IDs are language-independent.
- Keep all project documentation and dispatched task specifications in English; `README.zh-CN.md` is the sole Chinese documentation file retained in the repository.
- Host preferences are stored in the user configuration directory and never enter documents, undo history or Git. Switching UI language preserves instance state, pause state and clock statistics. Chinese text uses system fonts.
- Save preferences as v22. Keep `libraries.directories` host-only, with up to 16 distinct paths in search order. Load v1–v21 with no additional directories. Preserve local paths on portable settings import.
- In v21 and v22, `simulation.tick_hz` accepts `0` for Unlimited or `1..=32768` for a paced rate (default 4 Hz). Preserve paced rates when loading v1–v20 and reject zero in those versions. Unlimited ticks still obey Stable convergence, worker slice budgets and display deadlines.
- Load supported versions through v19 with their existing font presets and default missing `files.file_dialog` to Built-in. Settings and the Inspector use the renderer’s installed font inventory. Preserve named families even when unavailable. Only the desktop opens Rune system dialogs and falls back to the built-in picker on failure.
- When loading v18 and earlier supported versions, use the Default scheme and empty overrides for missing color settings. Resolve Default, Ayu, Gruvbox, Nord, Catppuccin and Solarized in the editor. Keep Light and Dark workbench, canvas and signal overrides separate. Custom accents override the scheme signature or the Default scheme’s quick accent. Loading v17 or earlier supported versions defaults a missing `appearance.max_frame_rate` to `120 Hz`. Reject unknown simulation and plugin preference fields on load and import. CLI sessions always use Stable.
- Current user instructions take priority. Follow [Git Branch and Commit Rules](CONTRIBUTING.md#git-branch-and-commit-rules) and the repository whitelist; never use `git add -f`. By default, commit minimal verified changes per step and push to `origin` without force-pushing or overwriting remote changes.
- Prioritize thorough, complete engineering implementation of planned changes and optimizations over excessive test loops or oversized verification matrices. Run targeted checks appropriate to the change, report only actually executed verification, never treat compilation alone as functional acceptance, and never add placeholder tests.
