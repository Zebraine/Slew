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

The default release strips symbols and supports native windows and
`--print-plugin-runtime`. To profile with symbols, add
`--config 'profile.release.package.slew-rune.strip="debuginfo"'` to the build.
The optional `verify` feature enables native probes, Rune headless support
and JSON inspection. Tests automatically enable headless support and
accessibility JSON.
Metal dependencies are macOS-only. Keep the embedded fonts for consistent
English metrics and the full shaders for image primitives such as icons.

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

Repeat the test command with `RUNE_VERIFY_MEMO=1` to rebuild cached UI
subtrees for comparison. The harness checks for stale reuse on every draw.
The menu bar, toolbar, project browser, inspector and static footer controls
can skip rebuilding on a tick. Selected signals and issue details follow
delivered snapshots. Tick counts and the overlay update independently.

The live schematic caches static component bodies and keeps ports and wires
live. Below 75% zoom it uses compact contacts and omits labels below three
physical pixels per em. Export Image and its preview retain full detail.
Rune compares pictures only when partial damage is enabled. Reusing a region
requires matching slot geometry, scale, document generation, snapshot
revision, detail level, ordered operations and retained stamps. Export Image
draws both canvases in full, including the first full redraw on return to the
workbench. On discrete GPUs Rune draws whole frames. A matching canvas key
and render target allow direct replay of the prepared GPU buffers during
chrome-only redraws. The offscreen tests exercise both policies, including
pixel equality on replay and invalidation on a real clock tick.

The live canvas, icon rasterizer and PNG exporter share document fonts.
The symbol cache keeps up to 256 images or 8 MiB. The schematic atlas
starts with a 512 or 1024 pixel square page. A second page uses 1024
pixels per side, and further pages use 2048. Atlas bytes describe GPU
texture capacity. Process RSS measures resident host pages separately.
The Linux accessibility bridge follows the session's AT-SPI status.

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
play sound. Build the probe binary separately from a normal release.

```sh
cargo build --manifest-path apps/slew-rune/Cargo.toml --locked --release --features verify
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
submitted draws and instances, atlas occupancy, dedicated texture counts
and resident symbol entries. A prepared replay records zero batch and
prepare time. Cumulative rasterizations in the soak log count cache misses.

## Linux release measurements

On 21 December 2026, Rune ran on an i5-12600KF and RX 7700 XT under
native 240 Hz Niri Wayland. It submitted 239.40 FPS at Fit and 238.97
FPS at 100% on
`examples/course/pipeline-interrupt.lrs`. With 120 Hz pacing at Fit,
median UI time fell from 1.835 to 1.463 ms and process CPU from 126.48%
to 122.48% (100% is one logical core). Both paused views submitted zero
frames in two seconds. The stripped default binary is 63.41 MB, and
two warm blank launches took 39.15 and 40.90 ms.

The same Fit run used 216.36 MiB RSS versus GPUI's 206.28 MiB.
With comparable font residency, the original Rune binary used 220.04 MiB.
See the [matched measurements](../../docs/adr/0018-linux-rune-desktop-shell.md#linux-resource-measurements)
for memory attribution, launch conditions and the other workloads.
