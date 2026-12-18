# logisim-rs

[English](README.md) | [简体中文](README.zh-CN.md)

[![Rust 1.100.0](https://img.shields.io/badge/Rust-1.100.0-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![CI](https://github.com/Zebraine/logisim-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/Zebraine/logisim-rs/actions/workflows/ci.yml)
[![GitHub Downloads](https://img.shields.io/github/downloads/Zebraine/logisim-rs/total?logo=github)](https://github.com/Zebraine/logisim-rs/releases)
[![MIT License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**logisim-rs** is a cleanroom digital logic editor and simulator written in Rust. Build a circuit, inspect live signals and step through a clock cycle on the desktop, or automate the same project with the headless Agent.

The desktop uses standalone **GPUI 0.3** for the workbench, circuit canvas and live simulation controls.

<p align="center">
  <img src="assets/workbench-light.png" alt="Light workbench editing a pipelined CPU" width="49%">
  <img src="assets/workbench-dark.png" alt="Dark workbench showing live signal colors" width="49%">
</p>

## Features

- Build hierarchical circuits with gates, wiring, arithmetic, plexers, sequential logic, memory and I/O. Customize subcircuit symbols and ports.
- Generate combinational logic from truth tables (up to **12 inputs**) or expressions (up to **32 inputs**). Both support **32 outputs**.
- Simulate four-state signals and inspect wire values and signal colors as they change.
- Import editable legacy `.circ` libraries and Logisim `v2.0 raw` `.hex` images for ROM or RAM. Extend the catalogue with Wasm plugins.
- Choose English or Simplified Chinese, light or dark mode, three accent colors, two interface densities and custom shortcuts.
- Protect projects with autosave, crash recovery and optional single-generation `.bak` backups. Frame a circuit or its appearance and export a PNG at a custom scale.

## Quick start

### Download and run

From [Releases](https://github.com/Zebraine/logisim-rs/releases), download the archive for your platform and its `.sha256` file. Verify the checksum, then extract the **entire archive** before launching.

| Platform | Desktop | Headless Agent |
| --- | --- | --- |
| Linux x86-64 | `./logisim-rs` | `./logisim-agent` |
| Windows x86-64 | `logisim-rs.exe` | `logisim-agent.exe` |
| macOS 15+ (Apple Silicon) | Open `Logisim rs.app` | `./logisim-agent` |

The Ubuntu 24.04 build needs a Vulkan driver, Wayland or X11, xkbcommon, Fontconfig and the ALSA runtime library. Install Noto Sans, Noto Sans Mono and Noto Sans CJK SC for Latin text, code and Chinese. Windows and macOS packages are unsigned and unnotarized.

### First circuit

1. Choose **File → New**. Place a **Button** and an **LED** from the left catalogue on the canvas. Select either component to inspect its properties.
2. Choose **Wire** (`W`) and drag from the button output to the LED input. You can also start a branch from the middle of a wire.
3. Choose **Poke** (`P`) and press and hold the button. The LED lights up until you release it.
4. Save with `Ctrl+S`. Choose a name ending in `.lrs`. The title bar indicates unsaved changes.

To try a clock, use **File → Open…** to open the [counter](examples/agent/counter.lrs). Choose **Simulate → Tick once** (`Ctrl+T`) six times. The `Count` probe should read **3**.

- **Automatic ticks** (`Ctrl+K`) starts the clock. The toolbar shows the target (4 Hz by default) and measured rate.
- **Ready** means propagation is enabled and settled. Choose **Pause**, then **Step Simulation** (`Ctrl+I`) to propagate one event batch. Select a component to see its live values and controls.
- Use `V` to select, `W` to wire, `T` for text, `U` for tunnels and `R` to rotate. Undo with `Ctrl+Z` and redo with `Ctrl+Shift+Z`. On macOS, use `Cmd` for these `Ctrl` shortcuts.
- Open **File → Settings** to change language, tick frequency, theme, density, editor defaults, shortcuts, autosave and recovery. `Ctrl+F` searches the focused catalogue or settings panel.

The desktop always uses **Stable** simulation. It settles combinational logic before sampling state. If you previously selected Event, a flip-flop may now capture a different value when data and clock inputs change together. Circuits that fail preflight fall back to event propagation.

**Settings → Appearance → Max frame rate** caps live canvas updates and camera motion at 60 Hz or 120 Hz (default), or follows the display with VSync. A slower display limits both fixed rates. The simulation clock is independent.

In **Settings → Appearance**, choose Light or Dark and a color scheme (Default, Ayu, Gruvbox, Nord, Catppuccin or Solarized). Default keeps your Indigo, Blue or Teal accent. Named schemes supply their own accent. Under **Custom colors**, each mode has its own 8 workbench and canvas colors and 6 signal colors. These overrides take priority over the scheme and accent. Click a swatch for RGB sliders or enter `#RRGGBB` to preview changes live. Reset one color or all overrides for the current mode.

Desktop and Agent write v19 preferences. Supported files through v18 open with Default and no overrides. Older files default to 120 Hz when `appearance.max_frame_rate` is absent. Saving removes the retired runtime and simulation mode fields. [Agent sessions](docs/agent.md) select their own mode with `--mode auto|stable|event`.

## Plugins

Choose **Project → Load Wasm Plugin…** to load a separate `.wasm` file. Plugins define graphics, ports, properties, actions and behavior. The host validates modules and definitions. It does not execute Java or inspect JAR files.

- Projects resolve relative paths from the circuit directory first, then try the absolute fallback. **Settings → Advanced → Plugin fallback directory** adds one directory for same-name modules.
- Use **Project → Project Options… → Resolve missing…** to locate dependencies. Missing or mismatched modules stay visibly unavailable until resolved.
- The desktop, Agent and command-line tools use **Wasmtime with ABI 4 only**. The seven bundled modules use version 1.0.0. Replace incompatible modules with builds from the current SDK.

Each instance has at most 16 MiB of linear memory. Each request gets 10 million Wasmtime fuel units. A stable execution fault pauses simulation and discards the pending transition. **Reset Simulation** recreates the instance.

### Lumen I/O

Load [`plugins/lumen-io/lumen-io.wasm`](plugins/lumen-io/lumen-io.wasm) for five LumenSoC devices. All use rising clock edges and active-high reset.

- **ANSI TTY** displays 80×25 characters in 16 colors. Focus **Ext Keyboard** with Poke to send ASCII text, navigation keys and Ctrl+letter codes to its 255-byte FIFO. Press Shift+Escape to release focus. The `keys_hex` action accepts raw bytes such as `6c756d656e0a`.
- **Pixel Array** displays a 160×120 RGB332 framebuffer at 1× or 2× scale. Up to 128 nonzero words outside the visible area survive pin reset. When full, new off-screen addresses are ignored until you free a slot by writing zero.
- **RTC Clock** follows host UTC while the desktop simulation is enabled and visible. Uptime still advances by one millisecond per 1,000 simulated clock cycles. The Agent uses the configured epoch, which defaults to 2026-01-01 00:00:00 UTC.
- **Ext Buzzer** displays tone and queue status. The desktop plays notes in real time through the default audio output when available. Pausing or resetting simulation stops playback. The Agent stays silent.

### Wasmtime cache

The desktop and Agent each reuse up to 16 compiled modules in memory. Every load checks the selected file and saved definitions. Each component has its own runtime state.

The Agent uses RAM by default. On Linux, start it with `--wasm-cache DIR` before the command to reuse compiled modules across processes. Choose a private absolute path without `..`, independent of `--root`. The Agent and desktop use separate cache keys.

The Linux desktop checks ownership and permissions before caching compiled code in `wasmtime-cache-v1/` beside the preferences file. Keep this private directory on a trusted local filesystem. If storage is unavailable or a record is damaged, Wasmtime compiles from source and the desktop reports the reason on stderr. Close the desktop before deleting the cache. Windows and macOS compile from source on a memory cache miss.

## Examples

| Directory | Try it |
| --- | --- |
| [Interrupt pipeline](examples/agent/pipeline-interrupt/README.md) | Trace the five-stage RISC-V CPU through nested interrupts. The tunnel-free dashboard has 95 components and five crossings. Rebuild it with any of three routing and layout presets. |
| [LumenOS 1.0](examples/agent/lumenOS/README.md) | Boot the [LumenSoC RV32IM board](examples/agent/lumenOS/lumen_soc.lrs), log in and run `py /demo/art.py` to draw a sunset on the Pixel Array. |
| [`examples/course/`](examples/course/) | Explore a [single-cycle CPU](examples/course/single-cycle.lrs), [pipelines](examples/course/redirect-pipeline.lrs), [branch prediction](examples/course/dynamic-branch-prediction.lrs) and [interrupts](examples/course/nested-interrupt.lrs) with the course module. |
| [`examples/game/`](examples/game/) | Open [Snake](examples/game/game.lrs) or [Ping-Pong](examples/game/ping-pong.lrs) and inspect the G16 assembly and `.hex` images. |
| [`examples/agent/`](examples/agent/) | Follow the [showcase guide](examples/agent/README.md) for the counter, [adder](examples/agent/adder.lrs) and [plugin register file](examples/agent/register-file.lrs). |

Release packages ship all circuit examples as native `.lrs` projects. The source repository keeps ten legacy course files in `examples/course/circ/` for compatibility checks.

Keep `examples/` and `plugins/` in their relative locations when moving projects, or locate the plugins again in Project Options.

## Export an image

1. Choose **File → Export Image…** in the circuit or appearance editor. The preview starts with the active camera and theme. Drag with the left or middle mouse button to pan. Scroll or pinch to zoom around the pointer.
2. Enter a **View zoom** percentage, use **Fit** or **100%**, or return to the canvas camera with **Match view**. **Show grid** affects only the export.
3. Pick **1×** through **4×** or enter an **Export scale** from `0.25` to `8`. The pixel dimensions update as you type. Each side is limited to 32,768 pixels and the total to 33,554,432 pixels.
4. Click **Choose Path…** to capture the frame on the CPU, then save the suggested `<circuit>.png` or enter a new name. **Cancel** in the picker returns to your framing and scale. Replacing an existing image requires confirmation.

## Project formats

**File → Open…** and **Recent Projects** open both `.lrs` and legacy `.circ` files. New features and performance benchmarks target native **`.lrs` only**.

- **Native `.lrs` v1** uses binary CBOR and persistent circuit, component and wire IDs. Subcircuit instances and custom appearance ports reference these IDs. Wire endpoints retain their coordinates. New projects and **Save As…** default to this format. Wasm modules stay external.
- **Legacy `.circ`** support covers a frozen subset of Logisim-ITA v2.16.2.2 XML for reading and writing. Incomplete imports report omissions and protect the original from overwrite. Libraries become editable snapshots. Other editors may discard extensions such as `agent-id`.
- **Save** and crash recovery retain the opened format. **Save As…** changes the working file. For XML choose **Legacy Logisim (*.circ)**, confirm and match the extension to the format.
- Legacy Save As checks that the XML can preserve the project and reports any loss before writing. To convert a separate copy while keeping the original binding, use the [Agent](docs/agent.md) command `project_convert`.

## Headless Agent

The [v0.7.0 Agent showcase](examples/agent/lumenOS/README.md) builds all 14 LumenSoC circuits through the JSON CLI. Run `python3 examples/agent/lumenOS/verify_lumenos.py --jobs 4` to check RV32IM bring-up, boot LumenOS once and run four independent shell sessions from the login checkpoint.

`logisim-agent` exposes 34 operations over the JSON CLI and MCP for settings, project editing, netlists, electrical checks, simulation and [declarative tests](docs/agent.md#declarative-tests) with VCD export. The catalog has 67 entries, including 66 kinds for `add_component` and one dynamic entry for `add_plugin`.

Export the [API reference](docs/agent.md#api-exports) with `logisim-agent schema --format markdown`. For [Python automation](docs/agent.md#python-scripts), use `logisim-agent script run build.py --output board.lrs` with a trusted script and Python 3.10+. The host supplies the typed SDK automatically. Export it for standalone use with `logisim-agent sdk python --output logisim_agent.py`.

[Create a native project](docs/agent.md#creating-a-native-project) with `logisim-agent project create --path board.lrs --main Board --id-seed demo/v1`. The optional seed makes builds reproducible. Use [batch aliases](docs/agent.md#batch-aliases) to define and instantiate circuits in one `project_patch`, inspect component bounds and named ports in `project_snapshot`, then publish with `project_save`.

To [wire named ports](docs/agent.md#connecting-ports), send these lines to `logisim-agent cli`. Replace `ID_FROM_CREATE` with the returned `data.session_id`. This patch places a Pin, an inverter and two LEDs. The router calculates every wire coordinate.

```jsonl
{"tool":"project_create","arguments":{"path":"lights.lrs","id_seed":"lights/v1"}}
{"tool":"project_patch","arguments":{"session":"ID_FROM_CREATE","dry_run":false,"ops":[{"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,0]},{"op":"add_component","circuit":1,"kind":"NOT Gate","alias":"inv","position":[100,0]},{"op":"add_component","circuit":1,"kind":"LED","alias":"top","position":[200,-40]},{"op":"add_component","circuit":1,"kind":"LED","alias":"bottom","position":[200,40]},{"op":"connect_ports","circuit":1,"from":{"alias":"a","port":"io"},"to":{"alias":"inv","port":"in0"}},{"op":"connect_net","circuit":1,"endpoints":[{"alias":"inv","port":"out"},{"alias":"top","port":"in"},{"alias":"bottom","port":"in"}]}]}}
```

Use [`extract_subcircuit`](docs/agent.md#extracting-a-subcircuit) to move selected components into a reusable definition and reconnect its instance in one patch. Follow it with [`set_appearance`](docs/agent.md#subcircuit-appearance) to choose the symbol size and port positions before routing. Editing an existing symbol or using `reset_appearance` keeps parent wire coordinates fixed.

Use [`layout_circuit`](docs/agent.md#component-layout) to place unwired components from lists of logical endpoints. Use [`route_nets`](docs/agent.md#batch-routing) to wire local signals directly and choose named tunnels for long or congested nets. [`auto_partition`](docs/agent.md#partitioning-a-sheet) extracts connected groups into labeled subcircuits. Compare wire length, crossings and tunnel counts with [`project_metrics`](docs/agent.md#schematic-metrics).

Sessions and tests can share compiled circuit templates. Save a settled state with `simulation_checkpoint`, replay it with `simulation_restore`, or start an independent session with `simulation_fork`. [Checkpoints and forks](docs/agent.md#checkpoints-and-forks) preserve inputs, RAM, registers, plugin state and clock counters in memory.

Use [combinational verification](docs/agent.md#combinational-verification) to generate a truth table with `simulation_truth_table` or compare two circuits with `circuit_equivalence`. The Agent checks all binary inputs through 16 free bits, samples wider designs deterministically and reports the first differing vector. Both modes also check four-state corners by default.

Run [parallel suites](docs/agent.md#parallel-test-suites) with `logisim-agent test --spec suite.json --jobs 4` or `simulation_batch` in a session. Each case starts fresh or branches from a checkpoint. Use `logisim-agent cli --jobs 4` to process independent sessions concurrently while preserving line order. The default CLI is sequential. The host can set the [process memory budget](docs/agent.md#memory-budget) with `--memory-limit-mib N` before the command (default 512 MiB).

Use [keyboard events](docs/agent.md#keyboard-events) to press and release keys on a root plugin instance. The plugin catalog lists each keyboard action and its supported keys.

From the extracted package directory, list the catalog (use `.\logisim-agent.exe` on Windows).

```sh
./logisim-agent project catalog
```

The [Agent reference](docs/agent.md) covers MCP setup, session limits, simulation controls, patch schemas, persistent IDs, plugins and migration from development-era JSON `.lrs` files.

## Build from source

Use the pinned Rust 1.100.0 toolchain. GPUI 0.3 needs full Xcode with Metal tools on macOS, or MSVC and the Windows SDK with `fxc.exe` on Windows. On Debian or Ubuntu, install a Vulkan driver and the following packages.

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libasound2-dev libfontconfig-dev libwayland-dev \
  libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1 fontconfig \
  fonts-noto-core fonts-noto-mono fonts-noto-cjk
```

From the repository root, fetch dependencies and run the desktop. Omit the arguments after `--offline` to launch without the example.

```sh
cargo fetch --locked
cargo run -p logisim-rs --release --locked --offline -- examples/course/redirect-pipeline.lrs
```

Run the workspace checks after fetching dependencies. See [CONTRIBUTING.md](https://github.com/Zebraine/logisim-rs/blob/main/CONTRIBUTING.md) for plugin verification and release checks.

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets --all-features --locked --offline
cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings
cargo test --workspace --all-features --locked --offline
```

## Architecture and documentation

The desktop host connects the `logisim-ui` workbench to the GUI-free `logisim-editor`, simulator, file codecs and plugin host. The Agent shares the circuit model. See the [architecture decisions](https://github.com/Zebraine/logisim-rs/tree/main/docs/adr/) and [project rules](https://github.com/Zebraine/logisim-rs/blob/main/AGENTS.md).

## Known limitations

- **Settings → Editor** sets the font family (Dialog, Monospace or Serif), size, bold and italic for new labels. Remembered templates keep edited fonts. If no system serif face is available, Serif falls back to the proportional font with a warning.
- Dark mode outlines custom subcircuit artwork and plugin boundaries. Plugin authors control interior contrast.
- Manual checks covered the Linux desktop on Wayland and X11 and the Agent on Linux x86-64. The Windows and macOS interfaces remain unverified.

## License

Original code is available under the [MIT License](LICENSE).
