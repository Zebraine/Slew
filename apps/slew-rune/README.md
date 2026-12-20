# Slew for Rune

This Linux desktop shell shares Slew’s workspace, simulation, and canvas replay.
It builds as a standalone Rust 1.100.0 workspace with its own lockfile and a
pinned Rune revision (`be5483d`). GPUI 0.3 remains the production desktop.
See [ADR 0018](../../docs/adr/0018-linux-rune-desktop-shell.md) for the Linux
measurements and the remaining Windows and macOS checks.

## Build and launch

Run these commands from the repository root.

```sh
cargo build --manifest-path apps/slew-rune/Cargo.toml --locked --release

# Report the Wasmtime plugin ABI and private disk-cache support without a display.
apps/slew-rune/target/release/slew-rune --print-plugin-runtime

# Start a blank project, or open a file on Wayland or X11.
apps/slew-rune/target/release/slew-rune
env -u DISPLAY apps/slew-rune/target/release/slew-rune examples/cli/counter.lrs
env -u WAYLAND_DISPLAY apps/slew-rune/target/release/slew-rune examples/cli/counter.lrs
```

See the [Linux build requirements](../../README.md#build-from-source).
On Wayland and X11, camera motion and live snapshots share the window's
60 Hz, 120 Hz (default) or VSync policy. A known monitor rate caps submissions.
Pointer samples and wheel deltas take effect immediately, even when several
arrive before the next redraw. Reduced motion follows both the application
preference and the desktop setting.

## Performance Overlay

Press **F12** in the workbench or click **FPS** in the status bar to toggle
the overlay. A custom F12 binding takes precedence. The overlay starts off
each session and leaves preferences and projects unchanged. Pan, zoom and
select through the card in the upper right of the canvas. While the card
is visible, it replaces the status bar's rate readouts.

The card shows UI submissions per second and their mean interval, CPU time
to prepare and encode the last canvas pass, GPU draws and instances, atlas
pages, entries and MiB, dedicated textures, symbol cache entries and MiB,
target and actual ticks per second, and active circuit component and wire
counts. Idle windows can show zero FPS. The overlay uses existing workbench
polls and does not wait for the GPU or request continuous redraws.

## Offscreen Vulkan tests

A Vulkan driver is required even on headless Linux. Use an isolated profile
so tests cannot read or modify your normal settings.

```sh
sandbox=$(mktemp -d)
env -u DISPLAY -u WAYLAND_DISPLAY XDG_CONFIG_HOME="$sandbox/config" \
  XDG_CACHE_HOME="$sandbox/cache" XDG_DATA_HOME="$sandbox/data" \
  XDG_STATE_HOME="$sandbox/state" XDG_RUNTIME_DIR="$sandbox" \
  cargo test --manifest-path apps/slew-rune/Cargo.toml --locked
```

The live schematic caches static component bodies and keeps ports and wires
live. Below 75% zoom it uses compact contacts and omits labels below three
physical pixels per em. Export Image and its preview retain full detail.
Rune compares pictures only when partial damage is enabled. Reusing a region
requires matching slot geometry, scale, document generation, snapshot
revision, detail level, ordered operations and retained stamps. Export Image
draws both canvases in full, including the first full redraw on return to the
workbench. Rune currently draws whole frames on discrete GPUs. The damage
test also exercises partial redraws on these systems by explicitly arming
rectangles on the offscreen renderer. The Linux accessibility bridge follows the session's AT-SPI status.

The offscreen tests write the embedded GPU viewport, CPU reference and
fourfold amplified RGB difference to `apps/slew-rune/target/parity/`.
Run `cargo test --manifest-path apps/slew-rune/Cargo.toml verification::canvas -- --nocapture`
with the isolated environment above for the per-scene measurements. Each
pixel must match in all four channels to count toward the ±4 percentage.
Set `SLEW_NO_TEST_IMAGES=1` to run pixel assertions without writing diagnostic PNGs.
Live glyphs and analytic stroke coverage can differ from tiny-skia at low zoom.

## Native Linux checks

Use a disposable desktop profile and an isolated compositor for native checks.
The verification commands can change settings, open example projects and
play sound. From the repository root, use the release binary as follows.

```sh
rune=apps/slew-rune/target/release/slew-rune
"$rune" --verify smoke examples/cli/counter.lrs
"$rune" --verify pacing examples/cli/counter.lrs
"$rune" --verify soak examples/cli/counter.lrs
"$rune" --verify observe examples/cli/counter.lrs
"$rune" --verify sunset examples/cli/lumenOS/lumen_soc.lrs
"$rune" --verify metrics examples/cli/pipeline-interrupt/pipeline-interrupt.lrs
"$rune" --verify metrics-fit examples/course/pipeline-interrupt.lrs
"$rune" --verify metrics-100 examples/course/pipeline-interrupt.lrs
```

Smoke checks text editing, a clock hit and a menu on the mapped window.
Pacing samples the three rate policies, inactivity, hiding and resumption.
Soak logs 30 project and 30 circuit round trips. The symbol count records
cache misses that produced images since the last cache clear. Observe starts
automatic ticks and reports actual focus, visibility and presentation counts
while you switch workspaces. Sunset runs the LumenOS art demo. Metrics logs
elapsed time for canvas preparation and encoding, and the total runtime update
plus compositor time. These times exclude queue submission and presentation.
Close observe, sunset and metrics through the window manager.

`metrics-fit` and `metrics-100` select Fit or a centered 100% view, use the
foreground VSync policy with a 32,768 Hz tick target and exit after six
seconds. These probes keep the publisher active across keyboard focus changes.
Use a visible window on the intended output. Discard the first second, then
divide the change in frame count by the change in elapsed seconds (`time`).
`canvas_ms` covers scene recording, batching and `encode_ms`, which includes
`prepare_ms`. The refresh timer includes hover work. The log also records
submitted draws and instances, atlas occupancy and dedicated texture counts.
