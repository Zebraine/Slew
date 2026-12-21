# 0002 — Extract the editor before replacing the desktop shell

## Status

Accepted. Extraction is complete.

The [editor](../../crates/slew-editor/src/editor.rs) owns transactions and gestures. The [GPUI workbench](https://github.com/Zebraine/slew/tree/v0.7.3/crates/logisim-ui) translated native input and rendered the shared scene. Phase 6 moved regression cases for input capture, grouped edits, cached geometry and connected components into [editor interaction tests](../../crates/slew-editor/src/editor/tests.rs), [project history tests](../../crates/slew-editor/src/project/tests.rs), [drawing tests](../../crates/slew-editor/src/drawing/tests.rs) and [inspector tests](https://github.com/Zebraine/slew/blob/v0.7.3/crates/logisim-ui/src/inspector/tests.rs).

## Context

The original editor handled gestures alongside egui input, geometry and drawing. Its [session](../../crates/slew-editor/src/editor/session.rs) keeps a working circuit separate from the project during edits. Its [history](../../crates/slew-editor/src/editor/history.rs) groups changes across editing surfaces. The original interaction tests checked behavior that could easily change if each frontend implemented editing independently.

## Decision

Create `crates/logisim-editor` as a GUI-free crate in Phase 1 of the [GPUI migration](0001-gpui-backend-migration.md). Move behavior in small steps and connect each step to the current egui frontend before continuing. Only start the GPUI frontend after the extraction works under the existing tests.

| Responsibility | Editor contract |
| --- | --- |
| Transactions | Move `EditSession`, snapshots and `History` together. Preserve working-copy synchronization, active instance paths, selection, grouped property edits, cancellation and undo/redo. Navigation alone leaves redo intact. |
| Geometry and interaction | Own viewport transforms, pan, zoom, grid snapping, hit-testing, selection and gesture state. Reuse core routing and normalization rules. Use framework-independent points, rectangles, keys, modifiers and pointer events. |
| Appearance and clipboards | Own the appearance editor model, artwork selection and port bindings. Preserve circuit and appearance clipboards, paste offsets and identity allocation. Keep wires at their original coordinates when ports change or the default appearance is restored. |
| Shortcuts and i18n | Share command resolution, scope, translation lookup and formatting. Reuse the v17 preference model and stable command IDs. Keep user text and file identifiers unchanged. Use each plugin's own dictionary with its original text as fallback. |
| Canvas | Emit an ordered scene through `CanvasSink` using `DrawOp` values for geometry, styles and text. This scene intermediate representation allows a recording sink in tests and a painter per frontend. Share coordinates and paint order for circuits, artwork, plugin graphics, signals and overlays. |

Frontends translate platform events, provide text measurements and paint the scene. They own windows, focus, widgets, font resources and system clipboard access. Keep framework objects out of editor data, public APIs and dependencies, including tests. During extraction the egui adapter and its integration tests stay in `logisim-ui`.

The desktop host continues to coordinate file I/O, plugin loading, preferences and the simulation worker. Pass document edits and simulation requests across explicit boundaries. Consume versioned signal views for drawing. Keep runtime state out of history and serialized documents. Keep the original 17 GUI-free packages independent of the new frontend.

## Consequences

The extra boundary requires conversions for input coordinates, text metrics and drawing primitives. Rounding or a change in event order can shift hit targets or alter a transaction. Keeping one implementation reachable from egui lets us isolate those regressions and revert a small extraction step while retaining a working desktop.

## Verification

1. Before moving a responsibility, run the relevant egui tests on the current shell. After each move, rerun them through the adapter and add direct editor tests for the extracted behavior. Keep the original assertions in force.
2. Build and test `logisim-editor` without a display. Inspect `cargo tree -p logisim-editor --edges normal,build,dev` for direct or transitive GUI dependencies. Run the [workspace checks](../../CONTRIBUTING.md).
3. Replay pointer and shortcut sequences for zoomed hit targets, wire splits and merges, cancelled drags, grouped edits, paste, undo/redo and appearance ports. Compare document IDs, coordinates, selection and context. Verify a recording sink captures the expected draw order.
4. Exercise the egui window before starting GPUI. Check label placement in both languages, keyboard focus, plugin graphics and live signals. Repeat against GPUI once its adapter exists. Close test windows and stop their workers.
