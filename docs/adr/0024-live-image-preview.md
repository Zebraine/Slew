# 0024 — Replay the export frame on the GPU and encode only on request

## Status

Accepted. Replaces the desktop preview portion of [ADR 0023](0023-export-frame-and-render-policy.md).

## Context

Rendering a full PNG-sized proof on each framing change delayed input feedback. Reducing that proof to the dialog size averaged away single-pixel grid dots. A label over the file raster budget could also prevent the entire preview from updating.

## Decision

Keep one export camera and a clean, matched render policy. Follow the displayed simulation snapshot within the same circuit and instance until Export freezes the draft. The desktop reuses a dedicated Rune canvas and scene caches for the preview. It clips the document to the letterboxed frame, renders small grid dots at device resolution and keeps the border and checkerboard outside the document scene.

Export submits the frozen scene, frame, policy and font inventory to a single bounded worker for CPU rendering and PNG encoding. Keep exact label masks when feasible. Oversized screenshot glyphs can use a smaller raster at the same layout size. The CLI retains its existing limits.

## Consequences

Framing requires no output-sized pixmap or debounce. The dialog owns extra GPU resources until the slot disappears or the device changes. Live text and grid coverage can differ from the PNG at different pixel densities. Failed exports and cancelled file choices preserve the editable draft.

## Verification

Offscreen tests read the preview immediately after gestures, compare grid and label pixels with Full HD and 4K PNGs and check transparent output. Application tests exercise snapshot freezing, cancellation, replacement and retry. The mapped Rune dialog probe pans and zooms the preview.
