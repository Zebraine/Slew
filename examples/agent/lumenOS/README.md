# LumenOS 1.0 on LumenSoC

The v0.7.0 Agent showcase boots an interactive OS on a single-cycle RV32IM
processor. [Open the board](lumen_soc.lrs) to use the shell, or drive the same
board from [the headless Agent](../../../docs/agent.md). Both ROMs already
contain [LumenOS](lumenos.hex). Keep the `examples/` and `plugins/` directories
together so the project finds [Lumen I/O](../../../plugins/lumen-io/lumen-io.wasm).

## Try the desktop

1. Open `examples/agent/lumenOS/lumen_soc.lrs` in **logisim-rs**. From an
   extracted Linux archive, run `./logisim-rs examples/agent/lumenOS/lumen_soc.lrs`.
   Zoom in on the upper left to read the **ANSI TTY** at 100%.
2. Choose **32k Hz** on the toolbar and start **Auto ticks** (`Ctrl+K`, or
   `Cmd+K` on macOS). The default 4 Hz takes over half an hour to boot.
   Wait for the login prompt. The HEX display reads `4C4F5331` and seven
   green LEDs are lit.
3. Select **Poke**, click **Ext Keyboard** and press Enter to log in as
   `lumen`. Try the commands below, pressing Enter after each line.

```sh
uname
echo "hello v070" > /note.txt
grep v070 /note.txt
wc /note.txt
py /demo/fib.py
py /demo/art.py
```

Fibonacci ends at 34. Look for the sky, sun and reflection on the **Pixel
Array**. The **Ext Buzzer** shows a queued 880 Hz square wave for 120 ms after
the startup chime. The desktop plays both through the default audio output
when available. **RTC Clock** follows host UTC while simulation is enabled
and visible. The Agent stays silent and uses simulated time.

Type `halt` to stop the CPU. **HALT** lights up, the HEX display reads
`48414C54` and all eight green LEDs are lit. The board clock continues
to run. Press `Shift+Escape` to release keyboard focus and stop **Auto ticks**.
Use **Reset** to start over. Shell files live in simulated RAM for this session.

## Verify and compare

Use Python 3.10 or newer with the standard library. Run the scripts from the
repository root or the extracted archive root. They find the packaged Agent
or the standalone release binary in `target/release/`. For a source checkout,
build the Agent separately from the desktop first.

```sh
cargo build --release --locked --offline -p logisim-agent
```

```sh
python3 examples/agent/lumenOS/verify_lumenos.py --jobs 4
```

[The verifier](verify_lumenos.py) checks the electrical diagnostics and
logical netlist, compares both ROMs with the image and checks that all five
Wasm tools resolve. It builds a temporary board with [bringup.hex](bringup.hex)
to exercise RV32IM, including all eight multiply and divide operations,
division by zero and signed overflow. Both boots require the Stable engine.

| Stop condition | HEX | LED | HALT |
| --- | --- | --- | --- |
| Bring-up complete | `4C554D31` | `FF` | 1 |
| LumenOS Greeter | `4C4F5331` | `7F` | 0 |
| Shell shutdown | `48414C54` | `FF` | 1 |

`simulation_run` stops at the Greeter using an `until` condition on the two
panel probes. `simulation_checkpoint` saves that state once. Four
`simulation_batch` cases send text to the keyboard, run their own shell commands
and check shutdown. Their RAM, keyboard queues and other device state are
independent. The parent stays at the Greeter.

Add `--compare` to replay the same cases with one job and measure the speedup.
The art script takes more ticks than the other three combined. Timings depend
on the host. On Linux, both scripts also accept `--wasm-cache DIR` for a
[private Wasmtime cache](../../../docs/agent.md#private-wasmtime-cache).

From source, this additional test reads the rendered terminal glyphs, checks
the shell and Fibonacci output, samples the RGB332 sunset and waits for the
buzzer to display the demo tone.

```sh
cargo test --release --locked --offline -p logisim-examples lumenos -- --ignored
```

## Rebuild the circuit

```sh
python3 examples/agent/lumenOS/build_lumen_soc.py
python3 examples/agent/lumenOS/build_lumen_soc.py --hex examples/agent/lumenOS/bringup.hex --output bringup.lrs
```

The first command replaces the bundled board. Use `--output` for a separate
copy. The [builder](build_lumen_soc.py) calls `project_create` with
`main="LumenSoC"` and `id_seed="logisim-rs/LumenSoC/v1"`. It adds the 13
child circuits and their components in one `project_patch` batch using
circuit aliases. It then routes from the terminal positions and interface
offsets in `project_snapshot`.

After `project_check`, the builder calls `project_save` directly and reopens
the board to verify it. When rebuilding an existing file, it supplies the
SHA-256 read before generation so concurrent changes cause a conflict. The
same inputs produce byte-identical boards. The Lumen I/O module path stays
relative with an empty fallback.

## Explore the hardware

| Region | Built-in circuitry |
| --- | --- |
| Fetch and decode | The PC register, PC + 4 adder, instruction ROM, `ControlUnit` and `ImmGen` select operands and control signals. |
| Execute and commit | `RegFile` implements x1–x31 and hardwires x0 to zero. `ALU_RV32IM`, `BranchComp` and `Writeback` select the result and next PC. |
| Memory | `AddressDecode` checks alignment and permissions. `LoadStoreUnit` handles byte lanes and extension. The data ROM mirrors the 64K × 32 instruction ROM. `DataRAM` combines four synchronous 64K × 8 lanes with separate read and write ports. |
| I/O | `MMIODecode` and `IORead` select and combine device data. `SysControl` drives the panel, halt and reboot. `CycleCounter` implements a 64-bit timer. |

The ROM, RAM, device registers and graphics memory start at `0x00000000`,
`0x10000000`, `0x20000000` and `0x30000000` respectively. Only the terminal,
pixel array, keyboard, real-time clock and buzzer use Wasm. Useful Agent
`watch` targets include `HEX`, `LED`, `HALT`, `PC` and `CycleCounter/Cycles`
(the low 32 bits). Each rising edge advances one cycle.
