# 0017 — Share canvas replay, snapshot observation and workspace dispatch

## Status

Accepted, implemented.

## Context

[ADR 0015](0015-gpu-batch-and-wgpu-backend.md) introduced ordered canvas batches and [ADR 0016](0016-multi-backend-shell-preparation.md) separated desktop services and workbench state from GPUI. Embedding a canvas in a larger render pass also requires agreement on texture filtering, clipping, draw order and shader coordinates. A second desktop shell needs to detect newly applied simulation views and route the same workbench actions without replacing the live publisher.

## Decision

- Keep the shelf allocator, padded premultiplied pixels, sampling decisions, replay plan, statistics and WGSL source in `slew_render::gpu_batch`. A backend resolves texture bindings and supplies its own instance type. The planner stages instances in painter order and only combines adjacent quads with the same binding.
- Express the canvas origin, slot and host scissor in physical attachment pixels. The 32-byte frame uniform retains the local viewport size for the grid and uses the whole attachment size for vertex projection. The wgpu adapter owns device resources and can restore the caller's scissor after replay.
- Increment the revision of a `DesktopSession` when its simulation worker applies a delivery. A host can invalidate its canvas on `Refresh::snapshot_applied` or compare revisions across several refreshes. Standalone views with their own publisher can still reset delivery through `WorkspaceState::snapshots`.
- Route actions and collect requests in `slew_app::workspace`. Shells execute the typed effects, including native focus, clipboard and window operations. GPUI retains its widget and texture lifetimes.

## Consequences

The headless renderer can share the exact sampling and clipping policy without depending on a GPU API. Each backend must match the shader uniform layout and provide a full-attachment viewport. A session revision counts accepted presentations, so a latest-only publisher can deliver several clock edges in a single revision. Simulation ordering and pacing are unchanged.

## Verification

Headless tests cover padded uploads, clipping, repeated texture indices, session delivery, action effects and draining every request channel. The offscreen renderer compares an embedded replay against a full frame and verifies scissor restoration with another draw in the same pass. Existing parity and desktop integration tests continue to exercise the full-frame and GPUI entry points.
