# Slew examples

Open any of the 16 `.lrs` files here with **File → Open…**. Start with [counter.lrs](counter.lrs) and tick six times to see **3** on the Count probe. Use **Run** for the CPUs and games.

Keep `examples/` beside `plugins/`. Release archives contain the matching Wasm modules. In a source checkout, run `cargo run -p slew-cli -- library sync --lockfile plugins.lock.json` first.

## Boards

| Family | Files | What to try |
| --- | --- | --- |
| Basics | [adder](adder.lrs), [counter](counter.lrs), [register-file](register-file.lrs) | Set A and B, watch a four-bit counter wrap, or write one register and read it through two ports. |
| Single-cycle RISC-V | [single-cycle](single-cycle.lrs), [instruction-coverage](instruction-coverage.lrs), [single-interrupt](single-interrupt.lrs), [nested-interrupt](nested-interrupt.lrs) | Track PC and IR, then trigger the numbered interrupt buttons. |
| Five-stage RISC-V | [ideal-pipeline](ideal-pipeline.lrs), [bubble-pipeline](bubble-pipeline.lrs), [redirect-pipeline](redirect-pipeline.lrs), [dynamic-branch-prediction](dynamic-branch-prediction.lrs), [pipeline-interrupt](pipeline-interrupt.lrs), [pipeline-interrupt-benchmark](pipeline-interrupt-benchmark.lrs) | Compare stalls, forwarding, branch prediction and interrupt handling. |
| G16 | [Snake](game.lrs), [Ping-Pong](ping-pong.lrs) | Run at 4096 Hz, focus the keyboard with Poke and press Space. Use the arrows for Snake or Up/Down and Z/X for the paddles. Enter restarts. |
| LumenOS | [lumen_soc](lumen_soc.lrs) | Run the RV32IM board, focus its keyboard and press Enter to log in. Try `uname`, `py /demo/fib.py` or `py /demo/art.py`. |

## Shared files

- [library/](library/) contains the course datapath and decoder (`course-core.lrs`), pipeline registers (`course-pipeline.lrs`) and G16 processor and peripherals (`g16-core.lrs`). Boards embed read-only snapshots. Open the library itself to edit a definition.
- [assets/](assets/) contains G16 assembly and hex images, LumenOS and diagnostic firmware, and the [course ROMs and manifest](assets/course/).
- [scripts/](scripts/) contains the Python SDK builders and simulation checks. [build_all.py](scripts/build_all.py) rebuilds the libraries first, then every board. Rebuilding overwrites generated projects, so save personal edits elsewhere.

## Run and verify

From the repository or extracted archive root, use Python 3.10+ and the matching CLI. In an archive, replace `slew-cli` with `./slew-cli` on Linux or macOS, or `.\slew-cli.exe` on Windows.

```sh
slew-cli inspect check examples/single-cycle.lrs
slew-cli sim run examples/counter.lrs --ticks 6 --watch '[3]'
slew-cli run examples/scripts/build_all.py -- --verify
python3 examples/scripts/build_all.py --verify --quick
```

Direct Python looks for a local release or debug build, the archive CLI or a CLI on PATH. Set `SLEW_CLI` to select a binary. The managed command uses the CLI's embedded SDK.

`--verify` builds twice, compares bytes, reopens projects, checks dependencies and runs simulation workloads. Add `--quick` to skip the long LumenOS boot and shell checks, or run those separately with `slew-cli run examples/scripts/verify_lumenos.py -- --jobs 4`. Verification is self-contained. For detailed signal replay, pass `--golden-dir DIR` or place the reference traces under `/tmp/slew-examples-golden/`.
