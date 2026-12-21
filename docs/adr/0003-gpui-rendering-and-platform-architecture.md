# 0003 — GPUI 0.3 rendering, export, toolchain and platform architecture

## Status

Partially superseded by [ADR 0019](0019-rune-desktop-cutover.md) for the GPUI host and platform backends. CPU export and Rust 1.100.0 remain in use. [ADR 0006](0006-frame-pacing-and-performance.md) updates snapshot cadence and interactive canvas caching.

After Phase 6, the [UI manifest](https://github.com/Zebraine/slew/blob/v0.7.3/crates/logisim-ui/Cargo.toml) retained the three target-specific backends. Selecting only native desktop platforms kept the web backend out of the dependency graph. The [editor](../../crates/slew-editor/) stayed GUI-free. [CI](../../.github/workflows/ci.yml) tested the Agent and file codecs separately, checked desktop engine reports and checked native builds on macOS and Windows. [Release builds](../../.github/workflows/release.yml) compiled the Agent in its own Cargo invocation.

Linux desktop verification covers Wayland and X11. Native UI checks on Windows and macOS, including Windows DPI/IME and macOS termination, remain open. Cross-platform build jobs cannot verify these interactions or physical printer output.

## Context

The [GPUI migration](0001-gpui-backend-migration.md) requires concrete proof that standalone GPUI 0.3 can satisfy `logisim-rs`'s desktop requirements without violating `#![forbid(unsafe_code)]`, breaking existing `egui` coexistence during extraction, or regressing Agent/file determinism.

A Phase 1 technical spike (`experiment/gpui-spike`, commit `24cdbac`, tested on Linux Wayland and X11/Xwayland with AMD RADV Vulkan 1.4.363) empirically established six constraints:

1. **Toolchain**: `gpui-macros 0.3.0` uses `str::trim_prefix`, which fails with `E0658` on Rust `1.99.0` and `1.99.1`, and compiles cleanly on **`rustc 1.100.0`**.
2. **Coexistence conflict with `egui`**: Adding the `gpui_platform 0.3.0` facade alongside `epaint 0.37.0` fails Cargo resolution because `gpui_platform_web` pins `unicode-properties = "=0.1.3"` while `epaint` requires `^0.1.4`. Direct target-specific platform crates (`gpui_platform_linux`, `gpui_platform_macos`, `gpui_platform_windows`) resolve and compile cleanly alongside `egui` via `Application::with_platform(...)`.
3. **Feature unification**: Building GPUI jointly with `logisim-agent` activates `serde_json/preserve_order` (changing JSON object key order while leaving `.lrs` binary bytes identical) and expands `image` codecs beyond PNG.
4. **Canvas painting gaps**: GPUI 0.3 `Window::paint_image` uses linear sampling on Linux wgpu (blurring small nearest-neighbor plugin rasters) and expects straight **BGRA** bytes; `Window::paint_glyph` provides no general rotation transform for 90°/180°/270° circuit/plugin labels, and tight ink bounds helpers are crate-private.
5. **Framebuffer readback**: `Window::render_to_image` is test-only and returns `not implemented` on Linux.
6. **Quit veto**: `Window::on_window_should_close` synchronously vetoes OS close requests on Wayland and X11, whereas direct `App::quit` bypasses the window callback.

## Decision

The following design guided the introduction of GPUI in Phase 3.

| Area | Decision |
| --- | --- |
| **Toolchain** | Raise `rust-toolchain.toml` and workspace `rust-version` to **1.100.0** when adding `gpui = "=0.3.0"` to the workspace (Phase 3), keeping `1.99.0` undisturbed during Phase 2 editor extraction. |
| **Platform crates** | Pin exact `=0.3.0` crates from crates.io. During `egui` coexistence, omit `gpui_platform` and depend directly on target-gated `gpui_platform_linux` (`wayland,x11`), `gpui_platform_macos` (`font-kit`), and `gpui_platform_windows` (default `d3d11` + `gpui/windows-manifest`), initialized via `Application::with_platform(...)`. Keep `#![forbid(unsafe_code)]`. |
| **Agent build isolation** | Keep `logisim-agent` release builds in a separate Cargo invocation (preventing `serde_json/preserve_order` unification from altering Agent JSON key ordering) and add a byte-level snapshot guard if joint builds ever ship Agent artifacts. |
| **Shared display list & PNG/Print export** | Emit a backend-neutral `DrawOp` display list from [`logisim-editor`](0002-editor-core-extraction.md). Render interactively via GPUI `canvas` (`PathBuilder`, `Window::paint_path`, `Window::with_content_mask`), and replay an immutable view snapshot into a bounded CPU buffer (`tiny-skia = "=0.12.0"`) for PNG export, Print preview, private print spooling (`files/print/job.rs`) and headless CI pixel checks. Do not rely on live GPU framebuffer readback. |
| **Document labels & ink bounds** | Use native GPUI `WindowTextSystem` for workbench controls. For **all document/canvas/plugin labels**, shape and rasterize through a shared `cosmic-text = "=0.19.0"` / Swash pipeline producing tight signed pixel ink boxes, CJK/Serif/Monospace fallback, synthetic bold, and lossless 90°/180°/270° quarter turns keyed in `CircuitCache`. |
| **Plugin `Raster v1` bitmaps** | CPU nearest-neighbor pre-scale RGBA8 plugin rasters (up to 640 px per side and 307,200 pixels total) to exact destination physical pixel dimensions, swizzle to straight BGRA, and cache by stable instance slot, revision and physical size with strict memory bounds. |
| **Window close & quit guard** | Use `QuitMode::LastWindowClosed` with a host-owned pending-quit state routed through `Window::on_window_should_close` for window close, menu Exit and quit shortcuts; call `window.remove_window()` only after save completion or explicit discard, never invoking raw `App::quit` while unsaved changes or recovery ownership remain active. |
| **Simulation & input bridge** | Keep `logisim-simulation` on its dedicated thread with ordered commands; bridge snapshots via a bounded-1 `force_send` coalescing channel (`async-channel`) into a GPUI foreground `Context::spawn` task updating a `WeakEntity` + `cx.notify()`. Map GPUI keystrokes explicitly into v17 canonical shortcut chords and Wasm `Keyboard v1` (`InputEvent` + `ReleaseAll`), and isolate text/IME fields via `ElementInputHandler`. |

## Consequences

- **Benefits**: Eliminates platform-dependent framebuffer readback failures; guarantees byte-identical PNG export and print spool output headlessly in CI; delivers pixel-crisp nearest-neighbor plugin rasters and exact rotated CJK/Serif ink bounds; allows incremental migration alongside `egui` with zero registry forks.
- **Costs**: Adds `tiny-skia` (BSD-3-Clause), `cosmic-text` (MIT/Apache-2.0) and `async-channel` (MIT/Apache-2.0) alongside GPUI 0.3 (Apache-2.0) in the desktop/UI crates, requiring corresponding third-party license notices in release packages (including MPL-2.0 source notice for transitive `option-ext` via `zed-font-kit` on Linux/macOS).
- **Platform caveats to validate in CI/release**: Linux Ubuntu 24.04 CI needs `libwayland-dev`, `libxkbcommon-dev`, `libxcb1-dev`, `libxkbcommon-x11-dev`, `libvulkan1` and Noto fonts; macOS 15 arm64 requires full Xcode + Metal toolchain (`metal`/`metallib`); Windows x64 MSVC requires Windows SDK `fxc.exe` in both debug and release builds (for `gpui_renderer_d3d11 0.3.0`). Native macOS Cmd+Q/terminate, Windows DPI/IME, and fractional scaling remain mandatory acceptance checks in Phases 3–6.

## Verification

1. **Spike evidence**: All five P0 gates (vectors/clipping/nearest raster, rotated CJK/Serif text + ink bounds, headless CPU PNG/print parity, Wayland/X11 synchronous close veto, 60 Hz worker wakeup + 43 shortcuts + Wasm `input.wasm` keyboard + UTF-16 IME) passed on Linux Wayland and X11 in `experiment/gpui-spike` (`24cdbac`), with 969 workspace tests passing on Rust `1.100.0`.
2. **Original phase gates**: Phase 2 keeps `logisim-editor` 100% GUI-free under Rust `1.99.0`. Phase 3 introduces Rust `1.100.0` and GPUI 0.3 crates, verifies `cargo tree` isolation for all 17 GUI-free crates, validates isolated Agent JSON byte stability, and exercises cross-OS builds in CI.
