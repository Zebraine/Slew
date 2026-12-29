# LumenOS 1.0 on LumenSoC

This CLI showcase boots an interactive OS on a single-cycle RV32IM
processor. [Open the board](lumen_soc.lrs) to use the shell, or drive the same
board from [the headless CLI](../../../docs/cli.md). Both ROMs already
contain [LumenOS](lumenos.hex). Keep the `examples/` and `plugins/` directories
together so the project finds [Lumen I/O](../../../plugins/lumen-io/lumen-io.wasm).

## Try the desktop

1. Open `examples/cli/lumenOS/lumen_soc.lrs` in **Slew**. From an
   extracted Linux archive, run `./slew examples/cli/lumenOS/lumen_soc.lrs`.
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
and visible. The CLI stays silent and uses simulated time.

Type `halt` to stop the CPU. **HALT** lights up, the HEX display reads
`48414C54` and all eight green LEDs are lit. The board clock continues
to run. Press `Shift+Escape` to release keyboard focus and stop **Auto ticks**.
Use **Reset** to start over. Shell files live in simulated RAM for this session.

## Verify and compare

Run from the package or repository root with Python 3.10+ and the standard
library. Use [the CLI for your platform](../README.md) in place of
`slew-cli`. Inspect the project, run until the Greeter LEDs light up, then
check the full board with the [typed SDK](../../../docs/python-sdk.md).

```sh
slew-cli inspect check examples/cli/lumenOS/lumen_soc.lrs
slew-cli sim run examples/cli/lumenOS/lumen_soc.lrs --ticks 20000 --watch '["HEX","LED","HALT"]' --until '{"target":"LED","op":"eq","value":127}'
slew-cli run examples/cli/lumenOS/verify_lumenos.py -- --jobs 4
```

The last command runs in a managed session. To use a standalone client,
run `python3 examples/cli/lumenOS/verify_lumenos.py --jobs 4`. Both commands
use the same verification code and require no SDK installation.

[The verifier](verify_lumenos.py) checks the electrical diagnostics and
logical netlist, compares both ROMs with the image and checks that all five
Wasm tools resolve. It builds a temporary board with [bringup.hex](bringup.hex)
to exercise RV32IM, including all eight multiply and divide operations,
division by zero and signed overflow.

| Stop condition | HEX | LED | HALT |
| --- | --- | --- | --- |
| Bring-up complete | `4C554D31` | `FF` | 1 |
| LumenOS Greeter | `4C4F5331` | `7F` | 0 |
| Shell shutdown | `48414C54` | `FF` | 1 |

`Simulation.run()` stops at the Greeter using an `until` condition on the two
panel probes. `checkpoint()` saves that state once. Four
`batch()` cases send text to the keyboard, run their own shell commands
and check shutdown. Their RAM, keyboard queues and other device state are
independent. The parent stays at the Greeter.

Add `--compare` to replay the same cases with one job and measure the speedup.
The art script takes more ticks than the other three combined. Timings depend
on the host. On Linux, put `--wasm-cache DIR` before `run` for a
[private Wasmtime cache](../../../docs/cli.md#private-wasmtime-cache).
Standalone scripts accept the same option after the script name.

From source, this additional test reads the rendered terminal glyphs, checks
the shell and Fibonacci output, samples the RGB332 sunset and waits for the
buzzer to display the demo tone.

```sh
cargo test --release --locked --offline -p slew-examples lumenos -- --ignored
```

## Rebuild the circuit

```sh
slew-cli run examples/cli/lumenOS/build_lumen_soc.py
slew-cli run examples/cli/lumenOS/build_lumen_soc.py -- --hex examples/cli/lumenOS/bringup.hex --output bringup.lrs
```

The first command regenerates the bundled board. The second creates a separate
diagnostic board. You can also run `python3 examples/cli/lumenOS/build_lumen_soc.py`.
To start a related project with editor stubs, run `slew-cli python init board`.

The [builder](build_lumen_soc.py) calls `Client.create()` with
`main="LumenSoC"` and `id_seed="slew/LumenSoC/v1"`. A single
`Project.edit()` batch places all 13 child definitions and their parts.
Each definition has a temporary alias. `PatchBuilder` places the individual
parts without aliases to preserve their seeded IDs. Wiring follows the
terminal positions and interface offsets in `Project.snapshot()`.

The builder checks the board before saving and after reopening. For an
existing file, the generator passes its original SHA-256 as
`guard.destination_sha256` on the new project's first save to detect
concurrent changes. Protocol 2 rebuilds in the same directory are
byte-identical to each other. The bundled board predates Protocol 2 and
has different persistent component IDs. Choose a separate `--output` to
keep those IDs in the original file. A different output directory can change
the relative Lumen I/O path and the five plugin instance IDs. The fallback
stays empty.

## Explore the hardware

| Region | Built-in circuitry |
| --- | --- |
| Fetch and decode | The PC register, PC + 4 adder, instruction ROM, `ControlUnit` and `ImmGen` select operands and control signals. |
| Execute and commit | `RegFile` implements x1–x31 and hardwires x0 to zero. `ALU_RV32IM`, `BranchComp` and `Writeback` select the result and next PC. |
| Memory | `AddressDecode` checks alignment and permissions. `LoadStoreUnit` handles byte lanes and extension. The data ROM mirrors the 64K × 32 instruction ROM. `DataRAM` combines four synchronous 64K × 8 lanes with separate read and write ports. |
| I/O | `MMIODecode` and `IORead` select and combine device data. `SysControl` drives the panel, halt and reboot. `CycleCounter` implements a 64-bit timer. |

The ROM, RAM, device registers and graphics memory start at `0x00000000`,
`0x10000000`, `0x20000000` and `0x30000000` respectively. Only the terminal,
pixel array, keyboard, real-time clock and buzzer use Wasm. Useful CLI
`watch` targets include `HEX`, `LED`, `HALT`, `PC` and `CycleCounter/Cycles`
(the low 32 bits). Each rising edge advances one cycle.
