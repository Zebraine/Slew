# 0023 — Resolve document ink before caching and produce exact CPU export proofs

## Status

The preview and inspection decision is superseded by [ADR 0024](0024-live-image-preview.md). Extends [ADR 0013](0013-slew-render-extraction-and-headless-rendering.md) and [ADR 0020](0020-stationary-canvas.md).

## Context

The workbench used to choose compact contacts and text as part of bitmap retention. A separately recorded preview could change the detail level, and a retained command list could omit entire stamped bodies. Display density, preview layout and image dimensions serve different purposes. GPU attachments can also blend document colors in a different space from the CPU renderer.

## Decision

- The editor resolves `RenderPolicy` while recording. Match uses viewport zoom and captured device scale for contacts, headings and text eligibility. Full keeps the existing headless detail. Target density sets the physical contrast rim. Selection, appearance guides, focus, background, grid, origin and captured or neutral signals are independent inputs.
- `slew-render::export` owns an immutable working-circuit or appearance snapshot and a validated `ExportFrame`. A size edit contains the intent region. A gesture commits the visible span. Fit measures unclipped document ink and checks fixed-size ink again at the fitted zoom. The application owns capture timing, revision identity and job lifetime.
- Render once into an exact integer-sized premultiplied CPU pixmap. Use that proof for bounded area downsampling, inspection crops and straight sRGBA PNG encoding. Keep the CLI options and the existing desktop preview adapter available.
- The desktop retains ordered stamps, stationary patches and Live text. Exact comparison uses the expanded scene. Composite document ink in premultiplied sRGBA. An sRGB attachment needs a reusable Unorm slot and one final transfer. Ordinary Unorm targets keep direct replay.

## Consequences

The headless crates remain independent of device handles. A proof at the pixel limit occupies 128 MiB before masks, caches and encoding. The caller must bound concurrent full-size work. Live glyph levels and analytic edges can still differ from CPU coverage. A new renderer must verify its attachment transfer and preserve layer eligibility.

## Verification

Renderer tests cover locked aspect rounding, frame precision, Fit, policy changes, label limits, alpha and proof-to-PNG identity. Desktop tests compare resolved stamp order, GPU readback, cold and warm frames, incremental patches, scissor edges, appearance guides and both Unorm and sRGB blends. The comparison separates flat interiors from a one-pixel edge band and checks label, contact and raster coverage locally.
