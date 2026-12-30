# Contributing

Behavioral rules and architectural constraints are in [AGENTS.md](AGENTS.md). See the [architecture decisions](docs/adr/README.md) and any project specifications under `docs/architecture/`. Experiment notes and draft specifications stay locally in `experiments/` and `specs/`.

All project documentation and dispatched task specifications are written in English; `README.zh-CN.md` is the only Chinese documentation file kept in the repository.

## Environment and Checks

Use Rust 1.101.0 from `rust-toolchain.toml` and the Rune revision locked in `Cargo.lock`. See [Build from source](README.md#build-from-source) for Debian/Ubuntu package commands.

- Linux builds need a C toolchain, pkg-config and ALSA development headers. Rune loads Wayland, X11/XCB, xkbcommon, Fontconfig and Vulkan at runtime. Install the Noto fonts and a Vulkan driver even for headless tests. CI uses Mesa's Lavapipe software driver from `mesa-vulkan-drivers`.
- Windows x64 uses MSVC and the Windows SDK. macOS uses Xcode and its standard SDK. Neither build requires a separate shader compiler step (`fxc.exe` on Windows or `MetalToolchain` on macOS).

Before running real-example tests, benchmarks, G16 checks or packaging, sync the seven official modules from the repository root. The first sync downloads the assets pinned in `plugins.lock.json` over HTTPS. Repeat it when the lock changes. Matching files are reused.

Run these checks for Rust changes from the workspace root. Use a disposable profile for desktop tests. `SLEW_NO_TEST_IMAGES=1` suppresses diagnostic PNGs while retaining pixel comparisons. The memoization pass rebuilds cached Rune subtrees to detect stale results.

```sh
cargo fmt --all -- --check
cargo fetch --locked
cargo run -p slew-cli -- library sync --lockfile plugins.lock.json
cargo check --workspace --all-targets --all-features --locked --offline
cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings
export SLEW_NO_TEST_IMAGES=1
cargo test --workspace --all-features --locked --offline
RUNE_VERIFY_MEMO=1 cargo test -p slew --locked --offline
cargo test --locked --offline -p slew-cli -p slew-file -p slew-render
cargo run -p slew --locked --offline -- --print-plugin-runtime
git diff --check
```

The runtime probe prints the plugin ABI and private cache flag without opening a window. On Linux, the offscreen suite can run with `DISPLAY` and `WAYLAND_DISPLAY` unset.

### Desktop boundaries

See [ADR 0019](docs/adr/0019-rune-desktop-cutover.md) for the Rune cutover, Linux measurements and remaining platform checks.

| Crate | Responsibility |
| --- | --- |
| [`slew-editor`](crates/slew-editor/) | Editing transactions, gestures and ordered canvas operations |
| [`slew-render`](crates/slew-render/) | Scene recording and replay, text shaping, raster and tile caches, CPU export and backend-independent GPU batches |
| [`slew-app`](crates/slew-app/) | Desktop sessions, simulation worker, workbench state, ViewModels, dialogs, input protocol and the `AudioSink` interface |
| [`slew`](apps/slew-desktop/) | Rune windows, widgets and platform events, `rune-gpu` canvas replay and the CPAL playback sink injected into the worker |

When dependencies change, inspect the shared crates and CLI independently.

```sh
for package in slew-editor slew-render slew-app slew-cli; do
  cargo tree -p "$package" --edges normal,build,dev --locked --offline
done
```

Keep GUI, GPU, windowing and audio libraries out of all four trees. Keep `slew-render`, `tiny-skia` and `cosmic-text` out of the editor tree and `slew-app` out of the CLI tree. The CLI builds independently with `cargo build -p slew-cli --release --locked --offline`.

### Native Linux checks

Use a disposable desktop profile and an isolated compositor. The probes open windows and can change settings. Desktop tests and all `--verify` modes run silently. Set `SLEW_NO_AUDIO=1` for other automated desktop runs. Build with `--features verify` in a separate target directory to keep the normal release intact.

```sh
cargo build -p slew --release --locked --offline --features verify --target-dir target/verify
slew=target/verify/release/slew
"$slew" --verify smoke examples/cli/counter.lrs
"$slew" --verify pacing examples/cli/counter.lrs
"$slew" --verify soak examples/cli/counter.lrs
"$slew" --verify observe examples/cli/counter.lrs
"$slew" --verify sunset examples/cli/lumenOS/lumen_soc.lrs
"$slew" --verify metrics examples/cli/pipeline-interrupt/pipeline-interrupt.lrs
"$slew" --verify metrics-fit examples/course/pipeline-interrupt.lrs
"$slew" --verify metrics-100 examples/course/pipeline-interrupt.lrs
```

- `smoke` exercises text editing, clock input and menus. `pacing` checks 60 Hz, 120 Hz, VSync, inactivity, hiding and resumption. `soak` logs 30 project and 30 circuit round trips.
- `observe` logs focus, visibility, frames and ticks while you switch workspaces. `sunset` runs the LumenOS demo. `metrics` logs per-frame UI and canvas timings before submission and presentation. Close each of these three windows manually.
- `metrics-fit` and `metrics-100` use Fit and centered 100% respectively. Keep the window visible on the intended display. Each probe uses foreground VSync and a 32,768 Hz tick target for six seconds, then exits. Discard the first second and divide the change in frame count by elapsed seconds. `canvas_ms` includes `encode_ms`, which includes `prepare_ms`.

### CLI and plugin checks

CLI integration tests use Python 3.10+ and loopback TCP. Keep the [Python SDK](crates/slew-cli/python/slew.py) standard-library only. Keep the [editor interface](crates/slew-cli/python/slew.pyi), [SDK guide](docs/python-sdk.md), [CLI guide](docs/cli.md) and command help current. Register error codes in `errors.rs` and validate script policies in `policy.rs`. The scripting suite compares SDK and stub ASTs, verifies the component catalog, runs the generated starter and exercises managed and standalone clients. Run the focused checks below. Use Ruff and a type checker when installed.

```sh
cargo test --locked --offline -p slew-cli --test stdio scripting::
cargo tree -p slew-cli --locked --offline
python3 -m py_compile crates/slew-cli/python/slew.py crates/slew-cli/python/slew.pyi
ruff check crates/slew-cli/python
pyright --pythonversion 3.10 crates/slew-cli/python/slew.py crates/slew-cli/python/slew.pyi
```

For plugin host or lockfile changes, run the [ABI 5 checks](#abi-5-plugins-and-private-module-cache) used by [CI](.github/workflows/ci.yml). UI changes require real-window verification, closing all test windows and background processes afterward.
For documentation-only changes, verify formatting, links and consistency. Report only actually executed verification, and keep verification lean and targeted rather than over-testing.

Existing ITA comparison cases and assertions are frozen. Slew keeps regression tests for legacy behavior that users rely on. Mark incidental reference behavior as historical evidence for later archival or removal. Verify new features against project specifications.

## Project Format Regression

New features and performance benchmarks target native `.lrs` only. Legacy `.circ` maintains read/write, explicit export, conversion and recovery for its frozen subset. The repository archives ten course XML projects under [examples/course/circ/](examples/course/circ/) with plugin paths adjusted for that directory. Compatibility regressions use those copies, inline XML or temporary files. Release packages include native `.lrs` circuit examples only.

### Native project format

Native files begin with the 4-byte magic `LRS\0` and a big-endian `u16` version followed by definite-length packed CBOR. Write v3 whenever any circuit contains a Frame annotation. It retains the [v2 library fields](docs/formats.md#native-projects) and requires `properties.frame` only on Frames. Without Frames, write v1 for public local circuits with no circuit sources and v2 for circuit sources, snapshot origins or private circuits. Preserve existing v1 and v2 bytes and reject Frame data in both versions. Legacy `.circ` export must refuse any project containing a Frame before writing.

Require matching header and payload versions. Numeric field keys and enum discriminants are on-disk contracts. Existing field and variant declaration orders are frozen. Changes to meaning or numbering require a new version with a migration entry point. Unknown fields, unknown versions and duplicate keys are rejected. Decoding enforces limits of 8 MiB file size, 128 nesting levels, 1,000,000 values, 65,536 items per container and 256 KiB per text string before validating document references and component semantics.

To benchmark codecs, run `cargo run --release --locked --offline -p slew-file --features codec-study --bin lrs-codec-study -- 81 examples/course/single-cycle.lrs large-rom-pla`. Record compact JSON, CBOR and Postcard sizes plus parse/write p50/p95 for the same DTO, measuring full open/save separately. Postcard is for comparison only.

The payload format tag is `slew-project`. Top-level `version`, `main`, `circuits`, `plugin_sources` and `format` are all required. Circuits are stored by persistent ID with `display_order` preserving UI ordering. Subcircuits and custom appearance ports reference persistent IDs; interfaces and appearance bounds are reconstructed from definitions. ROM `contents` store half-open non-zero ranges, and PLAs store row-wise input/output connections. See [native.rs](crates/slew-file/src/native.rs) and [component.rs](crates/slew-file/src/native/component.rs).

When document fields change, run both round-trip paths. Native save must reopen and produce identical bytes. Legacy export must reconstruct the same document and fail before writing if conversion would be lossy. Desktop verification covers first save of an unnamed project, direct save of a bound project, and Save As rebinding in both formats. Check actual encoding and extension, recent files, backup of overwritten bytes, and both native and legacy recovery slots. CLI verification saves directly in the same session after conversion, checking original path and format.

For recovery changes, run `cargo test -p slew-app recovery --locked --offline` to check both formats and lock handoff. An active lock must exclude other writers, and after release the next window must take over immediately even if a child process inherited a copy of the file descriptor. Run full desktop tests both with default parallelism and with `-- --test-threads=1`, checking restored contents, dirty state, target format and recent files.

Examples must be generated through the project codec—never hand-edited binaries. Inspect document fields with `slew-cli inspect file FILE.lrs`. After building a standalone release `slew-cli`, run `python3 examples/cli/build_showcase.py` and `cargo test -p slew-file showcase --locked --offline`. The script opens native examples, explicitly exports and reopens legacy copies in a temporary directory, and checks probe values and full bytes after converting back to native format. After packaging, run `python3 .github/scripts/test_package.py --plugins-lock plugins.lock.json <archive-path>` to verify examples and plugins with the packaged CLI.

Build the G16 tool with `cargo build -p slew-examples --release --locked --offline`. After editing assembly sources, update images with `target/release/cpu-tool assemble PROGRAM.asm PROGRAM.hex`, then regenerate and verify both projects:

```sh
target/release/cpu-tool generate examples/game/snake.hex plugins/input/input.wasm plugins/display/display.wasm examples/game/game.lrs
target/release/cpu-tool generate examples/game/ping-pong.hex plugins/input/input.wasm plugins/display/display.wasm examples/game/ping-pong.lrs
target/release/cpu-tool check examples/game
```

## Headless Performance Baselines

From the repository root, build with `cargo build -p slew-bench --release --locked --offline`, then run `target/release/slew-bench single-cycle --runs 20`. Supported workloads are `wide` (independent 32-bit adders changing one lane per step), `deep` (chained NOT gates), `single-cycle` (course CPU) and `plugin` (course register file). Run sequentially on the same logical core across at least three independent processes per workload; save stdout JSON, commit hash, toolchain, CPU and module hashes.

Each process records one `cold_ms` sample from load to first convergence (including module loading, sync and Stable plan compilation); `plugin_instance_ms` samples instantiating an already-loaded module. Each run resets, warms up 3 runs, then times. Clocked traces run 128 and 512 ticks respectively; combinational workloads apply 512 inputs per run. Register-file ticks settle newly written data first, then toggle the clock and settle again. Compute nearest-rank p50/p95 for each settle and full iteration, grouping clocked workloads by odd/even tick to separate edge costs. Throughput is effective iterations divided by elapsed time (`ticks_per_s` for clocked workloads, `iterations_per_s` for combinational). State reads, four-state trace checks, resets and JSON output remain outside the hot timer. Steps, ticks and plugin read/sample counts are reported per run. Target cross-process spread (range / median) ≤ 5%; timing numbers are not CI assertions.

Only `slew-bench` enables `plugin-metrics` by default. Verify uninstrumented throughput with `cargo run -p slew-bench --release --no-default-features --locked --offline -- plugin --runs 20`. Desktop and CLI builds disable metrics by default. When comparing candidates, keep both binaries and alternate them on the same core, comparing full tick throughput as well as `outputs` and `transition` p95.

JSON `plugin_phases` separates `cold`, `reset` and `hot`. `reset` accumulates pre-timing initialization and input reset. `hot` `plugin_schedule_ns` covers `outputs`, `transition` and `commit` scheduling; `guest_ns` is wall time inside guest buffer allocation and dispatch. Each operation reports latency, signal slots, call counts per transport, wire bytes and active state bytes. Frame state copy time is nested under encode/decode; cold `load_dependency` and `instantiate_stable` also contain sub-phases. Missing spans mean zero calls; sum only non-overlapping intervals at the same level.

The Stage 1 course register-file baseline uses the same Wasm with 512 ticks/run, two settles/tick and four-state digest `a2689cffb70ff825`. The course CPU baseline runs 128 ticks with digest `73171884c0465aad`. Host candidates should achieve ≥ 10% plugin throughput gain or ≥ 20% `outputs`/`transition` p95 reduction with ≤ 5% course CPU Stable regression. An earlier i5-12600KF attempt to merge UTF-8 validation across an output frame moved uninstrumented register-file throughput from 3,074 to 3,072 tick/s and was reverted.

Measure desktop snapshot construction independently with `cargo test --release --locked --offline -p slew-app single_cycle_snapshot_cost -- --ignored --nocapture`, which exercises the real view adapter without opening a window.

[evaluator-hotpath.md](apps/slew-bench/comparisons/evaluator-hotpath.md) records Stage 5 single-thread hotspots, pinned-core alternating methodology and cold/hot workload results.

### Reproducing Multi-Session CLI Measurements

On Linux, build with `cargo build --release --locked --offline -p slew-cli`, then run `python3 apps/slew-bench/comparisons/cli-sessions.py`. The script runs 1, 2 and 4 CLI sessions over one connection using copies of the course CPU project (five repeats each). Each session alternates 32 tick/state request pairs waiting for each response. Project open and plugin-enabled simulation setup are timed separately. Reply order and digests are validated against the sequential CLI trace after the timed section.

Use `--cli-cpus` for the transport threads, `--worker-cpus` to assign one logical core per session, and `taskset` to pin the client to another physical core. JSON output includes per-run throughput, per-session p50/p95, server peak RSS and worker scheduling time; summaries take the median across five runs and tail latency from the slowest session's p95.

### ABI 5 Plugins and Private Module Cache

Desktop, CLI, checkers and benchmarks all use the Wasmtime version pinned in `Cargo.lock` and ABI 5 under [ADR 0014](docs/adr/0014-single-stable-engine-and-abi5.md). The SDK macro `export_plugin!(handler, …)` exports `slew_abi5`. `Describe` returns a manifest containing `abi: ABI_VERSION`, `id`, `version`, `name` and `tools`. Each tool configuration must return a valid `StableContract`. Use `StableOutputs` for drives and graphics, `StableTransition` for next state and `Evaluate` for resets and actions.

[Zebraine/slew-plugins](https://github.com/Zebraine/slew-plugins) owns the official guest sources, reproducible Wasm builds, translations and dedicated checkers, including the Lumen I/O device checks. Slew owns the host, ABI, SDK and [reviewed release lock](plugins.lock.json). See [ADR 0025](docs/adr/0025-external-plugin-repositories-and-split.md) for the release and verification contract and [ADR 0010](docs/adr/0010-plugin-wall-clock-and-audio.md) for the optional `wall_clock` and `audio` extensions.

Review lock updates separately. After syncing, verify the seven local modules offline, run the generic checker on each one and check the G16 programs.

```sh
cargo run --locked --offline -p slew-cli -- library sync --lockfile plugins.lock.json --verify-only
cargo build --locked --offline -p slew-plugin --bin slew-plugin-check
for module in plugins/*/*.wasm; do
  target/debug/slew-plugin-check "$module"
done
cargo run --release --locked --offline -p slew-examples --bin cpu-tool -- check examples/game
```

The host validates every module with `wasmparser` before compilation and forbids host imports. Each instance is capped at 16 MiB linear memory. CLI reserves 16 MiB plus guard pages per instance; desktop uses Wasmtime's default virtual address reservation. Both hosts independently cap memory/table growth and enforce 10,000,000 fuel units per request. The Cranelift compilation pool uses up to 6 threads. Desktop and CLI each keep up to 16 compiled modules in RAM within a 64 MiB budget, while still reading files and validating definitions by project path on every open.

On Linux, only local directories controlled by the current user and root are trusted. Ancestors are validated up the tree, the cache root must be mode `0700`, and records must be regular `0600` files owned by the current user. Standard sticky `/tmp` allows creating private measurement directories underneath. Shared accounts, mounts writable by other principals and compromised current accounts are outside the trust model.

Persistent records bind cache format version, source Wasm SHA-256, engine version, target/CPU features, compiler configuration and fuel budget. Full records are validated before copying into a private single-use Wasmtime scratch directory. Machine-code loading happens inside Wasmtime; project code uses safe APIs only. Checksums detect corruption while directory ownership establishes provenance. Manifests, ABI, saved project identity and tool definitions are always validated on load.

The disk cache has 16 sets × 2 ways, up to 16 MiB per entry. Concurrent publication uses unique temporary directories on the same filesystem and atomic `rename`. Two distinct keys can coexist in the same set. Temporary directories created during an open are cleaned up afterward; leftovers from abnormal termination may be removed together with the cache once all apps using it have exited. Corruption, permission or write failures fall back to normal Wasmtime compilation and emit diagnostics. Cold opens still pay compile and write costs.

On Linux, pick two free logical cores and run:

```sh
cargo build --release -p slew-bench --features engine-study --locked --offline
python3 apps/slew-bench/comparisons/module-cache.py --cpu 15 --peer-cpu 14
```

The timer spans project read through first settle followed by full four-state trace verification. The script writes cache data only into a private temporary directory and emits JSON with per-open phases, diagnostics, peak process RSS and cache size.

## Code and Tests

Extend existing crates along their responsibilities and avoid course-circuit special cases. Regressions should cover affected four-state semantics, instance isolation, edit history, file round-trips and failure paths.
UI copy lives in `crates/slew-editor/locales/` using `tr` / `tf!`, with translation-independent control IDs.

Tests are attached via `#[cfg(test)] mod tests;` in their owning module: small suites in `tests.rs`, larger suites split under `tests/`, and shared helpers in `support`. Cross-module flows live at crate root test entries; do not widen production APIs for tests or import helpers from other test files.

## Git Branch and Commit Rules

- New branches may use only `feat/`, `fix/`, `refactor/`, `perf/`, `docs/`, `chore/`, `experiment/` prefixes or release branches `release/vX.Y.Z` (numeric `X`, `Y`, `Z`). Topic names use lowercase kebab-case, e.g. `refactor/extract-editor`.
- Delete topic branches after merging. Existing historical branches kept as archives are not batch-renamed or pruned.
- Commit titles follow Conventional Commits: `<type>(<scope>): <imperative summary>`, all lowercase, max 72 characters, summarizing a single change in imperative mood, e.g. `docs(adr): record the desktop migration plan`.
- Significant architectural changes must be recorded under `docs/adr/` following the [ADR template](docs/adr/README.md), with the index updated.

Stage and commit according to the user's current instruction. By default, commit minimal verified changes per step and push to `origin` before moving on. Network failures may be retried; never force-push or overwrite remote changes. Check before committing:

```sh
git diff --check
git diff --cached --check
git diff --cached --stat
```

### Git Whitelist

`.gitignore` ignores all paths by default and permits only:

- Required Rust sources, Cargo/toolchain files, `LICENSE` and Git/build configuration.
- The embedded Python SDK and stub at `crates/slew-cli/python/slew.py` and `crates/slew-cli/python/slew.pyi`. Keep exported copies and generated workspaces local.
- Build-required locale files under `crates/slew-editor/locales/`.
- Root `README.md`, `README.zh-CN.md`, `CONTRIBUTING.md`, `AGENTS.md`, `assets/logo.svg` and README screenshots in `assets/`.
- The English guides under `docs/` (`README.md`, `desktop.md`, `cli.md`, `python-sdk.md`, `plugins.md`, `formats.md`, `roadmap.md`), plus `docs/adr/*.md` and `docs/architecture/*.md`. Other files in `docs/` stay local.
- Explicitly whitelisted comparison records and scripts in `apps/slew-bench/comparisons/`.
- `examples/{course,game,cli}/*.lrs`, `examples/course/circ/*.circ`, `examples/game/*.{asm,hex}`, `examples/cli/{README.md,build_showcase.py,showcase_sdk.py}`.
- The reviewed root `plugins.lock.json`. Synced Wasm files under `plugins/` stay ignored and untracked.
- The [tunnel-free pipeline](examples/cli/pipeline-interrupt/README.md) in `examples/cli/pipeline-interrupt/` includes `README.md`, `build_pipeline_interrupt.py` and `pipeline-interrupt.lrs`. Rebuild and compare it to the course project with `python3 examples/cli/pipeline-interrupt/build_pipeline_interrupt.py --verify`.
- The LumenOS showcase in `examples/cli/lumenOS/` includes `README.md`, `build_lumen_soc.py`, `verify_lumenos.py`, `lumen_soc.lrs`, `lumenos.hex` and `bringup.hex`.

`specs/`, `experiments/`, `fixtures/`, `resources/`, caches and build artifacts stay local and must not be build dependencies.
Update the whitelist whenever adding required tracked files; never use `git add -f`. Examples use relative plugin paths; re-verify definition matching and examples after updating modules.

## Releases

Complete an audit on the release candidate commit. Package twice independently from the same Linux binaries and seven verified Wasm modules, compare archive SHA-256 digests, and validate the extracted CLI, desktop binary, project conversion and recovery. Keep archives, verification logs and draft release notes locally in `experiments/`. Actual publishing requires explicit confirmation after candidate sign-off.

Build `slew` and `slew-cli` separately with `--profile dist --target <target>` for fat LTO and pass `--profile dist` to `package.py`. Without that option the packager uses local `--release` builds. Use the synced modules and pass `--plugins-lock plugins.lock.json` to both `package.py` and `test_package.py` on every platform. Build the native `slew-plugin-check` with `--release`.

1. Bump the workspace version, push `release/vX.Y.Z`, and confirm CI builds pass.
2. Create and push annotated tag `vX.Y.Z` on the exact verified commit, matching the workspace version.
3. Tag builds publish the Release automatically with short notes, platform archives and SHA-256 checksums.

The release pipeline is defined in [release.yml](.github/workflows/release.yml). Supported targets are Linux/Windows x86-64 and macOS Apple Silicon (Intel macOS was provided only for `v0.1.0` and dropped from `v0.2.0` onward). Linux x86-64 builds emit both a portable `.tar.gz` and a reproducible `amd64` `.deb` package (Ubuntu 24.04+ / Debian 13+, `glibc 2.39+`). Each platform builds desktop and CLI separately. Before starting GUI checks, the packager checks `--print-plugin-runtime` against `{"abi":5,"private_disk_cache":true}` on Linux and expects `false` for the cache flag on other targets. It records the result in `desktop-runtime.json` in the archive. Each platform packages identical artifacts twice and compares SHA-256 digests, pinning tar/gzip/ZIP/ar timestamps, verifying all seven ABI 5 modules against the lock and with `slew-plugin-check`, and replaying examples through the packaged CLI.
Ordinary branch builds never publish a Release; never force-overwrite existing tags or release assets, and commit fixes on the release branch first.
