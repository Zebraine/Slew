# Five-stage RISC-V interrupt pipeline

[Open the CPU](pipeline-interrupt.lrs) to follow nested interrupts on a
single dashboard. The committed **hierarchical** build has 95 components,
194 wire segments and five crossings on the main sheet. All 13 circuits
are tunnel-free. Keep `examples/` and `plugins/` together so the Agent and
desktop can load the course Wasm module.

## Try it in the desktop

Use **File → Open** or run this command from an extracted Linux package.
In a checkout, use `target/release/logisim-rs` instead.

```sh
./logisim-rs examples/agent/pipeline-interrupt/pipeline-interrupt.lrs
```

1. Click **Tick** to advance the cycle counter, then enable **Auto ticks**
   at 32 Hz. Look for the eight hex digits at the upper left and the five
   PC and instruction readouts across the top.
2. With **Poke**, press the numbered interrupt buttons on the left in order.
   Give each handler time to re-enable interrupts before the next request.
   The LEDs show pending requests. Watch `IRQ.Active`, `IRQ.Depth` and
   `IRQ.EPC` on the right as the CPU returns from each handler.
3. Open **Core** for the pipeline and forwarding logic, **Interrupt** for
   arbitration and the saved PC stack, or **Counters** for the statistics
   displayed along the bottom.

## Build with the Agent

Use Python 3.10+ with the standard library. From the repository root, build
the Agent separately from the desktop. In a release package, skip Cargo
and set `agent=./logisim-agent`.

```sh
cargo build --release --locked --offline -p logisim-agent
agent=./target/release/logisim-agent
script=examples/agent/pipeline-interrupt/build_pipeline_interrupt.py
"$agent" script run "$script"
"$agent" script run "$script" --output flat.lrs --tunnel-policy never -- --verify
"$agent" script run "$script" --output balanced.lrs --tunnel-policy auto -- --verify
"$agent" script run "$script" --output boxed.lrs --auto-subcircuits -- --verify
```

With no arguments the script regenerates the committed example. The host
requires a new path for `--output`. Pass script options after `--`, for example
`-- --mode balanced-tunnels --verify`. Explicit host settings override mode
defaults. Set `--wasm-cache DIR` before `script run` to enable the Linux cache.

The [builder](build_pipeline_interrupt.py) reads the
[course project](../../course/pipeline-interrupt.lrs) through the bundled
SDK. It supplies logical nets to `layout_circuit` before wiring the nine
child definitions. The flat processor floor plan uses IDs from this course
snapshot to keep the five stages in order. Each sheet uses `route_nets`.

- **zero-tunnels** keeps the ten sheets and requires direct wiring with
  `tunnel_policy=never` and `preset=zero_tunnel`.
- **balanced-tunnels** uses `auto` and the course signal names for selective
  tunnels. Pick this mode for the shortest total wire length of the rebuilds.
- **hierarchical** starts from the direct wiring, then `auto_partition`
  extracts Core and Counters and moves Interrupt inside Core. The four
  combinational definitions remain identical to the zero-tunnel build.
  Matching ports on the two boxes face each other. The SDK reroutes the
  dashboard using the requested policy after the cuts, keeping the internal
  nets wired so each cut has a directional interface.

This example allows selective dashboard tunnels with explicit limits.

```sh
"$agent" script run "$script" --output custom.lrs --auto-subcircuits \
  --tunnel-policy auto --max-wire-span 1200 --max-crossings 8 --max-fanout-direct 4
```

Explicit limits are binding. A dense sheet can return `route_blocked` if a
required tunnel label has no room. Omit the limits to use the router's
automatic thresholds.

## Run directly with Python

The script loads the matching SDK from `logisim-agent sdk python` in a
temporary directory. No Python package installation is needed.

```sh
python3 examples/agent/pipeline-interrupt/build_pipeline_interrupt.py --verify
python3 examples/agent/pipeline-interrupt/build_pipeline_interrupt.py --mode zero-tunnels --output flat.lrs
python3 examples/agent/pipeline-interrupt/build_pipeline_interrupt.py --mode balanced-tunnels --output balanced.lrs
python3 examples/agent/pipeline-interrupt/build_pipeline_interrupt.py --mode hierarchical --output boxed.lrs
```

Standalone `--output` can replace a file in an existing directory after
checking its hash. The script refuses the course path and rebases the plugin
dependency for every destination. Standalone runs also accept `--wasm-cache DIR`.

## Measured results

The Agent measured each reopened project with `project.metrics()` and
`project.check()`. Components include annotations and tunnels. Totals count
each definition once. Length is the sum of Manhattan distances in canvas
units. Crossings exclude junctions and intersections on the same net.

| Project | Circuits | Main components | Main wires | Main crossings | Total tunnels | Total wires | Total length | Total crossings | Errors |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Course | 10 | 1,932 | 1,694 | 28 | 1,603 | 4,118 | 387,990 | 651 | 1 |
| `zero-tunnels` | 10 | 649 | 3,138 | 4,858 | 0 | 4,759 | 1,016,950 | 5,872 | 0 |
| `balanced-tunnels` | 10 | 936 | 2,565 | 2,034 | 414 | 4,090 | 666,610 | 2,891 | 0 |
| `hierarchical` | 13 | 95 | 194 | 5 | 0 | 4,924 | 1,096,970 | 5,140 | 0 |

Hierarchy keeps most wiring inside the processor. Its main sheet uses
25,420 units of wire compared with 752,270 in the flat zero-tunnel build.
The extra boundary pins and their routes increase the project-wide length.

The course project drives `ID.IR` twice from the same register. The builder
checks that both `IR` pins in `◆IF/ID` share the same register output, retains
both pins and connects only port 3 in the parent, leaving port 9 open.
This removes the multiple-driver error. Electrical checks report 185
warnings in each flat build and 186 in the hierarchical build.

## Verification

Every build checks bounds, port order, dependencies and connectivity, saves,
then reopens and validates the file. Add `--verify` for the comparisons below.
All three presets returned zero counterexamples against the course project.

| Definition | Method | Vectors |
| --- | --- | ---: |
| ◇运算控制器自动生成 | Exhaustive binary plus four-state corners | 1,046 |
| ◆ALU | 65,536 samples with seed 1 plus corners | 65,688 |
| ◆单周期硬布线控制器 | Exhaustive binary plus four-state corners | 2,056 |
| ◇控制信号自动生成 | Exhaustive binary plus four-state corners | 1,046 |

Stable simulation matched every four-state value on 6,704 ticks for 85
signals, including all root pins, probes, register outputs, disassembler
inputs and wait LEDs. The comparison also checks the 16 data and decimal
point inputs of the eight hex displays. The script follows moved registers
through their instance paths. After 2,048 boot ticks it pulses reset and Go,
then requests IR1, IR2 and IR3. Nesting reached depth three at tick 2,471
and all three handlers had returned by tick 5,233.
