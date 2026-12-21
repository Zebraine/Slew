# 0019 — Make Rune the sole Slew desktop host

## Status

Accepted. This supersedes the decision in [ADR 0018](0018-linux-rune-desktop-shell.md) to retain GPUI as the default and retires the standalone `slew-render-wgpu` backend from [ADR 0015](0015-gpu-batch-and-wgpu-backend.md). The backend-independent GPU batches remain in use.

## Context

[ADR 0016](0016-multi-backend-shell-preparation.md) and [ADR 0017](0017-shared-canvas-replay-and-workspace-dispatch.md) separated desktop sessions, input and canvas replay from the native host. The Linux Rune workbench reached parity for editing, dialogs, simulation and export. Keeping two window hosts and a third rendering path required separate builds, dependency graphs and regression suites.

We chose a breaking cutover to maintain one host, accepting the remaining native Windows and macOS checks and the dependency on pinned Rune scheduling hooks.

## Decision

Commit `e12d085` promoted [Rune](https://github.com/anomalyco/rune) (`anomalyco/rune` pinned at `be5483d`) into the root Cargo workspace. [`apps/slew-desktop`](../../apps/slew-desktop/Cargo.toml) builds the sole desktop executable, `slew`, with Rust 1.100.0. The cutover removed the independent Rune workspace, GPUI 0.3, `crates/slew-ui` and `crates/slew-render-wgpu`. There is no fallback desktop.

- `slew-render` retains scene recording and replay, document text, raster and tile caches, CPU export and the [`gpu_batch` intermediate representation](../../crates/slew-render/src/gpu_batch.rs). The desktop replays the ordered batches through `rune-gpu` in Rune’s render pass.
- `slew-app` owns the GUI-free workbench, input protocol and simulation worker. The desktop injects a [CPAL output](../../apps/slew-desktop/src/audio.rs) through [`AudioSink`](../../crates/slew-app/src/audio.rs). The worker consumes ordered plugin audio commands independently of snapshot delivery and drops the sink on shutdown. Sessions without an injected sink are silent. Audio and windowing libraries stay outside `slew-app` and `slew-cli`.

## Consequences

- The root `Cargo.lock` shrank from 802 to 349 packages. Workspace feature unification no longer enables `serde_json/preserve_order`. The CLI still builds independently.
- [CI](../../.github/workflows/ci.yml) and [release builds](../../.github/workflows/release.yml) dropped the build-time Windows `fxc.exe` and macOS `xcrun metal` requirements in `8c7d128`. Native SDKs and graphics drivers remain necessary for their respective platforms.
- The [refresh query](../../apps/slew-desktop/src/state.rs) uses the pinned host’s hidden `WindowHandle::native_window()`. The [Linux event loop](../../apps/slew-desktop/src/linux.rs) forwards input immediately and delays canvas redraws before drawable acquisition. Recheck refresh, pacing and teardown on each Rune upgrade until public APIs cover these hooks.
- Restoring the previous host would require reverting the workspace, lockfile, desktop and build workflow changes together.

## Verification

- **Linux baseline.** The [matched runs recorded in `5a7eba5`](0018-linux-rune-desktop-shell.md#linux-resource-measurements) used an i5-12600KF and Radeon RX 7700 XT on 240 Hz Niri Wayland. With VSync, the course Pipeline submitted 239.40 frames/s at Fit and 238.97 at 100%. At Fit with a 120 Hz cap, median UI time fell from 1.835 to 1.463 ms and process CPU from 126.48% to 122.48% of one core. RSS was 216.36 MiB versus 220.04 MiB for the earlier Rune build with comparable font residency and 206.28 MiB for GPUI. Paused windows submitted zero frames in two seconds. Performance varies with hardware, workload and cache state.
- **Host migration.** Before promotion, 74 Rune tests and 264 `slew-app` tests passed. Moving seven CPAL tests to the desktop and adding a [worker shutdown test](../../crates/slew-app/src/tests/session.rs) left 81 desktop and 258 passing `slew-app` tests at `e12d085`, with one app benchmark ignored. The stripped Linux desktop was 63,476,104 bytes. Two Wayland Counter launches exited cleanly with workers joined.
- **Offscreen and release checks.** All 81 desktop tests passed normally and with `RUNE_VERIFY_MEMO=1` on both RADV and Mesa Lavapipe. Linux CI installs software Vulkan and uses `SLEW_NO_TEST_IMAGES=1` to retain pixel checks without diagnostic files. Two Linux archives built from the same inputs matched byte for byte. The package test verified the ABI 5 runtime report, bundled modules and example replay.
- **Platform limits.** Interactive verification covers Linux Wayland and Xwayland. Windows x86-64 DX12 and macOS Apple Silicon Metal still require native runners for linking and packaging, and native devices for input, rendering, pacing, accessibility, audio and shutdown checks. Cross-target checks and offscreen Vulkan tests cannot establish these results. See [native Linux checks](../../CONTRIBUTING.md#native-linux-checks) for the opt-in probes.
