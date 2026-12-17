use super::*;
use crate::{Camera, SignalTone, SignalView, project::CircuitCommand};
use crate::{
    Modifiers,
    input::{CanvasInput, EditKey},
};
use std::sync::Arc;

fn frame(zoom: f32) -> CanvasInput {
    CanvasInput {
        camera: Camera {
            zoom,
            offset: Vec2F::new(50., 12.),
        },
        rect: RectF::from_min_size(PointF::new(80., 30.), Vec2F::new(2000., 1600.)),
        hovered: true,
        ..Default::default()
    }
}
fn drag(input: &mut CanvasInput, from: Point, to: Point) {
    input.drag_origin = Some(input.screen(from));
    input.pointer = Some(input.screen(to));
    input.dragging = true;
    input.drag_stopped = false;
}
fn release(input: &mut CanvasInput) {
    input.drag_origin = None;
    input.dragging = false;
    input.drag_stopped = true;
}
fn escape(e: &mut Editor) {
    e.edit_keys(Modifiers::default(), |k| k == EditKey::Escape);
}

#[test]
fn picking_uses_screen_tolerance_reverse_order_and_port_priority() {
    for zoom in [0.2, 0.5, 1., 2., 4.] {
        let input = frame(zoom);
        let mut e: Editor = Editor::default();
        let at = Point::new(200, 100);
        let c = &mut e.session.circuit;
        c.add_wire(Point::new(100, 100), Point::new(300, 100));
        let last = c
            .add_wire(Point::new(200, 50), Point::new(200, 160))
            .unwrap();
        assert_eq!(
            e.hit(input.world(input.screen(at)), input.tolerance()),
            Some(last)
        );
        for (d, hit) in [(6.9, true), (7.1, false)] {
            let world = input.world(input.screen(Point::new(120, 100)) + Vec2F::new(0., d));
            assert_eq!(e.wire_at(world, input.tolerance()).is_some(), hit);
        }
        let first = e
            .session
            .circuit
            .add_component(Component::new(Kind::Pin, at));
        let second = e
            .session
            .circuit
            .add_component(Component::new(Kind::Pin, at));
        assert_eq!(
            e.hit(input.world(input.screen(at)), input.tolerance()),
            Some(second)
        );
        let signal = Arc::new(SignalView {
            text: "1".into(),
            binary: "1".into(),
            tone: SignalTone::High,
        });
        e.simulation.view.ports.insert((first, 0), signal);
        let hover = e
            .signal_hover(input.world(input.screen(at)), input.tolerance(), &[])
            .unwrap();
        assert!(hover.label.is_some());
        assert_eq!(hover.signal.unwrap().tone, SignalTone::High);
    }
}

#[test]
fn imported_wires_split_on_actual_anchors_at_every_zoom() {
    for zoom in [0.2, 1., 4.] {
        let mut e: Editor = Editor::default();
        let mut input = frame(zoom);
        for y in [103, 207] {
            e.session
                .circuit
                .add_wire(Point::new(100, y), Point::new(300, y));
        }
        e.sync_project();
        let original = e.session.circuit.clone();
        drag(&mut input, Point::new(202, 104), Point::new(201, 206));
        e.interact(&input, &[]);
        assert_eq!(
            e.preview_wire(&input),
            Some((Point::new(200, 103), Point::new(200, 207), true))
        );
        assert_eq!(e.session.circuit, original);
        release(&mut input);
        e.interact(&input, &[]);
        assert_eq!(e.session.circuit.wires.len(), 5);
        assert_eq!(
            e.session.circuit.junctions(),
            [Point::new(200, 103), Point::new(200, 207)]
        );
        e.undo();
        assert_eq!(e.session.circuit, original);
        assert!(!e.can_undo());
    }
}

#[test]
fn shift_changes_bend_order_during_drag_and_escape_cancels_pending_click() {
    let mut e: Editor = Editor::default();
    let mut i = frame(1.);
    let a = Point::new(100, 100);
    let b = Point::new(300, 200);
    e.set_tool(Tool::Wire);
    i.pointer = Some(i.screen(a));
    i.clicked = true;
    e.interact(&i, &[]);
    i.clicked = false;
    i.pointer = Some(i.screen(b));
    assert_eq!(e.preview_wire(&i), Some((a, b, true)));
    escape(&mut e);
    assert!(e.preview_wire(&i).is_none());
    assert!(!e.can_undo());
    e.set_tool(Tool::Wire);
    drag(&mut i, a, b);
    e.interact(&i, &[]);
    i.drag_origin = None;
    i.modifiers.shift = true;
    e.interact(&i, &[]);
    assert_eq!(e.preview_wire(&i), Some((a, b, false)));
    release(&mut i);
    e.interact(&i, &[]);
    let bend = Point::new(100, 200);
    assert_eq!(e.session.circuit.wires.len(), 2);
    assert!(e.session.circuit.wires.iter().all(|w| w.contains(bend)));
}

#[test]
fn ctrl_moves_wire_without_branching_and_keeps_preview_private_until_release() {
    let mut e: Editor = Editor::default();
    let id = e
        .session
        .circuit
        .add_wire(Point::new(100, 100), Point::new(300, 100))
        .unwrap();
    e.sync_project();
    let original = e.session.circuit.clone();
    let mut i = frame(1.5);
    i.modifiers.ctrl = true;
    for cancel in [true, false] {
        drag(&mut i, Point::new(200, 100), Point::new(200, 180));
        e.interact(&i, &[]);
        i.drag_origin = None;
        for _ in 0..3 {
            e.interact(&i, &[]);
            e.sync_after_frame();
            assert_eq!(e.session.circuit.wires.len(), 1);
            assert_eq!(e.session.circuit.wires[0].a, Point::new(100, 180));
            assert_eq!(e.session.project.main_circuit().circuit, original);
            assert!(!e.can_undo());
        }
        if cancel {
            escape(&mut e);
        }
        release(&mut i);
        e.interact(&i, &[]);
        e.sync_after_frame();
        assert_eq!(e.session.circuit, e.session.project.main_circuit().circuit);
        assert_eq!(e.session.selection, BTreeSet::from([id]));
        assert_eq!(e.can_undo(), !cancel);
        if !cancel {
            e.undo();
        }
        assert_eq!(e.session.circuit, original);
    }
}

#[test]
fn endpoint_join_merges_selection_and_restores_gap_on_undo() {
    let mut e: Editor = Editor::default();
    let id = e
        .session
        .circuit
        .add_wire(Point::new(100, 100), Point::new(200, 100))
        .unwrap();
    e.session
        .circuit
        .add_wire(Point::new(300, 100), Point::new(400, 100));
    e.session.selection.insert(id);
    e.sync_project();
    let original = e.session.circuit.clone();
    let mut i = frame(1.);
    drag(&mut i, Point::new(200, 100), Point::new(300, 100));
    e.interact(&i, &[]);
    e.sync_after_frame();
    assert_eq!(e.session.project.main_circuit().circuit, original);
    escape(&mut e);
    assert_eq!(e.session.circuit, original);
    e.interact(&i, &[]);
    release(&mut i);
    e.interact(&i, &[]);
    let wires = &e.session.circuit.wires;
    assert_eq!(wires.len(), 1);
    assert_eq!(
        (wires[0].a, wires[0].b),
        (Point::new(100, 100), Point::new(400, 100))
    );
    assert_eq!(e.session.selection, BTreeSet::from([wires[0].id]));
    e.undo();
    assert_eq!(e.session.circuit, original);
}

#[test]
fn shift_marquee_adds_to_the_previous_selection_and_cancel_restores_it() {
    let mut e: Editor = Editor::default();
    let pin = e
        .session
        .circuit
        .add_component(Component::new(Kind::Pin, Point::new(300, 100)));
    let wire = e
        .session
        .circuit
        .add_wire(Point::new(100, 100), Point::new(200, 100))
        .unwrap();
    e.session.selection.insert(pin);
    let mut i = frame(2.);
    i.modifiers.shift = true;
    drag(&mut i, Point::new(210, 130), Point::new(80, 70));
    e.interact(&i, &[]);
    assert_eq!(e.session.selection, BTreeSet::from([pin, wire]));
    escape(&mut e);
    assert_eq!(e.session.selection, BTreeSet::from([pin]));
    assert!(!e.can_undo());
}

#[test]
fn grouped_properties_restore_context_after_navigation_without_losing_redo() {
    let mut e: Editor = Editor::default();
    let main = e.session.context.active;
    e.edit_project(CircuitCommand::Add, "child".into()).unwrap();
    let child = e.session.context.active;
    e.set_tool(Tool::Place(Kind::Pin));
    e.place(Point::new(100, 100));
    let mut pin = e.session.circuit.components[0].clone();
    let initial = pin.clone();
    for label in ["x", "xy", "xyz"] {
        pin.label = label.into();
        e.update_property(pin.clone());
    }
    e.switch_circuit(main);
    e.undo();
    assert_eq!(e.session.context.active, child);
    assert_eq!(e.session.circuit.component(pin.id), Some(&initial));
    e.switch_circuit(main);
    assert!(e.can_redo());
    e.redo();
    assert_eq!(e.session.context.active, child);
    assert_eq!(e.session.circuit.component(pin.id), Some(&pin));
}

#[test]
fn circuit_paste_allocates_new_ids_and_offsets_selection_each_time() {
    let mut e: Editor = Editor::default();
    e.set_tool(Tool::Place(Kind::Pin));
    e.place(Point::new(100, 100));
    e.session
        .circuit
        .add_wire(Point::new(100, 100), Point::new(200, 100));
    e.select_all();
    let first = e.session.selection.clone();
    e.copy();
    assert_eq!(e.take_clipboard(), Some(CLIPBOARD_MARKER));
    assert_eq!(e.take_clipboard(), None);
    let mut ids = first;
    for n in 1..=2 {
        e.paste();
        assert_eq!(e.session.selection.len(), 2);
        assert!(ids.is_disjoint(&e.session.selection));
        ids.extend(e.session.selection.iter().copied());
        let at = Point::new(100 + n * GRID, 100 + n * GRID);
        assert_eq!(e.session.circuit.components.last().unwrap().position, at);
        assert!(e.session.circuit.wires.iter().any(|w| w.a == at));
    }
    assert_eq!(ids, e.session.circuit.ids());
    e.undo();
    assert_eq!(e.session.circuit.ids().len(), 4);
    e.redo();
    assert_eq!(ids, e.session.circuit.ids());
}

#[test]
fn joystick_and_keyboard_are_runtime_only_and_release_on_focus_loss() {
    use crate::{SimulationAction, workspace::shortcuts::Event};
    let mut e: Editor = Editor::default();
    let joystick = Component::new(Kind::Joystick, Point::new(200, 200));
    let center = joystick.joystick_center();
    let id = e.session.circuit.add_component(joystick);
    let keyboard = e
        .session
        .circuit
        .add_component(Component::new(Kind::Keyboard, Point::new(400, 200)));
    e.sync_project();
    let original = e.session.project.clone();
    e.set_tool(Tool::Poke);
    let mut i = frame(2.);
    i.pointer = Some(i.screen(center + Point::new(8, -5)));
    i.pressed = true;
    i.down = true;
    e.interact(&i, &[]);
    i.pressed = false;
    i.pointer = Some(i.screen(center + Point::new(80, 40)));
    e.interact(&i, &[]);
    e.interact(&i, &[]);
    e.window_input(false, true);
    assert_eq!(
        e.simulation.actions,
        [
            SimulationAction::SetJoystick {
                id,
                offset: Point::new(8, -5)
            },
            SimulationAction::SetJoystick {
                id,
                offset: Point::new(14, 14)
            },
            SimulationAction::ReleaseJoysticks,
        ]
    );
    e.simulation.keyboard_focus = Some(keyboard);
    assert!(e.simulation.keyboard_event(Event::Text("A")));
    e.window_input(false, false);
    assert!(!e.simulation.keyboard_event(Event::Paste("B")));
    assert_eq!(
        e.simulation.actions.last(),
        Some(&SimulationAction::TypeCharacter {
            id: keyboard,
            value: 65
        })
    );
    assert_eq!(e.session.project, original);
    assert!(!e.can_undo());
}

#[test]
fn slider_rollback_and_commit_are_document_transactions() {
    let mut e: Editor = Editor::default();
    let mut slider = Component::new(Kind::Slider, Point::new(300, 200));
    slider.bits = 32;
    let knob = bounds::slider_knob(&slider);
    let start = Point::new(knob.x as i32, knob.y as i32);
    let id = e.session.circuit.add_component(slider);
    e.sync_project();
    let original = e.session.project.clone();
    e.set_tool(Tool::Poke);
    let mut i = frame(1.);
    drag(&mut i, start, start + Point::new(50, 0));
    e.interact(&i, &[]);
    assert_eq!(
        e.session.circuit.component(id).unwrap().io.slider_value,
        0x80000000
    );
    e.window_input(false, true);
    assert_eq!(e.session.project, original);
    assert_eq!(e.session.circuit, original.main_circuit().circuit);
    assert!(!e.can_undo());
    e.interact(&i, &[]);
    release(&mut i);
    e.interact(&i, &[]);
    assert_eq!(
        e.session
            .project
            .main_circuit()
            .circuit
            .component(id)
            .unwrap()
            .io
            .slider_value,
        0x80000000
    );
    assert!(e.simulation.actions.is_empty());
    e.undo();
    assert_eq!(e.session.project, original);
    assert!(!e.can_undo());
}
