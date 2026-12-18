# 0006 — Window frame pacing and circuit rendering

## Status

Accepted. Updates [ADR 0003](0003-gpui-rendering-and-platform-architecture.md) for live presentation.

## Context

A fixed sleep after producing each snapshot adds projection time to the frame period. Fractional panning multiplies grid primitives, and a fitted circuit can contain thousands of tiny paths. Shaping all labels at each intermediate zoom scale makes camera motion particularly expensive. Electrical commands and clocks must keep their order and retain their own budgets.

## Decision

Store `appearance.max_frame_rate` in preferences v18 as `60-hz`, `120-hz` (default) or `vsync`. A fixed cap uses the longer of its period and the known display interval. VSync uses the display interval or native frame opportunities when no interval is reported. Without either source of timing the standalone publisher falls back to 60 Hz. Keep native presentation modes unchanged.

The window supplies a common phase origin. Compute the next deadline from integral nanoseconds and the slot number, skipping expired slots. Allow up to 350 microseconds of early dispatch. The simulation worker receives visibility and cadence through a separately versioned mailbox. One outstanding request is released by a native frame callback. Inactive windows slow to at most 30 Hz and hidden windows suspend periodic snapshots. User actions, pauses and faults can still publish a final state. A running unsettled transition can show progress after 100 ms. Idle views need no repeating UI timer. The standalone publisher uses the same cadence policy and is independent of the desktop worker.

Share wire and port indices for one circuit context. A snapshot holds immutable raw net samples and shared device graphics. Resolve strings on demand. Retain the settled boundary between clock edges, including when yielding early for a presentation deadline.

The GUI-free editor queries a world-space bounding volume hierarchy for candidates in document order. A change to the working circuit, including a drag preview, replaces the geometry generation. Zoom changes the query and the validity of bounds that include fixed-pixel strokes and overlays. GPUI inserts transparent component images in place of eligible static operations, keeping live ports, selections and other overlays in order. Oversized bodies and unsupported operations still use the original drawing path. Grid pixels and small circles use separate device-scale images. CPU export and printing record a complete scene independently.

Shape each document label at a reference size of 48 pixels and cache glyph origins, advances and ink bounds in em units. Live labels and retained bodies use the smallest raster level at or above the requested size or zoom. Draw each tile at the current logical scale. CPU export and retained body composition rasterize text at their exact output resolution with the same layout.

## Consequences

Camera motion and rest share the same label and body images. After 95 ms without input only grid, circle and wire coverage needs refinement. The measured component bounds remain valid. A positive list limits retained bodies to state-independent ink. Adding a live visual to a listed kind requires revisiting eligibility. Retention can be disabled at the canvas sink without changing the document, simulation or export path.

Per-sink retained payload limits total 105 MiB, including up to 32 MiB for bodies, 16 MiB for plugin images, 12 MiB for grids and sprites, 37 MiB for text and glyphs and 8 MiB for scene scratch space. Separate entry limits bound indexing overhead. These limits exclude driver allocations, live documents, simulator memory and transient export buffers. Monitor process peak RSS in addition to the cache limits.

## Verification

Test v17 migration, strict enum parsing, independent tick settings, rational deadlines, stale callbacks, stopped and hidden views, projection values and manual stepping. Compare grid coverage across tile boundaries and device scales. Check retained ink order, invalidation and numeric glyph pixels. Measure release GPUI frames on native course projects at fixed caps and VSync, recording refresh interval, foreground work, simulation throughput, peak RSS and idle redraws. Check both settings languages and PNG export.
