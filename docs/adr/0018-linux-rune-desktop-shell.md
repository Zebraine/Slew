# 0018 — Keep Rune as an independent Linux desktop shell

## Status

Superseded by [ADR 0019](0019-rune-desktop-cutover.md). The independent Linux workspace and GPUI default described below were retired. The Linux measurements remain the baseline for the Rune desktop.

## Context

[ADR 0016](0016-multi-backend-shell-preparation.md) and [ADR 0017](0017-shared-canvas-replay-and-workspace-dispatch.md) separated the workbench and canvas replay from their native adapters. Linux now has a second shell that exercises those contracts with real projects. The acceptance criteria are equivalent editor behavior and the same workbench regions. Rune keeps its own widgets, typography and interaction feedback.

## Decision

Keep **GPUI 0.3 as the default production desktop**. Build `apps/slew-rune` as a separate, excluded Cargo workspace with its own `Cargo.lock`. Pin `anomalyco/rune` and its host crates to `be5483d`. The root lockfile, GPUI build and `slew-cli` dependency graph remain unchanged. Rune consumes `slew-app` and `slew-render` directly and encodes ordered canvas batches into the host pass with `rune-gpu`. Its dependency tree excludes `wgpu`, `naga`, `gpui`, `slew-ui` and `slew-render-wgpu`.

Follow [the window pacing policy](0006-frame-pacing-and-performance.md) for both latest-only simulation snapshots and interactive canvas motion. On Linux, Rune lifts its ambient cap during input. The shell therefore forwards input immediately and coalesces pending canvas redraw requests **before** drawable acquisition. Pan, wheel anchors and hover updates share the presentation clock at 60 Hz, 120 Hz by default, or VSync, capped by the reported monitor rate. Press and release remain immediate. The simulator keeps every clock edge.

The optional **Performance Overlay** opens with F12 or the FPS status button. The pointer passes through it. It reports UI cadence, canvas CPU timings, GPU work counts, texture and symbol caches, ticks and circuit size. The toggle is local to the session. The shell leaves shared shortcuts and preference storage unchanged and honors reduced motion.

Keep the main schematic's geometry index and [component tiles](0006-frame-pacing-and-performance.md) across frames. Rune replays retained bodies in order alongside live signals, using the existing atlas and a reusable GPU batch. Below 75% zoom, both scene recording and text replay use [compact detail](0011-low-zoom-rendering-script-sdk-and-routed-authoring.md). Pixel-aligned, opaque contacts share atlas draws with adjacent bodies. Appearance editing, Export Image and its preview keep full detail. Compare the ordered operations and stamps only when Rune can reuse damaged regions.

Memoize workbench regions separately. Foreground workspace mutations advance a version even for unpublished gestures. Simulation delivery has its own revision. The inspector follows each delivery for any selection or active issue. Tick counts and the performance overlay remain independent. On a full redraw, replay the previous GPU buffers only when the foreground and simulation versions, project generation, camera, input, slot, scale, device, format and render target still match. A preview or device release ends reuse.

Share document fonts across the live canvas, icon rasterization and PNG export. Keep the embedded workbench fonts and full image shaders. The headless runtime and JSON probes are opt-in for release builds. Use the default Rune pipeline cache policy on RADV. Size the initial atlas to the workload, append a medium page on overflow and then allocate full pages within the existing page limit. Prune dead bitmap keys periodically without reusing storage referenced by sibling canvases.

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

### Native Pipeline at 240 Hz

The earlier dense-canvas comparison was incomplete. Rune reset its geometry cache every frame and omitted both `slew_render::tile::Bodies` and the live `compact()` hooks used by GPUI. The hierarchical CLI example also exercises a much smaller root circuit than the flat course project with 1,932 components and 1,694 wires.

On 21 December 2026, both Rune releases ran on native Niri Wayland DP-2 at 2560×1440, 240 Hz and scale 1, using the same i5-12600KF and RX 7700 XT. Each run used an isolated profile, a 1256×1371 window, a 930×1259 canvas, foreground VSync pacing and a 32,768 Hz automatic tick target. The [metrics probes](../../CONTRIBUTING.md#native-linux-checks) kept foreground pacing across focus changes. UI FPS counts compositor calls over the final five seconds of each six-second run. CPU medians exclude submission and scanout. GPUI was not rerun.

| Project and zoom | UI FPS before → after | UI ms before → after | Canvas ms before → after | Draws before → after | Actual ticks/s after |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Course](../../examples/course/pipeline-interrupt.lrs) Fit, 20% | 115.03 → 239.99 | 5.759 → 1.415 | 4.672 → 0.586 | 1,388 → 108 | 29,220 |
| Course, 100% | 140.05 → 239.34 | 3.798 → 1.077 | 2.789 → 0.263 | 108 → 88 | 29,136 |
| [CLI](../../examples/cli/pipeline-interrupt/pipeline-interrupt.lrs) Fit, 25.97% | 239.40 → 239.49 | 1.343 → 1.036 | 0.564 → 0.259 | 221 → 106 | 27,223 |

These samples used a stationary camera and no canvas hover. The CLI baseline was repeated because the pointer entered the canvas during the first sample (235.23 FPS). Actual tick rates stayed below the configured target. Each run used one 16 MiB atlas page with no repacks.

At course Fit, median scene recording fell from 3.478 to 0.392 ms. Retaining bodies alone still left 1,129 draws as the renderer alternated between body textures and live contact shapes. Batching aligned contacts with those textures cut preparation and encoding from 0.507 to 0.088 ms. Keep solid wires as instanced segments. The shared CPU wire cache declined the visible run under its normal upload budget. Temporarily increasing that budget to admit the run raised median canvas time to 3.637 ms and reduced cadence to 121.19 FPS.

### Linux resource measurements

On 21 December 2026, a new comparison used `81dd68e` as the Rune baseline and repeated the unchanged GPUI release. The host, native output and window matched the preceding section. Each sequence used a disposable profile and ran separately. A client-local Wayland proxy counted main-surface buffer attaches and kept foreground pacing. The active window lasted four seconds after warm-up. Automatic ticks targeted 32,768 Hz. The 100% shortcut resets the view, which differs from centering it in the timed probe.

Values are **MiB RSS / process CPU % / submissions per second**. One logical core is 100%. Each cell is one sample. GPUI is the rerun alongside the optimized release.

| Active workload | Rune before | Rune after | GPUI |
| --- | ---: | ---: | ---: |
| Course Fit, 120 Hz | 247.28 / 126.48 / 119.98 | 216.36 / 122.48 / 119.98 | 206.28 / 131.71 / 119.97 |
| Course 100%, 120 Hz | 222.87 / 122.20 / 119.95 | 197.50 / 117.95 / 119.95 | 179.04 / 119.47 / 119.97 |
| Course Fit, VSync | 219.36 / 150.96 / 233.18 | 190.86 / 145.44 / 239.40 | 174.40 / 160.21 / 234.69 |
| Course 100%, VSync | 223.24 / 146.23 / 237.46 | 196.59 / 136.23 / 238.97 | 181.54 / 136.72 / 239.44 |
| Counter, 120 Hz | 130.87 / 24.75 / 120.24 | 128.98 / 19.50 / 120.24 | 117.06 / 15.00 / 119.97 |
| LumenSoC Greeter, 120 Hz | 188.82 / 125.73 / 119.98 | 184.70 / 118.98 / 119.98 | 191.98 / 128.46 / 120.21 |

All paused windows submitted zero frames over two seconds. Rune sampled 0.5% process CPU in each optimized paused case, one scheduler accounting tick. Active Course Fit at 120 Hz spent about 99% on simulation and 23.68% on the main thread, down from 27.28% on the main thread. Counter still used more CPU than GPUI. In the steady Counter test, 145 of 158 UI nodes belonged to stable memoized regions. The offscreen suite checked stale reuse and pixel-identical replay on a full redraw.

The separate `verify` builds measured median UI and canvas CPU times. At Course Fit, 120 Hz, UI fell from 1.835 to 1.463 ms and canvas from 0.670 to 0.662 ms. In the six-second VSync probes, Fit reached 238.84 FPS at 1.440 ms UI and 0.645 ms canvas. Centered 100% reached 239.61 FPS at 1.079 ms UI and 0.287 ms canvas. Neither met the configured tick target. Active atlas capacity fell from 16 MiB to 1 MiB on Counter, 4 MiB at Course Fit and at most 8 MiB on reset 100% and Greeter, with zero repacks. Greeter used one extra draw with two pages. These are GPU capacities, separate from host RSS.

The default stripped executable fell from 65.49 to 63.41 MB. GPUI was 50.17 MB. Blank launches to first attach with fresh caches were 252.30, 227.57 and 195.07 ms for Rune before, Rune after and GPUI respectively. The two warm restarts averaged 62.10, 40.03 and 105.26 ms. The system page cache remained intact. ThinLTO increased stripped size slightly and raised sampled RSS. Removing embedded fonts changed English label widths. Disabling full shaders skipped image primitives.

**Memory attribution.** The unchanged GPUI Fit 120 Hz result also dropped from 228.68 to 206.28 MiB. In a repeat of the original Rune binary, mapped CJK pages fell from 46.18 to 19.91 MiB, matching the optimized result. That repeat used 220.04 MiB RSS versus 216.36 MiB optimized, a 3.68 MiB difference. At Fit VSync the comparable difference was 3.72 MiB. At Fit 120 Hz anonymous RSS fell from 72.35 to 68.23 MiB, while PSS rose from 201.12 to 201.97 MiB. The optimized process still had 48.75 MiB of executable pages resident versus 33.11 MiB for GPUI. Application changes alone cannot explain the raw 30.92 MiB RSS difference.

**Switching.** The 30-project and 30-circuit soak measured +19.57 and 0.00 KiB/cycle before, then +64.40 and −2.26 KiB/cycle after, using returns 10–30. The optimized project sample stayed at 280,328 KiB from return 22 through 30. Counter and Lumen return frames held one page of 1 and 4 MiB respectively, with no repacks or dedicated textures. A diagnostic extension to 90 project returns measured +3.84 KiB/cycle over 10–60, released about 50 MiB between 63 and 64, then grew +47.18 KiB/cycle over 70–90. Heap and anonymous residency fell together during the release. These finite samples show reclamation and variable growth. They do not prove long-term stability or identify an unbounded cache.
