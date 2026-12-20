<p align="center">
  <img src="assets/logo.svg" width="96" height="96" alt="Slew logo">
</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.100.0-orange?style=for-the-badge&logo=rust&logoColor=white" alt="Rust 1.100.0"></a>
  <a href="https://github.com/Zebraine/slew/releases"><img src="https://img.shields.io/github/v/release/Zebraine/slew?include_prereleases&style=for-the-badge&label=version" alt="Version"></a>
  <a href="https://github.com/Zebraine/slew/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Zebraine/slew/ci.yml?style=for-the-badge&label=CI" alt="CI"></a>
  <a href="https://github.com/Zebraine/slew/releases"><img src="https://img.shields.io/github/downloads/Zebraine/slew/total?style=for-the-badge&logo=github" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue?style=for-the-badge" alt="MIT License"></a>
</p>

<p align="center">
  <strong>English</strong> | <a href="README.zh-CN.md">简体中文</a>
</p>

# Slew

A cleanroom digital logic editor and simulator written in Rust with [GPUI](https://www.gpui.rs/), offering both a native desktop workbench and a scriptable headless CLI (`slew-cli`).

Design hierarchical circuits, inspect live four-state signals and advance the clock one tick at a time on the desktop, or build, route, verify and simulate the exact same `.lrs` projects from typed Python scripts and the command line.

## Features

- **Hierarchical schematic editor:** gates, wiring, arithmetic, plexers, sequential logic, memory, I/O, custom subcircuit symbols and truth-table/expression synthesis
- **Stable simulation across desktop and CLI** includes four-state evaluation, bounded feedback, live signal coloring, acyclic subcircuit inlining, 64-way bit-sliced combinational equivalence and parallel headless batches
- **Scriptable CLI & typed Python SDK:** eight `slew-cli` command groups, headless PNG export of circuits, symbols and live simulation frames, LSP-ready `.pyi` stubs (`python init`), deterministic layered layout, congestion-aware routing and atomic subcircuit partitioning
- **Wasmtime ABI 5 plugins** run sandboxed WebAssembly peripherals (including ANSI TTY, pixel framebuffer, keyboard, RTC clock and live desktop PCM buzzer) with zero WASI or host imports
- **Modern native desktop:** standalone GPUI 0.3 workbench with 60/120 Hz/VSync frame pacing, six light/dark themes with per-mode custom colors, bilingual UI, interactive PNG export and crash recovery

## Showcase

<p align="center">
  <img src="assets/workbench-light.png" alt="Slew light workbench editing a pipelined CPU" width="49%">
  <img src="assets/workbench-dark.png" alt="Slew dark workbench showing live signal colors" width="49%">
</p>

## Quick Start

### Download

Grab the archive and `.sha256` checksum for Linux x86-64, Windows x86-64 or macOS Apple Silicon from [Releases](https://github.com/Zebraine/slew/releases), verify the checksum and extract the entire archive before running `./slew` (or `Slew.app` / `slew.exe`) and `./slew-cli`.

### CLI & Python

These commands assume `slew-cli` is on your PATH. In the extracted archive use `./slew-cli` on Linux or macOS and `.\slew-cli.exe` on Windows.

```bash
slew-cli inspect check examples/cli/counter.lrs
slew-cli sim run examples/cli/counter.lrs --ticks 6 --watch '[3]'
slew-cli render examples/cli/counter.lrs --ticks 6 --output counter.png
slew-cli python init demo && slew-cli run demo/circuit.py
slew-cli run examples/cli/pipeline-interrupt/build_pipeline_interrupt.py -- --verify
slew-cli run examples/cli/lumenOS/verify_lumenos.py -- --jobs 4
```

Run `slew-cli --help` (or `<command> --help`) to explore `run`, `python`, `inspect`, `sim`, `render`, `convert`, `serve` and `config`.

### Featured Examples

| Example | Highlights |
| --- | --- |
| [Interrupt pipeline](examples/cli/pipeline-interrupt/README.md) | Five-stage RISC-V CPU with nested interrupts — 95 dashboard components, 5 wire crossings and 0 tunnels, rebuildable with three Python SDK presets. |
| [LumenOS 1.0](examples/cli/lumenOS/README.md) | RV32IM SoC booting an interactive shell, RAMFS, Fibonacci and a Pixel Array sunset demo over Wasm I/O peripherals. |
| [`examples/course/`](examples/course/) & [`examples/game/`](examples/game/) | Native `.lrs` single-cycle/pipelined CPUs, branch prediction, and G16 Snake / Ping-Pong games. |
| [`examples/cli/`](examples/cli/) | Minimal counter, adder and plugin register-file walkthroughs. |

## Documentation

| Guide | Topic |
| --- | --- |
| [Desktop workbench](docs/desktop.md) | First circuit, shortcuts, Stable simulation, frame pacing, themes, preferences and PNG export |
| [Headless CLI](docs/cli.md) | Command groups, host options, Wasmtime cache, declarative tests and stateful JSON protocol |
| [Python SDK](docs/python-sdk.md) | Typed authoring (`slew`), LSP `.pyi` setup, script-owned routing/layout/partition policies |
| [Wasm plugins](docs/plugins.md) | ABI 5 loading, dependency resolution, fuel/memory limits, Lumen I/O and module caching |
| [Project formats](docs/formats.md) | Native `.lrs` v1 binary CBOR contract, frozen legacy `.circ` XML support and conversion |
| [Roadmap](docs/roadmap.md) & [ADRs](docs/adr/README.md) | Completed milestones, upcoming work and architecture decision records |

## Build from Source

Requires the pinned **Rust 1.100.0** toolchain (`rust-toolchain.toml`). Build the desktop and CLI separately so GPUI features do not affect CLI JSON key ordering:

```bash
cargo fetch --locked
cargo build --release --locked --offline -p slew-cli
cargo run -p slew --release --locked --offline -- examples/course/redirect-pipeline.lrs
```

<details>
<summary>Platform GUI build dependencies</summary>

Only needed when building the desktop (`slew-cli` needs none):

- **Debian / Ubuntu:** `sudo apt-get update && sudo apt-get install -y build-essential pkg-config libasound2-dev libfontconfig-dev libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1 fontconfig fonts-noto-core fonts-noto-mono fonts-noto-cjk` (plus a Vulkan driver)
- **macOS:** full Xcode with Metal tools
- **Windows x64:** MSVC and Windows SDK with `fxc.exe`

See [CONTRIBUTING.md](CONTRIBUTING.md) for workspace checks, plugin checkers and release packaging.

</details>

## Acknowledgements

Slew would not exist without these projects:

- **Logisim-ITA** (`v2.16.2.2`): the historical behavioral reference and legacy `.circ` compatibility target that inspired this cleanroom Rust implementation.
- **[GPUI](https://www.gpui.rs/)** (Zed Industries): powering the current native desktop workbench, canvas renderer and live simulation controls.
- **[egui](https://github.com/emilk/egui)**: powered the early versions of the desktop interface before the standalone GPUI migration.

Thank you to all their authors and contributors.

## License

Original code is licensed under the [MIT License](LICENSE).
