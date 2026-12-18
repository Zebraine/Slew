# Agent showcase

Open these native `.lrs` projects in the desktop or headless Agent. Release packages
ship only native examples. The repository keeps legacy course references in
`examples/course/circ/`.

## LumenOS 1.0 on RV32IM

The [v0.7.0 flagship showcase](lumenOS/README.md) builds the complete
[LumenSoC board](lumenOS/lumen_soc.lrs) through the headless Agent. Run the
following command from an extracted package or a checkout with a release Agent.

```sh
python3 examples/agent/lumenOS/verify_lumenos.py --jobs 4
```

The verifier boots the RV32IM self-test and LumenOS, then forks the Greeter
checkpoint into four sessions for `uname`, RAMFS, Fibonacci and a pixel-art demo.
Keep the `examples/` and `plugins/` directories together so Lumen I/O resolves.

## Five-stage interrupt pipeline

Open the [tunnel-free dashboard](pipeline-interrupt/pipeline-interrupt.lrs)
to follow all five stages through three nested interrupts. Explore the
processor, counter bank and interrupt controller in their own sheets.
The [build guide](pipeline-interrupt/README.md) compares the hierarchical
and two flat presets and shows how to run the SDK builder and trace checks.

## Small examples

| Native project | Verified behavior |
| --- | --- |
| [counter.lrs](counter.lrs) | After six clock ticks, the four-bit Count probe reads 3 (`0011`). |
| [adder.lrs](adder.lrs) | Set A to 5 and B to 3. The Sum probe reads 8 (`1000`). |
| [register-file.lrs](register-file.lrs) | Set Read address A to 1 and send the course plugin's `write` action with argument `1 DEADBEEF`. Read A returns `0xDEADBEEF`. |

Conversion preserves the persistent IDs of circuits, components and wires. Use
`agent_id` from a project snapshot to refer to the same object after reopening.
Keep the register-file project in its package layout so
`../../plugins/course/course.wasm` resolves to the bundled module.

## Open and export

From the unpacked Linux package directory:

```sh
./logisim-rs examples/agent/counter.lrs
./logisim-agent cli
```

In the running Agent, send the first line and substitute its returned
`data.session_id` for `ID` in the following lines. The export creates a
separate XML file. Choose a fresh output name.

```jsonl
{"tool":"project_open","arguments":{"path":"examples/agent/adder.lrs"}}
{"tool":"project_snapshot","arguments":{"session":"ID"}}
{"tool":"project_convert","arguments":{"session":"ID","output":"adder-copy.circ"}}
{"tool":"project_close","arguments":{"session":"ID"}}
```

In the desktop, new projects and **Save As** default to `.lrs`. Direct **Save**
on an opened `.circ` keeps its XML binding. Use **Save As… → Legacy Logisim (*.circ)**
to switch the working file. Use the Agent’s `project_convert` command above
for a separate copy. Both paths report properties XML cannot preserve.

## Verify the three small examples

Run these commands from the repository root.

```sh
cargo build --release --locked --offline -p logisim-agent
python3 examples/agent/build_showcase.py
```

The script opens each native project with the public Agent CLI and checks the
probe values above. In a temporary directory, it exports a legacy `.circ` copy,
repeats the simulation and converts the XML back to byte-identical `.lrs`.
The original projects stay unchanged. To keep three separate
legacy copies, run the command below with a destination containing no existing
showcase files. The Agent rebases plugin paths for that destination.

```sh
python3 examples/agent/build_showcase.py --export-legacy /tmp/logisim-showcase-export
```
