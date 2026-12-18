# Five-stage RISC-V interrupt pipeline

[Open the CPU](pipeline-interrupt.lrs) to trace a program through fetch, decode,
execute, memory and writeback. The Agent rebuilds all ten circuits from the
[course project](../../course/pipeline-interrupt.lrs) with **zero tunnels**.
The two projects use the same ROM image and course Wasm plugin. Keep the
`examples/` and `plugins/` directories together.

## Try it in the desktop

Open the project with **File → Open** or run this command from an extracted
Linux package. In a checkout, use `target/release/logisim-rs` instead.

```sh
./logisim-rs examples/agent/pipeline-interrupt/pipeline-interrupt.lrs
```

1. Zoom into the upper left. Click **Tick** once to advance the cycle counter,
   then try **Auto ticks** at 32 Hz. Watch the eight hex digits change.
2. With **Poke**, press the numbered interrupt buttons in order. Give each
   handler time to re-enable interrupts before the next request. The adjacent
   LEDs show pending requests. Follow `IRQ.Active`, `IRQ.Depth` and `IRQ.EPC`
   on the dashboard to see each return.
3. Pan right for the five PC and instruction readouts, writeback pins and
   counters. The datapath runs left to right below the dashboard. Hazard and
   forwarding logic occupy the next band. The lower bank holds the interrupt
   arbiter, saved PCs and interrupted service IDs.

## Rebuild and verify

Use Python 3.10 or later with the standard library. From a checkout, build
the Agent separately from the desktop. Skip the Cargo command in an extracted
package that already includes the Agent.

```sh
cargo build --release --locked --offline -p logisim-agent
python3 examples/agent/pipeline-interrupt/build_pipeline_interrupt.py
python3 examples/agent/pipeline-interrupt/build_pipeline_interrupt.py --verify
```

Both invocations regenerate this example. Use `--output PATH` to write a
different `.lrs` file in an existing directory. The script rebases the plugin
path and refuses to overwrite the course project. `--wasm-cache DIR` enables
the Agent's private Linux module cache.

The [builder](build_pipeline_interrupt.py) reads snapshots and logical nets
through `logisim-agent cli`. The floor plan refers to component IDs in the
bundled course snapshot. It replaces the section notes with English headings,
sets nine labeled symbols, places local constants beside their inputs and
routes each multi-terminal net with `connect_net` and `fallback: "error"`.
If a search fails, the builder tries the opposite direction once. The script
checks component bounds, title clearance, editable properties, connectivity
and electrical diagnostics before saving and again after reopening.

In the course project, both `IR` output pins in `◆IF/ID` share the same
register output. The builder checks that connection, retains both pins and
uses only port 3 in the parent. Port 9 stays open. This clears the duplicate
driver on `ID.IR`. The rebuilt project has zero errors and 197 warnings for
floating inputs and unpulled tri-state buses. The checker groups shared bits
by the first splitter net it visits, so one bus can produce several warnings.

With `--verify`, the Agent compares three control circuits exhaustively on
binary inputs and checks the 68-input-bit ALU with 65,536 seeded samples plus
corner vectors. All four comparisons include four-state corners. Stable
simulation compares 85 signals on every one of 6,704 ticks, including all
root outputs, probes, register outputs, stage instruction words and wait
LEDs. After 2,048 free-running ticks it pulses reset and Go, nests three
interrupts and checks that all three return.

## Circuit inventory

Wire counts are normalized segments. Each rebuilt sheet retains its original
non-tunnel component count.

| Circuit | Rebuilt components | Course tunnels | Rebuilt tunnels | Course wires | Rebuilt wires |
| --- | ---: | ---: | ---: | ---: | ---: |
| ◇流水多级中断 | 649 | 1,283 | 0 | 1,694 | 3,200 |
| ◆单周期硬布线控制器 | 26 | 8 | 0 | 122 | 111 |
| ◇运算控制器自动生成 | 88 | 167 | 0 | 435 | 329 |
| ◇控制信号自动生成 | 74 | 115 | 0 | 308 | 213 |
| ◆ALU | 38 | 18 | 0 | 374 | 183 |
| ◆Regifile | 9 | 0 | 0 | 25 | 12 |
| ◆IF/ID | 22 | 0 | 0 | 72 | 42 |
| ◆ID/EX | 92 | 4 | 0 | 398 | 204 |
| ◆EX/MEM | 70 | 4 | 0 | 345 | 138 |
| ◆MEM/WB | 68 | 4 | 0 | 345 | 133 |
| **Total** | **1,136** | **1,603** | **0** | **4,118** | **4,565** |
