<p align="center">
  <img src="assets/logo.svg" width="96" height="96" alt="Slew logo">
</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.101.0-orange?style=for-the-badge&logo=rust&logoColor=white" alt="Rust 1.101.0"></a>
  <a href="https://github.com/Zebraine/slew/releases"><img src="https://img.shields.io/github/v/release/Zebraine/slew?include_prereleases&style=for-the-badge&label=version" alt="Version"></a>
  <a href="https://github.com/Zebraine/slew/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Zebraine/slew/ci.yml?style=for-the-badge&label=CI" alt="CI"></a>
  <a href="https://github.com/Zebraine/slew/releases"><img src="https://img.shields.io/github/downloads/Zebraine/slew/total?style=for-the-badge&logo=github" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.1-blue?style=for-the-badge" alt="MITNC-1.1 License"></a>
</p>

<p align="center">
  <strong>English</strong> | <a href="README.zh-CN.md">简体中文</a>
</p>

# Slew

Slew is a cleanroom digital logic editor and simulator written in Rust. It pairs a native [Rune](https://github.com/anomalyco/rune) desktop workbench with a scriptable headless CLI (`slew-cli`).

Design hierarchical circuits, inspect live four-state signals and advance the clock one tick at a time on the desktop, or build, route, verify and simulate the exact same `.lrs` projects from typed Python scripts and the command line.

## Features

- **Hierarchical schematic editor:** gates, wiring, arithmetic, plexers, sequential logic, memory, I/O, custom subcircuit symbols and truth-table/expression synthesis
- **Stable simulation across desktop and CLI** includes four-state evaluation, bounded feedback, live signal coloring, acyclic subcircuit inlining, 64-way bit-sliced combinational equivalence and parallel headless batches
- **Unified circuit and Wasm libraries** let you reuse read-only circuit snapshots, review updates and share projects with their dependencies in [portable `.lrsb` bundles](docs/formats.md#portable-bundles)
- **Scriptable CLI & typed Python SDK** with ten `slew-cli` command groups, headless PNG export of circuits, symbols and live simulation frames, LSP-ready `.pyi` stubs (`python init`), deterministic layered layout, congestion-aware routing and atomic subcircuit partitioning
- **Wasmtime ABI 5 plugins** run sandboxed WebAssembly peripherals (including ANSI TTY, pixel framebuffer, keyboard, RTC clock and live desktop PCM buzzer) with zero WASI or host imports
- **Rune desktop** with GPU-accelerated rendering, 60/120 Hz/VSync frame pacing, a [Performance Overlay](docs/desktop.md#performance-overlay), six light/dark themes with custom colors, bilingual UI, interactive PNG export and crash recovery

## Showcase

The Rune desktop workbench in Gruvbox Light and Nord Dark themes:

<p align="center">
  <img src="assets/workbench-light.png" alt="Slew Rune workbench in Gruvbox Light at 100% zoom showing native v4 instruments and a four-digit hex display" width="49%">
  <img src="assets/workbench-dark.png" alt="Slew Rune workbench in Nord Dark at 100% zoom showing LumenSoC live signals and an eight-digit hex display" width="49%">
</p>

## Quick Start

### Download

Grab the archive and `.sha256` checksum for Linux x86-64 (`.tar.gz` or `.deb` for Ubuntu 24.04+ / Debian 13+), Windows x86-64 or macOS Apple Silicon from [Releases](https://github.com/Zebraine/slew/releases). Verify the checksum, then either install the `.deb` with `sudo apt install ./slew_*_amd64.deb` (installs `slew`, `slew-cli`, desktop launcher and examples under `/usr/share/slew/`) or extract the entire portable archive before running `./slew` (or `Slew.app` / `slew.exe`) and `./slew-cli`.

Release packages include all seven official plugins. For a source checkout, [sync the plugins](#build-from-source) before running examples that use them.

### CLI & Python

These commands assume `slew-cli` is on your PATH. In the extracted archive use `./slew-cli` on Linux or macOS and `.\slew-cli.exe` on Windows.

```bash
slew-cli inspect check examples/counter.lrs
slew-cli sim run examples/counter.lrs --ticks 6 --watch '[3]'
slew-cli sim run examples/instruments.lrs --ticks 20
slew-cli render examples/counter.lrs --ticks 6 --output counter.png
slew-cli python init demo && slew-cli run demo/circuit.py
slew-cli run examples/scripts/build_all.py -- --verify --quick
slew-cli run examples/scripts/verify_lumenos.py -- --jobs 4
```

Run `slew-cli --help` (or `<command> --help`) to explore `run`, `python`, `library`, `bundle`, `inspect`, `sim`, `render`, `convert`, `serve` and `config`.

### Featured Examples

| Example | Highlights |
| --- | --- |
| [Basics](examples/README.md) | Try a four-bit adder, a modulo-16 counter and a dual-read register file. |
| [Native v4 instruments](examples/instruments.lrs) | Pause at tick 2 when reset ends. Resume to watch the four-digit counter and low-byte LED bar, then Poke **Boot** to reset and re-arm. |
| [RISC-V processors](examples/pipeline-interrupt.lrs) | Explore forwarding, branch prediction and nested interrupts. All four single-cycle and six five-stage CPUs show `LedData` on an eight-digit hex display. |
| [Snake](examples/game.lrs) and [Ping-Pong](examples/ping-pong.lrs) | Play two assembly programs on the shared G16 processor and peripheral library. |
| [LumenOS 1.0](examples/lumen_soc.lrs) | Boot an RV32IM shell and try RAMFS, Fibonacci and a Pixel Array sunset. Type `halt` to pause at the HALT breakpoint and inspect the hex display and LED bar. |

The [example guide](examples/README.md) lists all 17 boards, three shared libraries and the Python SDK rebuild and verification commands.

## Documentation

| Guide | Topic |
| --- | --- |
| [Desktop workbench](docs/desktop.md) | First circuit, shortcuts, Stable simulation, frame pacing, themes, preferences and PNG export |
| [Headless CLI](docs/cli.md) | Command groups, host options, Wasmtime cache, declarative tests and stateful JSON protocol |
| [Python SDK](docs/python-sdk.md) | Typed authoring (`slew`), LSP `.pyi` setup, script-owned routing/layout/partition policies |
| [Wasm plugins](docs/plugins.md) | ABI 5 loading, dependency resolution, fuel/memory limits, Lumen I/O and module caching |
| [Project formats](docs/formats.md) | Native `.lrs` v1–v4 CBOR, portable `.lrsb` bundles, `.circ` XML support and conversion |
| [Roadmap](docs/roadmap.md) & [ADRs](https://github.com/Zebraine/slew/blob/main/docs/adr/README.md) | Completed milestones, upcoming work and architecture decision records |

## Build from Source

Use **Rust 1.101.0** from `rust-toolchain.toml`. The workspace pins `anomalyco/rune` to `5cd6a1a`. The CLI builds independently of the desktop and audio libraries.

```bash
cargo fetch --locked
cargo build --release --locked --offline -p slew-cli
target/release/slew-cli library sync --lockfile plugins.lock.json
cargo run -p slew --release --locked --offline -- examples/redirect-pipeline.lrs
```

The sync command downloads missing or changed modules from [Zebraine/slew-plugins](https://github.com/Zebraine/slew-plugins) and verifies them against `plugins.lock.json`. Keep the resulting `plugins/` directory beside `examples/`. Add `--verify-only` to check the local files offline.

<details>
<summary>Platform GUI build dependencies</summary>

The desktop uses Vulkan on Linux, DirectX 12 on Windows and Metal on macOS.

- On **Debian / Ubuntu**, install ALSA headers for compilation and a Vulkan driver even for offscreen tests. The following packages include Mesa's Lavapipe software driver.

  ```sh
  sudo apt-get update
  sudo apt-get install -y build-essential pkg-config libasound2-dev \
    libwayland-client0 libx11-6 libxcb1 libxkbcommon0 libxkbcommon-x11-0 \
    libvulkan1 mesa-vulkan-drivers fontconfig fonts-noto-core fonts-noto-mono fonts-noto-cjk
  ```

- **Windows x64** uses MSVC and the Windows SDK.
- **macOS** uses Xcode with the standard macOS SDK.

See [CONTRIBUTING.md](https://github.com/Zebraine/slew/blob/main/CONTRIBUTING.md) for workspace checks, native probes and release packaging.

</details>

## Acknowledgements

- **Logisim-ITA** (`v2.16.2.2`) inspired this cleanroom implementation and remains the historical behavioral reference for legacy `.circ` compatibility.
- **[Rune](https://github.com/anomalyco/rune)** powers the current native, GPU-rendered desktop workbench.
- **[GPUI](https://www.gpui.rs/)** by Zed Industries powered the desktop from `v0.6.x` through `v0.7.4`. **[egui](https://github.com/emilk/egui)** powered the earliest versions.

Thank you to all their authors and contributors.

## License

Original code is licensed under the [MIT + No Capture License (MITNC-1.1)](LICENSE).
