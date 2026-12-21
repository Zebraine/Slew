# 0020 — Retain stationary circuit frames between snapshots

## Status

Accepted.

## Context

The desktop already replays an unchanged frame and caches component bitmaps. A new simulation snapshot used to invalidate the complete recording. Even with a fixed viewport, each frame repeated visibility checks, body lookups, projection, texture resolution and draw planning.

## Decision

- The editor identifies disjoint runs of live ink in painter order. A signal index only accepts values from its original shared projection. Local signal edits require a full recording.
- The headless GPU batcher records wire, junction and port slots alongside a keyframe. An unhighlighted single-bit wire reserves a transparent zero-width stroke immediately before its core for the high-state halo. Compact opaque contacts use the same bitmap swatches as full replay.
- Repaint dynamic bodies and badge candidates in document order. Rebatch changed operations into scratch storage and replace the original ranges only if their local draw and clip sequences still match. Rebuild the keyframe on incompatible changes, including transitions to dashed paths. Pin and probe bodies with hidden values can stay fixed while their ports change.
- The desktop requires an unchanged view and foreground model, including the working circuit revision. Preview, appearance and damage-tracked rendering keep their existing recording paths. Only the desktop owns device resources. The texture cache invalidates binding indices on reset, repacking or another full resolution. A changed target, binding or clipped quad sequence requires full preparation.

## Consequences

Stationary ticks avoid walking static components. Additional memory holds the signal indices, live runs and the last bytes submitted to each instance buffer. New or changing component graphics can still require full replay. The CPU and export paths ignore the live annotations.

## Verification

The desktop offscreen tests compare entire pixel buffers against independent full recordings of the same snapshots. The two texture caches receive matching frame histories so that atlas placement and half-texel sampling ties remain comparable. Tests cover real ticking circuits, Wasm display and keyboard updates, camera and editor changes, preview transitions, cache clears and repacking. Renderer tests check projection identity, halo widths, dash fallback and redundant buffer writes.
