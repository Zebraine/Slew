//! Input-level regressions: drive the same widgets/gestures as the desktop application.
use crate::editor::EditorUi as _;
use crate::editor::Tool;
use crate::*;
use egui::{Event, Key, Modifiers};
use logisim_core::{Component, Gate, Kind, Point};
use std::collections::BTreeSet;

use super::support::*;

#[test]
fn place_connect_move_and_undo_through_canvas_input() {
    let (ctx, mut app) = setup();
    app.editor.set_tool(Tool::Place(Kind::Gate(Gate::And)));
    let point = Point::new(300, 200);
    let at = app.canvas.screen(point);
    click(&ctx, &mut app, at);
    assert_eq!(app.editor.session.circuit.components.len(), 1);
    let gate = app.editor.session.circuit.components[0].id;
    app.editor.set_tool(Tool::Wire);
    click(&ctx, &mut app, at);
    let end = app.canvas.screen(Point::new(500, 200));
    click(&ctx, &mut app, end);
    assert_eq!(app.editor.session.circuit.wires.len(), 1);
    app.editor.set_tool(Tool::Select);
    let body = app.canvas.screen(Point::new(270, 200));
    drag(&ctx, &mut app, body, body + vec2(80.0, 50.0));
    assert_eq!(
        app.editor.session.circuit.component(gate).unwrap().position,
        Point::new(380, 250)
    );
    assert!(
        app.editor
            .session
            .circuit
            .wires
            .iter()
            .any(|w| w.contains(Point::new(380, 250)))
    );
    key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(
        app.editor.session.circuit.component(gate).unwrap().position,
        point
    );
    assert_eq!(app.editor.session.circuit.wires.len(), 1);
}

#[test]
fn endpoint_drag_changes_wire_without_creating_a_component() {
    let (ctx, mut app) = setup();
    let id = app
        .editor
        .session
        .circuit
        .add_wire(Point::new(100, 100), Point::new(300, 100))
        .unwrap();
    app.editor.session.selection.insert(id);
    let start = app.canvas.screen(Point::new(300, 100));
    let end = app.canvas.screen(Point::new(350, 170));
    drag(&ctx, &mut app, start, end);
    assert!(app.editor.session.circuit.components.is_empty());
    assert!(
        app.editor
            .session
            .circuit
            .wires
            .iter()
            .any(|w| w.contains(Point::new(350, 170)))
    );
    assert!(
        app.editor
            .session
            .circuit
            .wires
            .iter()
            .all(|w| w.a.x == w.b.x || w.a.y == w.b.y)
    );
    key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.editor.session.circuit.wires.len(), 1);
    assert_eq!(app.editor.session.circuit.wires[0].b, Point::new(300, 100));
}

#[test]
fn escape_cancels_partial_wire_and_move() {
    let (ctx, mut app) = setup();
    app.editor.set_tool(Tool::Wire);
    let at = app.canvas.screen(Point::new(100, 100));
    click(&ctx, &mut app, at);
    key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    assert!(app.editor.session.circuit.wires.is_empty());
    app.editor.set_tool(Tool::Place(Kind::Pin));
    click(&ctx, &mut app, at);
    let before = app.editor.session.circuit.clone();
    let body = at - vec2(20.0, 0.0);
    button(&ctx, &mut app, body, true);
    frame(
        &ctx,
        &mut app,
        vec![Event::PointerMoved(body + vec2(40.0, 40.0))],
        Modifiers::NONE,
    );
    assert_ne!(app.editor.session.circuit, before);
    key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    button(&ctx, &mut app, body + vec2(40.0, 40.0), false);
    assert_eq!(app.editor.session.circuit, before);
}

#[test]
fn drawn_extensions_merge_with_selection_undo_redo_and_cancelled_moves() {
    let (ctx, mut app) = setup();
    app.editor.set_tool(Tool::Wire);
    for (a, b) in [(100, 200), (200, 300), (150, 350)] {
        let start = app.canvas.screen(Point::new(a, 100));
        let end = app.canvas.screen(Point::new(b, 100));
        click(&ctx, &mut app, start);
        click(&ctx, &mut app, end);
        assert_eq!(app.circuit().wires.len(), 1);
        assert_eq!(
            app.editor.session.selection,
            BTreeSet::from([app.circuit().wires[0].id])
        );
    }
    assert_eq!(
        (app.circuit().wires[0].a, app.circuit().wires[0].b),
        (Point::new(100, 100), Point::new(350, 100))
    );
    key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.circuit().wires[0].b, Point::new(300, 100));
    key(
        &ctx,
        &mut app,
        Key::Z,
        Modifiers::COMMAND.plus(Modifiers::SHIFT),
    );
    assert_eq!(app.circuit().wires[0].b, Point::new(350, 100));
    app.editor.set_tool(Tool::Select);
    let before = app.circuit().clone();
    let at = app.canvas.screen(Point::new(200, 100));
    button(&ctx, &mut app, at, true);
    frame(
        &ctx,
        &mut app,
        vec![Event::PointerMoved(at + vec2(0.0, 80.0))],
        Modifiers::NONE,
    );
    key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    button(&ctx, &mut app, at, false);
    assert_eq!(app.circuit(), &before);
    key(&ctx, &mut app, Key::Delete, Modifiers::NONE);
    assert!(app.circuit().wires.is_empty());
    key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.circuit(), &before);
}

#[test]
fn endpoint_drag_join_merges_both_wires_and_undo_restores_the_gap() {
    let (ctx, mut app) = setup();
    app.editor
        .session
        .circuit
        .add_wire(Point::new(100, 100), Point::new(200, 100));
    app.editor
        .session
        .circuit
        .add_wire(Point::new(300, 100), Point::new(400, 100));
    let at = app.canvas.screen(Point::new(150, 100));
    button_with(&ctx, &mut app, at, true, Modifiers::CTRL);
    button_with(&ctx, &mut app, at, false, Modifiers::CTRL);
    let a = app.canvas.screen(Point::new(200, 100));
    let b = app.canvas.screen(Point::new(300, 100));
    drag(&ctx, &mut app, a, b);
    assert_eq!(app.circuit().wires.len(), 1);
    assert_eq!(
        (app.circuit().wires[0].a, app.circuit().wires[0].b),
        (Point::new(100, 100), Point::new(400, 100))
    );
    assert_eq!(
        app.editor.session.selection,
        BTreeSet::from([app.circuit().wires[0].id])
    );
    key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.circuit().wires.len(), 2);
    assert_eq!(app.circuit().wires[0].b, Point::new(200, 100));
    assert_eq!(app.circuit().wires[1].a, Point::new(300, 100));
}

#[test]
fn plain_wire_drags_branch_on_selected_and_unselected_imported_wires_at_every_zoom() {
    for zoom in [0.5, 1.0, 2.0] {
        for vertical in [false, true] {
            for selected in [false, true] {
                let (ctx, mut app) = setup();
                app.canvas.camera.zoom = zoom;
                let xy = |x, y| {
                    if vertical {
                        Point::new(y, x)
                    } else {
                        Point::new(x, y)
                    }
                };
                let original = app
                    .editor
                    .session
                    .circuit
                    .add_wire(xy(100, 103), xy(300, 103))
                    .unwrap();
                app.editor
                    .session
                    .circuit
                    .add_wire(xy(100, 207), xy(300, 207));
                if selected {
                    app.editor.session.selection.insert(original);
                }
                for _ in 0..2 {
                    frame(&ctx, &mut app, vec![], Modifiers::NONE);
                }
                let before = app.circuit().clone();
                let start = app.canvas.screen(xy(202, 105));
                let end = app.canvas.screen(xy(201, 205));
                drag(&ctx, &mut app, start, end);
                let c = app.circuit();
                assert_eq!(
                    c.wires.len(),
                    5,
                    "zoom={zoom}, vertical={vertical}, selected={selected}"
                );
                assert_eq!(c.junctions(), vec![xy(200, 103), xy(200, 207)]);
                assert!(c.wires.iter().any(|w| w.contains(xy(200, 150))));
                assert_eq!(c.connected_wires(original).len(), 5);
                key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
                assert_eq!(app.circuit(), &before);
                assert!(!app.editor.can_undo());
            }
        }
    }
}

#[test]
fn clicking_a_wire_starts_a_branch_with_cancel_preview_and_single_undo() {
    let (ctx, mut app) = setup();
    app.editor
        .session
        .circuit
        .add_wire(Point::new(100, 100), Point::new(300, 100));
    let before = app.circuit().clone();
    let start = app.canvas.screen(Point::new(200, 100));
    let end = app.canvas.screen(Point::new(200, 250));
    click(&ctx, &mut app, start);
    frame(
        &ctx,
        &mut app,
        vec![Event::PointerMoved(end)],
        Modifiers::NONE,
    );
    assert_eq!(app.circuit(), &before);
    assert!(!app.editor.can_undo());
    key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    click(&ctx, &mut app, end);
    assert_eq!(app.circuit(), &before);
    click(&ctx, &mut app, start);
    click(&ctx, &mut app, end);
    assert_eq!(app.circuit().wires.len(), 3);
    assert_eq!(app.circuit().junctions(), vec![Point::new(200, 100)]);
    key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.circuit(), &before);
    assert!(!app.editor.can_undo());
}

#[test]
fn ctrl_wire_drags_move_selection_and_cancel_or_undo_without_leaving_branches() {
    for selected in [false, true] {
        let (ctx, mut app) = setup();
        let id = app
            .editor
            .session
            .circuit
            .add_wire(Point::new(100, 100), Point::new(300, 100))
            .unwrap();
        let pin = app
            .editor
            .session
            .circuit
            .add_component(Component::new(Kind::Pin, Point::new(450, 100)));
        if selected {
            app.editor.session.selection.extend([id, pin]);
        }
        for _ in 0..2 {
            frame(&ctx, &mut app, vec![], Modifiers::NONE);
        }
        let before = app.circuit().clone();
        let start = app.canvas.screen(Point::new(200, 100));
        let end = app.canvas.screen(Point::new(200, 200));
        for cancel in [true, false] {
            button_with(&ctx, &mut app, start, true, Modifiers::CTRL);
            frame(
                &ctx,
                &mut app,
                vec![Event::PointerMoved(end)],
                Modifiers::CTRL,
            );
            assert_ne!(app.circuit(), &before);
            if cancel {
                key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
            }
            button_with(&ctx, &mut app, end, false, Modifiers::CTRL);
            if cancel {
                assert_eq!(app.circuit(), &before);
                assert!(!app.editor.can_undo());
            } else {
                assert_eq!(app.circuit().wires.len(), 1);
                assert_eq!(
                    (app.circuit().wires[0].a, app.circuit().wires[0].b),
                    (Point::new(100, 200), Point::new(300, 200))
                );
                assert_eq!(
                    app.circuit().component(pin).unwrap().position,
                    Point::new(450, if selected { 200 } else { 100 })
                );
                key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
                assert_eq!(app.circuit(), &before);
            }
        }
    }
}

#[test]
fn drag_previews_publish_one_project_edit_on_release_and_none_on_escape() {
    for endpoint in [false, true] {
        let (ctx, mut app) = setup();
        let circuit = &mut app.editor.session.circuit;
        let wire = circuit
            .add_wire(Point::new(100, 100), Point::new(300, 100))
            .unwrap();
        let gate =
            circuit.add_component(Component::new(Kind::Gate(Gate::And), Point::new(200, 200)));
        let (item, start) = if endpoint {
            (wire, Point::new(300, 100))
        } else {
            (gate, Point::new(180, 200))
        };
        app.editor.session.selection.insert(item);
        app.editor.sync_project();
        let before = app.project().clone();
        let a = app.canvas.screen(start);
        for cancel in [true, false] {
            button(&ctx, &mut app, a, true);
            for i in 1..=6 {
                let b = a + vec2(10. * i as f32, 20.);
                frame(
                    &ctx,
                    &mut app,
                    vec![Event::PointerMoved(b)],
                    Modifiers::NONE,
                );
                assert_eq!(app.project(), &before);
                assert_ne!(&app.editor.session.circuit, &before.main_circuit().circuit);
                frame(&ctx, &mut app, vec![], Modifiers::NONE);
                assert_eq!(app.project(), &before);
            }
            if cancel {
                key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
            }
            button(&ctx, &mut app, a + vec2(60., 20.), false);
            assert_eq!(app.project() == &before, cancel);
            assert_eq!(app.editor.can_undo(), !cancel);
        }
        key(&ctx, &mut app, Key::Z, Modifiers::COMMAND);
        assert_eq!(
            app.project().main_circuit().circuit.wires,
            before.main_circuit().circuit.wires
        );
        assert_eq!(
            app.project().main_circuit().circuit.components,
            before.main_circuit().circuit.components
        );
        assert!(!app.editor.can_undo());
    }
}

/// Run with --release -- --nocapture for the CPU frame timings. The regression checks
/// inspect connectivity and document stability, independent of display refresh or CI load.
#[test]
fn selected_wire_frames_with_an_acyclic_control() {
    let (ctx, mut app) = setup();
    let start = Point::new(100, 80);
    let c = &mut app.editor.session.circuit;
    let selected = c.add_wire(start, Point::new(200, 80)).unwrap();
    c.add_wire(Point::new(200, 80), Point::new(200, 180));
    c.add_wire(Point::new(100, 180), Point::new(200, 180));
    for i in 0..4000 {
        let a = Point::new(600 + i % 32 * 50, 800 + i / 32 * 40);
        c.add_wire(a, a + Point::new(20, 0));
    }
    app.editor.session.selection.insert(selected);
    for closed in [false, true] {
        if closed {
            app.editor
                .session
                .circuit
                .add_wire(start, Point::new(100, 180));
        }
        app.editor.sync_project();
        let committed = app.project().clone();
        let expected = if closed { 4 } else { 3 };
        assert_eq!(app.editor.selected_wire_net_size(), expected);
        let mut frames = Vec::new();
        for i in 0..40 {
            let hover = app.canvas.screen(Point::new(220 + i, 200));
            let now = std::time::Instant::now();
            frame(
                &ctx,
                &mut app,
                vec![Event::PointerMoved(hover)],
                Modifiers::NONE,
            );
            frames.push(now.elapsed());
        }
        frames.sort_unstable();
        eprintln!(
            "closed={closed} egui CPU frame p50={:?} p95={:?} max={:?}",
            frames[19], frames[37], frames[39]
        );
        assert_eq!(app.editor.selected_wire_net_size(), expected);
        assert_eq!(app.project(), &committed);
        assert!(!app.editor.can_undo());
    }
}
