# 0018 — Keep Rune as an independent Linux desktop shell

## Status

Accepted, Linux parity implemented; cross-platform cutover deferred

## Context

[ADR 0016](0016-multi-backend-shell-preparation.md) and [ADR 0017](0017-shared-canvas-replay-and-workspace-dispatch.md) separated the workbench and canvas replay from their native adapters. Linux now has a second shell that exercises those contracts with real projects. The acceptance criteria are equivalent editor behavior and the same workbench regions. Rune keeps its own widgets, typography and interaction feedback.

## Decision

Keep **GPUI 0.3 as the default production desktop**. Build [`apps/slew-rune`](../../apps/slew-rune/README.md) as a separate, excluded Cargo workspace with its own `Cargo.lock`. Pin `anomalyco/rune` and its host crates to `be5483d`. The root lockfile, GPUI build and `slew-cli` dependency graph remain unchanged. Rune consumes `slew-app` and `slew-render` directly and encodes ordered canvas batches into the host pass with `rune-gpu`. Its dependency tree excludes `wgpu`, `naga`, `gpui`, `slew-ui` and `slew-render-wgpu`.

Follow [the window pacing policy](0006-frame-pacing-and-performance.md) for both latest-only simulation snapshots and interactive canvas motion. On Linux, Rune lifts its ambient cap during input. The shell therefore forwards input immediately and coalesces pending canvas redraw requests **before** drawable acquisition. Pan, wheel anchors and hover updates share the presentation clock at 60 Hz, 120 Hz by default, or VSync, capped by the reported monitor rate. Press and release remain immediate. The simulator keeps every clock edge.

The optional **Performance Overlay** opens with F12 or the FPS status button. The pointer passes through it. It reports UI cadence, canvas CPU timings, GPU work counts, texture and symbol caches, ticks and circuit size. The toggle is local to the session. The shell leaves shared shortcuts and preference storage unchanged and honors reduced motion.

## Consequences

- The isolated workspace requires a separate locked build and test run. GPUI releases can continue independently.
- On the pinned Rune revision, the public display type lacks refresh information. The shell queries the safe but `doc(hidden)` `WindowHandle::native_window()` at startup and during maintenance to follow monitor changes. Its Linux event loop also depends on the pinned host's window dispatch and teardown behavior. Recheck both on every Rune upgrade and prefer upstream public scheduling support when available.
- Before considering production cutover, verify input, rendering, pacing, accessibility, audio and shutdown on **native Windows DX12 and macOS Metal devices**, and replace the hidden refresh query with an **upstream public Rune refresh-rate API**. Shader translation and Linux Vulkan tests cannot establish those results.

## Verification

### Linux behavior

- Native Rune `TextEdit` handles focus, composition, selection and clipboard operations. The split workbench persists its dividers and supports cascading menus, cached toolbar icons and circuit thumbnails, and drag-to-canvas placement. The full inspector and guarded host dialogs use shared models. Virtual lists handle 4,096 truth-table rows and a file picker with over 10,000 entries.
- Default, Ayu, Gruvbox, Nord, Catppuccin and Solarized support Light and Dark modes, separate custom colors per mode, scale and density controls, and shortcut conflict resolution. Offscreen Vulkan tests exercise all twelve palettes, keyboard and pointer overlay toggles, pointer pass-through and rapid mixed camera input with Rune identity diagnostics enabled.
- Wayland and Xwayland smoke checks exercised resizing, text and canvas input. Wayland checks covered 1.25×, 1.5× and 2.0× scaling. AT-SPI registry traversal verified an accessible window and children. Injected IME events and tree inspection leave external input method and screen reader usability to manual evaluation.
- `lumen_soc.lrs` reached the Greeter and Sunset demo. ALSA routed non-silent 48 kHz stereo PCM to PipeWire. In a single release process, 30 project round trips and 30 circuit round trips kept one 16 MiB atlas page and no dedicated textures at return points. RSS slopes over returns 10–30 were +23.14 KiB per project cycle and 0.00 per circuit cycle. Longer runs should monitor the small positive project slope.

### Linux release measurements

Measurements on 20 December 2026 used an i5-12600KF, Radeon RX 7700 XT and RADV. Both releases ran separately on the same nested Niri 2375×1371, 60 Hz output with isolated profiles. Each Pipeline motion run used five seconds of middle-button panning at 120 samples/s with wheel zoom around 0.25×. The setting was 120 Hz. FPS counts Mesa Wayland buffer attaches. Intervals are between submissions, and process CPU uses 100% per logical core. These short samples measure client work and exclude scanout latency.

| Pipeline motion | Frames | FPS | Interval p50 / p95 (ms) | CPU | Main thread (ms/frame) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Earlier Rune | 601 | 120.2 | 8.319 / 8.837 | 21.4% | 1.782 |
| Earlier GPUI 0.3 | 301 | 60.2 | 16.654 / 17.505 | 17.2% | 2.657 |
| Bounded Rune | 300 | 60.0 | 16.662 / 17.370 | 12.0% | 2.022 |
| GPUI 0.3 rerun | 300 | 60.0 | 16.663 / 17.675 | 17.0% | 2.685 |

The rerun produced the same submission count with 29% less process CPU than GPUI and 44% less than the earlier Rune result. The fresh-profile motion RSS samples were 213.50 MiB for Rune and 210.12 MiB for GPUI. Two additional warm blank starts varied from 52.05 to 132.41 ms for Rune and 98.42 to 101.74 ms for GPUI. Launch and memory advantages are sensitive to session and cache history.

Separately, the native 240 Hz Wayland output produced 182 compositor calls in 1,508 ms at 120 Hz and 361 in 1,500 ms at VSync. Median buffer intervals were 8.322 and 4.153 ms respectively. This was a live Counter pacing check with controlled focus and visibility, separate from the nested pointer test. A concurrent build coincided with a slower VSync sample of 257 calls in 1,501 ms.

The earlier release comparison at `74211fd` also measured the following trade-offs.

| Measurement | Rune | GPUI 0.3 |
| --- | ---: | ---: |
| Blank launch to first attach, cold profile | 222.55 ms | 139.99 ms |
| Blank launch, two warm restarts | 49.55 / 53.70 ms | 93.82 / 93.69 ms |
| Stripped executable | 65.21 MB | 50.17 MB |
| Counter, active RSS / process CPU at 120 Hz setting | 146.86 MiB / 11.50% | 152.34 MiB / 8.75% |
| LumenSoC, active RSS / process CPU at 120 Hz setting | 199.27 MiB / 115.24% | 233.14 MiB / 116.49% |
| Dense Pipeline 0.25×, canvas p50 / p95 | 0.573 / 0.865 ms | 0.905 / 1.449 ms |

Rune had lower active RSS across the earlier matched workloads, a slower cold launch and higher Counter CPU. The canvas timings came from separate instrumented runs with different clocks and scopes. Rune measured elapsed recording through encoding, while GPUI used main-thread CPU for scene and paint under a debugger.

With `retained-paint`, warmed toolbar work reused 165–175 of 201 nodes. Mean main-thread time in the before/after comparison fell from 1.540 to 1.410 ms per submission (8.4%). A noisier same-binary on/off check supported this direction. Although `partial-damage` is enabled, Rune selected whole-frame redraws on this discrete GPU. Offscreen Vulkan tests explicitly exercised partial redraw and invalidation on scene, snapshot and geometry changes. Native partial-update savings remain unmeasured.
