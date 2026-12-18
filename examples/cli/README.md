# CLI showcase

Run these commands from the extracted package or repository root. Keep
`examples/` and `plugins/` together. For `logisim-cli`, use `./logisim-cli`
in a Linux or macOS package, `.\logisim-cli.exe` on Windows or
`./target/release/logisim-cli` after building from source with
`cargo build --release --locked --offline -p logisim-cli`.

## Try the counter

```sh
logisim-cli inspect check examples/cli/counter.lrs
logisim-cli sim run examples/cli/counter.lrs --ticks 6 --watch '[3]'
logisim-cli run examples/cli/build_showcase.py
```

The first two commands work without Python. The third runs the
[showcase verifier](build_showcase.py) with Python 3.10+ and the matching
[typed SDK](../../docs/python-sdk.md). Read the script output in `data.stdout`.
It checks each probe, converts a temporary copy to legacy XML, repeats the
simulation and converts back to byte-identical native bytes.

| Native project | Verified behavior |
| --- | --- |
| [counter.lrs](counter.lrs) | After six ticks, the four-bit Count probe reads 3 (`0011`). |
| [adder.lrs](adder.lrs) | Set A to 5 and B to 3. The Sum probe reads 8 (`1000`). |
| [register-file.lrs](register-file.lrs) | Set Read address A to 1 and send the course plugin's `write` action with argument `1 DEADBEEF`. Read A returns `0xDEADBEEF`. |

Use `--` to pass script arguments. To keep the three legacy copies, choose a
directory without existing showcase files. To export only one project, use
`convert`. The CLI rebases plugin paths and preserves persistent IDs.

```sh
logisim-cli run examples/cli/build_showcase.py -- --export-legacy legacy-copies
logisim-cli convert examples/cli/adder.lrs --output adder-copy.circ
```

## Explore larger designs

- [LumenOS on RV32IM](lumenOS/README.md) builds a 14-circuit board, boots a
  self-test and runs four shell sessions from one login checkpoint.
- [Interrupt pipeline](pipeline-interrupt/README.md) compares three routing
  and hierarchy presets against the course CPU through three nested interrupts.

```sh
logisim-cli run examples/cli/lumenOS/verify_lumenos.py -- --jobs 4
logisim-cli run examples/cli/pipeline-interrupt/build_pipeline_interrupt.py -- --verify --output cpu.lrs
```

## Write your own script

```sh
logisim-cli python init demo
logisim-cli run demo/circuit.py
```

Open the new `demo` directory in your editor for Pyright configuration,
`typings/logisim_cli.pyi` and a working inverter. Use `managed()` with
[`logisim-cli run`](../../docs/cli.md) for trusted scripts.

All four examples also run directly, for example
`python3 examples/cli/build_showcase.py`. The [shared helper](showcase_sdk.py)
uses an importable `logisim_cli` or exports it with `logisim-cli python sdk`
in a temporary directory. The SDK's `Client` starts and closes the standalone
service. No third-party Python packages are required.
