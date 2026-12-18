# 0010 — Exchange host time and audio commands through ABI 4

## Status

Accepted, implemented. Extends [ADR 0005](0005-wasmtime-only-abi4-plugin-runtime.md).

## Context

A host can supply UTC to simulated devices and consume tone commands at a different rate from simulation. Guests must remain isolated and deterministic. A graphics snapshot can skip frames, so using snapshots to detect notes would lose short sequences or replay a note when a window repaints.

## Decision

Keep both capabilities optional and independently versioned. Missing and unknown versions are inactive. A recognized version must pass validation, including the export signatures, memory bounds and payload. Neither extension adds imports or requires a device library.

[Wall clock v1](../../crates/logisim-plugin-api/src/wall_clock.rs) binds a tool to an existing action with an argument. A host explicitly calls `sync_wall_clock(unix_seconds)` to dispatch JSON to matching instances in the active hierarchy. The simulator never reads system time. The Agent supplies no automatic updates.

[Audio v1](../../crates/logisim-plugin-api/src/audio.rs) uses immutable tool configuration, opaque guest state and a previous sequence number. Each LSA1 reply has at most 64 ordered commands, or a bounded error. The simulator skips audio queries in headless mode. In Stable mode it validates commands while staging each changed state, including transitions that leave graphics and ports unchanged. Only a committed transition publishes its commands. Event and Stable share the same per-instance cursor.

`drain_audio()` consumes up to 256 pending commands across the hierarchy in publication order. Each carries the instance path and component ID. Overflow drops the oldest commands. A reset, root change or checkpoint restore discards pending output. Restored, retained and previously muted state establish a fresh cursor before the next transition so old commands stay silent. Cursors and pending output never enter a project or checkpoint.

### Desktop host

The [simulation worker](../../apps/logisim-desktop/src/simulation/worker/engine.rs) checks the active hierarchy for clock bindings when electrical configuration or plugins change. It supplies whole UTC seconds on open, reset and resume while enabled. It skips unchanged seconds and requests a wake just past the next UTC second boundary only for visible, running simulations with clock bindings. A time correction or return from suspension supplies the current second directly. Changes settle through normal propagation and follow [frame pacing](0006-frame-pacing-and-performance.md).

The worker drains committed audio after commands and propagation batches, independently of snapshot delivery. The [desktop output](../../apps/logisim-desktop/src/audio.rs) mixes up to 16 voices keyed by instance path and component ID. Each voice queues up to 255 further notes and drops excess plays. Square, triangle, sine and deterministic noise use two-millisecond linear attack and release ramps. Zero frequency consumes a silent interval. Stop immediately removes one voice and its queue. Pause, suspension, reset, electrical changes, plugin replacement and document changes clear all voices.

Only the desktop depends on `cpal`. The first Play starts a controller that opens the default device, preferring 48 kHz and otherwise using the device rate. It accepts float, signed 16-bit and unsigned 16-bit PCM. Device operations run outside the synthesis lock, which the callback holds for at most 64 frames at a time. The controller releases the stream after five idle seconds and reopens it on demand. Device failure disables playback for that window without affecting simulation. Worker shutdown joins the controller after silencing playback.

## Consequences

Host playback can run independently from simulated cycles. A guest must record accepted commands in its state, use strictly increasing sequence numbers and handle bounded history. A reset pin is an ordinary signal, so the sequence must remain monotonic across pin changes. Simulation Reset starts a new sequence. Removing the optional exports restores the original ABI 4 behavior. Any changed tool definitions still require updating saved projects through the project codec.

## Verification

Exercise malformed exports and frames, a trapping audio callback in headless mode, atomic discard of failed Stable batches and nested instance paths. Check all bundled modules with the ABI and dedicated checkers. Verify the LumenOS Agent scenario and assert the complete boot melody and demo tone through `drain_audio()` in a non-headless release test.

Use an ABI 4 test module to echo UTC into worker snapshots and record ordered Play and Stop events at the sink. Check sample values, timing, mixing, lifecycle cuts, unavailable devices and idle stream release without requiring audio hardware. Open the board in the release desktop and compare its clock to host UTC across a second boundary.
