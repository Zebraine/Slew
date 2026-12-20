# Slew for Rune

This Linux desktop shell shares Slew’s workspace, simulation, and canvas replay.
It builds as a standalone Rust 1.100.0 workspace with its own lockfile and a
pinned Rune revision. Run these commands from the repository root.

```sh
cargo build --manifest-path apps/slew-rune/Cargo.toml --locked --release

# Offscreen tests need a Vulkan driver, including on headless machines.
sandbox=$(mktemp -d)
env -u DISPLAY -u WAYLAND_DISPLAY XDG_CONFIG_HOME="$sandbox/config" \
  XDG_CACHE_HOME="$sandbox/cache" XDG_DATA_HOME="$sandbox/data" \
  XDG_STATE_HOME="$sandbox/state" cargo test --manifest-path apps/slew-rune/Cargo.toml --locked

# Start a blank project, or open a file on Wayland or X11.
apps/slew-rune/target/release/slew-rune
env -u DISPLAY apps/slew-rune/target/release/slew-rune examples/cli/counter.lrs
env -u WAYLAND_DISPLAY apps/slew-rune/target/release/slew-rune examples/cli/counter.lrs
```

See the [Linux build requirements](../../README.md#build-from-source).
Use `--print-plugin-runtime` for a headless ABI and module cache check.

## Canvas and Linux verification

The compositor records the main schematic before drawing. Rune may reuse
unchanged regions only when the slot geometry, scale, document generation,
snapshot revision and ordered drawing operations still match. Export Image
draws both canvases in full, including the first full redraw on return to the
workbench. Rune currently draws whole frames on discrete GPUs. The damage
test also exercises partial redraws on these systems by explicitly arming
rectangles on the offscreen renderer. The Linux accessibility bridge follows the session's AT-SPI status.

The offscreen tests write the embedded GPU viewport, CPU reference and
fourfold amplified RGB difference to `apps/slew-rune/target/parity/`.
Run `cargo test --manifest-path apps/slew-rune/Cargo.toml verification::canvas -- --nocapture`
with the isolated environment above for the per-scene measurements. Each
pixel must match in all four channels to count toward the ±4 percentage.
Live glyphs and analytic stroke coverage can differ from tiny-skia at low zoom.

Use a disposable desktop profile and an isolated compositor for native checks.
The verification commands can change settings, open example projects and
play sound. From the repository root, use the release binary as follows.

```sh
rune=apps/slew-rune/target/release/slew-rune
"$rune" --verify smoke examples/cli/counter.lrs
"$rune" --verify soak examples/cli/counter.lrs
"$rune" --verify observe examples/cli/counter.lrs
"$rune" --verify sunset examples/cli/lumenOS/lumen_soc.lrs
"$rune" --verify metrics examples/cli/pipeline-interrupt/pipeline-interrupt.lrs
```

Smoke checks text editing, a clock hit and a menu on the mapped window.
Soak logs 30 project and 30 circuit round trips. The symbol count records
cache misses that produced images since the last cache clear. Observe starts
automatic ticks and reports actual focus, visibility and presentation counts
while you switch workspaces. Sunset runs the LumenOS art demo. Metrics logs
elapsed time for canvas preparation and encoding, and the total runtime update
plus compositor time. These times exclude queue submission and presentation.
Close the last three modes through the window manager.
