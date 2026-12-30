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
fn port_bends_match_preview_for_drag_click_and_shift_override() {
    use slew_core::{Facing, InterfacePort};
    let p = Point::new;
    for facing in Facing::ALL {
        for tool in [Tool::Wire, Tool::Select] {
            for flip in [false, true] {
                let mut e: Editor = Editor::default();
                e.set_tool(tool);
                let start = p(300, 300);
                let end = start + facing.transform(p(80, 100));
                let mut part = Component::new(Kind::Subcircuit(2), start);
                part.interface.min = p(-100, -40);
                part.interface.max = p(0, 40);
                part.interface.ports.push(InterfacePort {
                    bits: 1,
                    ..Default::default()
                });
                part.facing = facing;
                e.session.circuit.add_component(part);
                e.sync_project();
                let mut i = frame(1.);
                i.modifiers.shift = flip;
                if tool == Tool::Wire {
                    i.clicked = true;
                    i.pointer = Some(i.screen(start));
                    e.interact(&i, &[]);
                    i.pointer = Some(i.screen(end));
                } else {
                    drag(&mut i, start, end);
                    e.interact(&i, &[]);
                    release(&mut i);
                }
                let horizontal = matches!(facing, Facing::East | Facing::West) ^ flip;
                assert_eq!(e.preview_wire(&i), Some((start, end, horizontal)));
                e.interact(&i, &[]);
                let elbow = Circuit::route(start, end, horizontal)[1];
                assert_eq!(e.session.circuit.wires.len(), 2);
                assert!(e.session.circuit.wires.iter().all(|w| w.contains(elbow)));
            }
        }
    }
}

#[test]
fn wire_and_endpoint_bends_avoid_obstacles_and_respond_to_shift_in_place() {
    let p = Point::new;
    let mut e: Editor = Editor::default();
    let (a, b) = (p(100, 100), p(400, 240));
    let mut i = frame(1.);
    for y in [100, 140] {
        e.session.circuit.components.clear();
        e.session
            .circuit
            .add_component(Component::new(Kind::Rom, p(300, y)));
        assert!(!e.session.circuit.preferred_route_horizontal(a, b));
    }
    let old = p(140, 100);
    let id = e.session.circuit.add_wire(a, old).unwrap();
    e.session.selection.insert(id);
    e.sync_project();
    drag(&mut i, old, b);
    e.interact(&i, &[]);
    assert!(
        e.session
            .circuit
            .wires
            .iter()
            .all(|w| w.contains(p(100, 240)))
    );
    i.drag_origin = None;
    i.modifiers.shift = true;
    e.interact(&i, &[]);
    let preview = e.session.circuit.wires.clone();
    assert!(preview.iter().all(|w| w.contains(p(400, 100))));
    release(&mut i);
    e.interact(&i, &[]);
    assert_eq!(e.session.circuit.wires, preview);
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

#[test]
fn edits_restore_geometry_and_selection_through_undo_redo() {
    let mut e: Editor = Editor::default();
    e.place(Point::new(200, 100));
    let placed = e.session.circuit.clone();
    let id = *e.session.selection.first().unwrap();
    e.nudge(Point::new(40, 20));
    e.rotate();
    e.delete();
    assert!(e.session.circuit.components.is_empty());
    e.undo();
    e.undo();
    e.undo();
    assert_eq!(e.session.circuit, placed);
    assert!(e.session.selection.contains(&id));
    e.redo();
    assert_eq!(
        e.session.circuit.component(id).unwrap().position,
        Point::new(240, 120)
    );
}

#[test]
fn properties_reverted_before_commit_preserve_the_redo_branch() {
    let mut e: Editor = Editor::default();
    e.place(Point::new(100, 100));
    e.place(Point::new(200, 100));
    e.undo();
    assert!(e.can_redo());
    let original = e.session.circuit.components[0].clone();
    let mut changed = original.clone();
    changed.label = "temporary".into();
    e.update_property(changed);
    assert!(!e.can_redo());
    e.update_property(original);
    e.commit_properties();
    assert!(e.can_redo());
    e.redo();
    assert_eq!(e.session.circuit.components.len(), 2);
}

#[test]
fn grouped_properties_commit_before_leaving_an_instance_and_restore_the_same_context() {
    let mut project = Project::default();
    let child = project.add("child".into()).unwrap();
    let pin = project
        .circuit_mut(child)
        .unwrap()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    let instance = project.instance(child, Point::new(300, 200)).unwrap();
    let instance = project.main_circuit_mut().circuit.add_component(instance);
    let mut e: Editor = Editor::new(project, crate::Settings::default());
    e.enter_instance(instance);
    e.session.context.appearance_mode = true;
    e.session.selection.insert(pin);
    let before = e.snapshot();

    let mut component = e.session.circuit.component(pin).unwrap().clone();
    component.label = "DATA".into();
    e.update_property(component);
    let mut label = e.session.circuit.label.clone();
    label.text = "CELL".into();
    e.update_circuit_label(label);
    let appearance = crate::appearance::AppearanceEditor::current(&e);
    e.update_appearance(appearance);
    e.leave_instance();
    let committed = e.session.project.clone();
    assert_eq!(e.session.context.active, committed.main);
    assert!(e.session.context.path.is_empty());
    assert_eq!(
        committed.main_circuit().circuit.components[0]
            .interface
            .label
            .text,
        "CELL"
    );
    // Simulation state is owned separately and must not be rolled back with a document.
    e.simulation.view.ticks = 41;
    e.undo();
    assert!(!e.can_undo());
    assert_eq!(e.session.project, before.project);
    assert_eq!(e.session.context, before.context);
    assert_eq!(e.session.selection, before.selection);
    assert_eq!(e.simulation.view.ticks, 41);
    e.redo();
    assert_eq!(e.session.project, committed);
    assert_eq!(e.session.context.active, child);
    assert_eq!(e.session.context.root, committed.main);
    assert_eq!(e.session.context.path, vec![instance]);
    // Navigation turns off appearance mode before it commits pending properties.
    assert!(!e.session.context.appearance_mode);
    assert_eq!(e.simulation.view.ticks, 41);
}

mod placement;

#[test]
fn oriented_switches_toggle_the_clicked_cell_only_on_release() {
    use crate::{InputValue, SimulationAction};
    use slew_core::Facing;
    for facing in Facing::ALL {
        for kind in [Kind::Switch, Kind::DipSwitch] {
            let mut editor: Editor = Editor::default();
            let mut c = Component::new(kind, Point::new(200, 200));
            c.facing = facing;
            let body = bounds::bounds(&c);
            let id = editor.session.circuit.add_component(c);
            editor.sync_project();
            let before = editor.session.project.clone();
            editor.set_tool(Tool::Poke);
            let bits = if kind == Kind::Switch { 1 } else { 4 };
            editor.simulation.view.inputs.insert(
                id,
                InputValue {
                    bits,
                    ..Default::default()
                },
            );
            for bit in 0..bits {
                let along = 10. + 20. * f32::from(bit);
                let at = if kind == Kind::Switch {
                    body.center()
                } else if matches!(facing, Facing::East | Facing::West) {
                    body.min + Vec2F::new(15., along)
                } else {
                    body.min + Vec2F::new(along, 15.)
                };
                let mut i = frame(1.5);
                i.pointer = Some(i.camera.screen(i.rect.min, at.to_vec()));
                i.pressed = true;
                i.down = true;
                editor.interact(&i, &[]);
                assert!(editor.simulation.actions.is_empty());
                i.pressed = false;
                i.down = false;
                i.clicked = true;
                editor.interact(&i, &[]);
                assert_eq!(
                    std::mem::take(&mut editor.simulation.actions),
                    [SimulationAction::ToggleInput { id, bit }]
                );
            }
            assert_eq!(editor.session.project, before);
            assert!(!editor.can_undo());
        }
    }
}

#[test]
fn momentary_inputs_release_once_on_focus_loss_tool_change_or_appearance_entry() {
    use crate::SimulationAction::*;
    for kind in [Kind::Button, Kind::Joystick] {
        let mut editor: Editor = Editor::default();
        let c = Component::new(kind, Point::new(200, 200));
        let offset = Point::new(10, -5);
        let mut i = frame(0.75);
        i.pointer = Some(if kind == Kind::Joystick {
            i.screen(c.joystick_center() + offset)
        } else {
            i.camera
                .screen(i.rect.min, bounds::bounds(&c).center().to_vec())
        });
        let id = editor.session.circuit.add_component(c);
        editor.sync_project();
        let before = editor.session.project.clone();
        let (press, release) = if kind == Kind::Joystick {
            (SetJoystick { id, offset }, ReleaseJoysticks)
        } else {
            (PressButton { id }, ReleaseButtons)
        };
        for cause in 0..3 {
            editor.set_tool(Tool::Poke);
            i.pressed = true;
            i.down = true;
            editor.interact(&i, &[]);
            assert_eq!(editor.simulation.actions, std::slice::from_ref(&press));
            match cause {
                0 => editor.window_input(false, true),
                1 => editor.set_tool(Tool::Select),
                _ => {
                    editor.session.context.appearance_mode = true;
                    editor.window_input(true, true);
                }
            }
            editor.window_input(true, false);
            assert_eq!(
                std::mem::take(&mut editor.simulation.actions),
                [press.clone(), release.clone()]
            );
            assert_eq!(editor.session.project, before);
            assert!(!editor.can_undo());
        }
    }
}

#[test]
fn edit_revisions_advance_but_save_points_follow_history_across_navigation() {
    let mut project = Project::default();
    let main = project.main;
    let other = project.add("second".into()).unwrap();
    let mut e: Editor = Editor::new(project, Default::default());
    let original = e.session.checkpoint();
    let start = e.session.revision();
    e.switch_circuit(other);
    e.sync_after_frame();
    assert_eq!(e.session.revision(), start);
    e.set_main_circuit(other);
    let saved = e.session.checkpoint();
    assert_ne!(saved, original);
    let changed = e.session.revision();
    assert!(changed > start);
    e.undo();
    assert_eq!(e.session.project.main, main);
    assert_eq!(e.session.checkpoint(), original);
    assert!(e.session.revision() > changed);
    let undone = e.session.revision();
    e.redo();
    assert_eq!(e.session.checkpoint(), saved);
    assert!(e.session.revision() > undone);
    let label = e.session.circuit.label.clone();
    let mut draft = label.clone();
    draft.text = "preview".into();
    e.update_circuit_label(draft);
    e.sync_after_frame();
    assert_ne!(e.session.checkpoint(), saved);
    e.update_circuit_label(label);
    e.commit_properties();
    assert_eq!(e.session.checkpoint(), saved);
    e.replace_document(Project::default(), Default::default());
    assert_ne!(e.session.checkpoint(), original);
    assert!(e.session.revision() > undone);
}

#[test]
fn frame_border_and_badge_yield_to_pins_and_wires_and_marquee_skips_interior() {
    let p = Point::new;
    let mut e: Editor = Editor::default();
    let c = &mut e.session.circuit;
    let pin = c.add_component(Component::new(Kind::Pin, p(190, 160)));
    let edge = c.add_component(Component::new(Kind::Pin, p(300, 160)));
    let wire = c.add_wire(p(80, 200), p(140, 200)).unwrap();
    let mut f = Component::new(Kind::Frame, p(100, 100));
    f.label = "Arithmetic".into();
    let id = c.add_component(f);
    e.sync_project();
    let mut i = frame(1.);
    let mut index = HoverIndex::default();
    for (at, expected) in [
        (p(120, 100), Some(id)),
        (p(120, 88), Some(id)),
        (p(200, 240), Some(id)),
        (p(240, 140), None),
        (p(180, 160), Some(pin)),
        (p(300, 160), Some(edge)),
        (p(100, 200), Some(wire)),
    ] {
        let world = bounds::pos(at).to_vec();
        assert_eq!(e.hit(world, i.tolerance()), expected);
        let hit = index.pick(&e, world, i.tolerance());
        assert_eq!(hit.body.or_else(|| hit.wire.map(|w| w.id)), expected);
        i.pointer = Some(i.screen(at));
        i.clicked = true;
        i.modifiers.ctrl = expected == Some(wire);
        e.interact(&i, &[]);
        assert_eq!(e.session.selection, expected.into_iter().collect());
    }
    i = frame(1.);
    drag(&mut i, p(145, 130), p(230, 185));
    e.interact(&i, &[]);
    assert_eq!(e.session.selection, BTreeSet::from([pin]));
    release(&mut i);
    e.interact(&i, &[]);
    drag(&mut i, p(70, 80), p(150, 130));
    e.interact(&i, &[]);
    assert!(e.session.selection.contains(&id));
}

#[test]
fn base_visibility_filters_pointer_marquee_and_selection_until_placement() {
    let mut flags = BaseVisibility::default();
    assert!(flags.toggle(Kind::Pin));
    assert!(!BaseVisibility::is_base(Kind::Pin));
    for kind in [Kind::Text, Kind::Frame, Kind::Callout] {
        assert!(!flags.toggle(kind));
        assert!(flags.toggle(kind));
        let mut e: Editor = Editor::default();
        let c = Component::new(kind, Point::new(100, 100));
        let point = if kind == Kind::Text {
            bounds::bounds(&c).center()
        } else {
            bounds::pos(c.position)
        };
        let id = e.session.circuit.add_component(c);
        let pin = e
            .session
            .circuit
            .add_component(Component::new(Kind::Pin, Point::new(500, 500)));
        e.sync_project();
        let mut index = HoverIndex::default();
        for visible in [true, false, true] {
            e.set_base_visibility(kind, visible);
            let c = e.session.circuit.component(id).unwrap();
            assert_eq!(e.hit(point.to_vec(), 1.), visible.then_some(id));
            assert_eq!(
                index.pick(&e, point.to_vec(), 1.).body,
                visible.then_some(id)
            );
            assert_eq!(
                e.marquee_hits(c, RectF::from_center_size(point, Vec2F::splat(4.))),
                visible
            );
            if kind != Kind::Text {
                assert_eq!(e.annotation_hit(c, point, 1.), visible);
            }
            e.session.selection = BTreeSet::from([id]);
            assert_eq!(
                e.annotation_handle(Some(id), point.to_vec(), 1.).is_some(),
                visible && kind != Kind::Text
            );
            e.select_all();
            assert_eq!(e.session.selection.contains(&id), visible);
            assert!(e.session.selection.contains(&pin));
        }
        e.set_base_visibility(kind, false);
        assert_eq!(e.session.selection, BTreeSet::from([pin]));
        assert!(!e.can_undo());
        e.set_tool(Tool::Place(kind));
        e.place(Point::new(250, 100));
        assert!(e.base_visibility.shows(kind));
        e.set_base_visibility(kind, false);
        e.undo();
        e.redo();
        assert!(!e.base_visibility.shows(kind));
        assert!(e.session.selection.is_empty());
    }
}

#[test]
fn hiding_a_resizing_annotation_restores_the_original_without_history() {
    for kind in [Kind::Frame, Kind::Callout] {
        let mut e: Editor = Editor::default();
        let start = Point::new(100, 100);
        let id = e.session.circuit.add_component(Component::new(kind, start));
        e.session.selection.insert(id);
        e.sync_project();
        let revision = e.session.revision();
        let original = e.session.circuit.clone();
        let mut input = frame(1.);
        drag(&mut input, start, Point::new(80, 90));
        e.interact(&input, &[]);
        assert!(matches!(e.gesture, Some(Gesture::ResizeAnnotation { .. })));
        assert_ne!(e.session.circuit, original);
        e.set_base_visibility(kind, false);
        assert!(e.gesture.is_none() && e.session.selection.is_empty());
        release(&mut input);
        e.interact(&input, &[]);
        assert_eq!(e.session.circuit, original);
        assert_eq!(e.session.revision(), revision);
        assert!(!e.can_undo());
    }
}

#[test]
fn frame_click_and_drag_place_one_snapped_annotation_per_undo() {
    let p = Point::new;
    let mut e: Editor = Editor::default();
    let mut i = frame(1.);
    e.set_tool(Tool::Place(Kind::Frame));
    i.pointer = Some(i.screen(p(63, 69)));
    i.clicked = true;
    e.interact(&i, &[]);
    assert_eq!(
        e.session.circuit.components[0].grid_bounds(),
        (p(60, 70), p(260, 210))
    );
    e.undo();
    assert!(e.session.circuit.components.is_empty() && !e.can_undo());
    i = frame(1.);
    for (to, min, max) in [
        (p(93, 75), p(90, 80), p(310, 240)),
        (p(316, 244), p(310, 240), p(330, 260)),
    ] {
        e.set_tool(Tool::Place(Kind::Frame));
        drag(&mut i, p(308, 241), to);
        e.interact(&i, &[]);
        assert!(e.session.circuit.components.is_empty());
        assert_eq!(
            e.placement_at(Point::snapped(to.x as f32, to.y as f32))
                .grid_bounds(),
            (min, max)
        );
        release(&mut i);
        e.interact(&i, &[]);
        assert_eq!(e.session.circuit.components[0].grid_bounds(), (min, max));
        e.undo();
        assert!(e.session.circuit.components.is_empty() && !e.can_undo());
    }
}

#[test]
fn frame_resize_previews_all_corners_without_publishing_and_restores_in_one_step() {
    let p = Point::new;
    let mut e: Editor = Editor::default();
    let c = &mut e.session.circuit;
    c.add_wire(p(0, 130), p(80, 130));
    c.add_wire(p(80, 130), p(400, 130));
    let id = c.add_component(Component::new(Kind::Frame, p(100, 100)));
    let wires = c.wires.clone();
    e.session.selection.insert(id);
    e.sync_project();
    let original = (p(100, 100), p(300, 240));
    for (from, to, expected) in [
        (p(100, 100), p(64, 86), (p(60, 90), p(300, 240))),
        (p(300, 100), p(329, 250), (p(100, 220), p(330, 240))),
        (p(100, 240), p(302, 191), (p(280, 100), p(300, 190))),
        (p(300, 240), p(15000, 15000), (p(100, 100), p(10100, 10100))),
    ] {
        let mut i = frame(1.);
        drag(&mut i, from, to);
        e.interact(&i, &[]);
        e.sync_after_frame();
        assert_eq!(
            e.session.circuit.component(id).unwrap().grid_bounds(),
            expected
        );
        assert_eq!(
            e.session
                .project
                .main_circuit()
                .circuit
                .component(id)
                .unwrap()
                .grid_bounds(),
            original
        );
        assert!(!e.can_undo());
        release(&mut i);
        e.interact(&i, &[]);
        assert_eq!(e.session.circuit.wires, wires);
        e.undo();
        assert_eq!(
            e.session.circuit.component(id).unwrap().grid_bounds(),
            original
        );
        assert!(!e.can_undo());
        e.redo();
        assert_eq!(
            e.session.circuit.component(id).unwrap().grid_bounds(),
            expected
        );
        e.undo();
    }
    let mut i = frame(1.);
    drag(&mut i, p(100, 100), p(130, 160));
    e.interact(&i, &[]);
    escape(&mut e);
    assert_eq!(
        e.session.circuit.component(id).unwrap().grid_bounds(),
        original
    );
    assert!(!e.can_undo());
}

#[test]
fn callout_placement_pins_each_opposite_endpoint_and_undoes_once() {
    let mut e: Editor = Editor::default();
    let p = Point::new;
    let mut i = frame(1.);
    e.set_tool(Tool::Place(Kind::Callout));
    drag(&mut i, p(101, 99), p(202, 181));
    e.interact(&i, &[]);
    let preview = e.placement_at(p(200, 180));
    assert_eq!(preview.position, p(100, 100));
    assert_eq!((preview.callout.dx, preview.callout.dy), (100, 80));
    assert!(e.session.circuit.components.is_empty());
    release(&mut i);
    e.interact(&i, &[]);
    let original = e.session.circuit.components[0].clone();
    assert_eq!(original.callout, preview.callout);
    for (from, to, tail, head) in [
        (p(100, 100), p(134, 78), p(130, 80), p(200, 180)),
        (p(200, 180), p(44, 141), p(100, 100), p(40, 140)),
        (p(200, 180), p(30000, 100), p(100, 100), p(10100, 100)),
    ] {
        let mut i = frame(1.);
        i.pointer = Some(i.screen(from));
        let feedback = crate::drawing::feedback(&e, &i, HoverHit::default());
        assert_eq!(feedback.cursor, Some(crate::drawing::CanvasCursor::Grab));
        drag(&mut i, from, to);
        e.interact(&i, &[]);
        e.sync_after_frame();
        assert_eq!(
            e.session.project.main_circuit().circuit.components[0],
            original
        );
        release(&mut i);
        e.interact(&i, &[]);
        let updated = e.session.circuit.components[0].clone();
        assert_eq!(updated.position, tail);
        assert_eq!(updated.callout.head(tail), head);
        assert!(updated.callout.valid_at(tail));
        e.undo();
        assert_eq!(e.session.circuit.components[0], original);
        e.redo();
        assert_eq!(e.session.circuit.components[0], updated);
        e.undo();
        e.session.selection.insert(original.id);
    }
    e.undo();
    assert!(e.session.circuit.components.is_empty() && !e.can_undo());
}

#[test]
fn unlabeled_callout_picking_tracks_leader_and_wings_without_covering_the_interior() {
    let p = Point::new;
    let mut e: Editor = Editor::default();
    let pin = e
        .session
        .circuit
        .add_component(Component::new(Kind::Pin, p(190, 150)));
    let mut c = Component::new(Kind::Callout, p(100, 100));
    c.callout.dx = 120;
    c.callout.dy = 120;
    c.label.clear();
    let id = e.session.circuit.add_component(c);
    e.sync_project();
    let mut index = HoverIndex::default();
    for (elbow, stroke, wing) in [
        (slew_core::CalloutElbow::Straight, p(130, 130), p(217, 211)),
        (slew_core::CalloutElbow::Hv, p(160, 100), p(216, 212)),
        (slew_core::CalloutElbow::Vh, p(100, 160), p(212, 216)),
    ] {
        e.session.circuit.components[1].callout.elbow = elbow;
        for (point, expected) in [
            (stroke, Some(id)),
            (wing, Some(id)),
            (p(109, 92), None),
            (p(180, 150), Some(pin)),
            (p(130, 180), None),
        ] {
            let world = bounds::pos(point).to_vec();
            assert_eq!(e.hit(world, 1.), expected, "{elbow:?} {point:?}");
            assert_eq!(index.pick(&e, world, 1.).body, expected);
        }
        let blank = RectF::from_points(bounds::pos(p(120, 165)), bounds::pos(p(140, 180)));
        assert!(!e.marquee_hits(&e.session.circuit.components[1], blank));
    }
}

#[test]
fn callout_ink_and_picking_follow_the_nearest_measured_corner() {
    use crate::drawing::{CircuitCache, Painter, Viewport, editor_circuit};
    use crate::scene::{DrawOp, RecordingCanvasSink};
    use slew_core::CalloutElbow::{Hv, Straight, Vh};
    let sink = RecordingCanvasSink::default();
    let canvas = Viewport {
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(640., 480.)),
        camera: Camera {
            offset: Vec2F::ZERO,
            zoom: 1.,
        },
    };
    let p = Painter::new(
        &sink,
        canvas.rect,
        1.,
        crate::ResolvedTheme::from(&crate::Settings::default()),
    );
    let anchor = Point::new(260, 240);
    for elbow in [Straight, Hv, Vh] {
        for (dx, dy) in [(-180, -140), (180, -140), (-180, 140), (180, 140)] {
            let mut e: Editor = Editor::default();
            let mut c = Component::new(Kind::Callout, anchor);
            c.label = "Source".into();
            c.callout.elbow = elbow;
            c.callout.dx = dx;
            c.callout.dy = dy;
            let head = canvas.screen(c.callout.head(anchor));
            let id = e.session.circuit.add_component(c);
            editor_circuit(&p, &canvas, &e, &mut CircuitCache::default());
            let ops = sink.take();
            let pill = ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Rect { rect, .. } => Some(*rect),
                    _ => None,
                })
                .unwrap();
            let start = match (dx < 0, dy < 0) {
                (true, true) => pill.left_top(),
                (true, false) => pill.left_bottom(),
                (false, true) => pill.right_top(),
                (false, false) => pill.right_bottom(),
            };
            let first_leg = |a: PointF| match elbow {
                Straight => head,
                Hv => PointF::new(head.x, a.y),
                Vh => PointF::new(a.x, head.y),
            };
            assert!(
                matches!(ops[0], DrawOp::Line{points,..} if points == [start,first_leg(start)])
            );
            let c = e.session.circuit.component(id).unwrap();
            let check = |pt: PointF, hit: bool| {
                assert_eq!(e.hit(pt.to_vec(), 1.), hit.then_some(id));
                assert_eq!(
                    e.marquee_hits(c, RectF::from_center_size(pt, Vec2F::splat(0.5))),
                    hit
                );
            };
            check(pill.center(), true);
            check(start.lerp(first_leg(start), 0.5), true);
            if dx > 0 && dy < 0 {
                let old = canvas.screen(anchor);
                check(old.lerp(first_leg(old), 0.8), false);
            }
        }
    }
}

#[test]
fn callout_corner_ties_favor_left_bottom_and_coincident_tips_have_no_ink() {
    let mut c = Component::new(Kind::Callout, Point::new(10, 40));
    c.label = "Label".into();
    c.callout.arrow = slew_core::CalloutArrow::Both;
    c.callout.dx = 20;
    c.callout.dy = -20;
    let r = RectF::from_points(PointF::new(20., 10.), PointF::new(40., 30.));
    assert_eq!(
        bounds::callout_segments(&c, Some(r))[0][0],
        r.left_bottom().to_vec()
    );
    c.callout.dx = 30;
    c.callout.dy = -30;
    assert!(bounds::callout_segments(&c, Some(r)).is_empty());
}

#[test]
fn reset_pulse_poke_emits_one_trigger_per_click() {
    let mut e: Editor = Editor::default();
    let id = e
        .session
        .circuit
        .add_component(Component::new(Kind::ResetPulse, Point::new(100, 100)));
    e.set_tool(Tool::Poke);
    let mut i = frame(1.);
    i.pointer = Some(i.screen(Point::new(90, 100)));
    i.clicked = true;
    e.interact(&i, &[]);
    assert_eq!(
        e.simulation.actions,
        [crate::SimulationAction::TriggerResetPulse { id }]
    );
}

#[test]
fn auto_wire_setting_controls_drag_nudge_wire_contact_and_rotation() {
    let mut e: Editor = Editor::default();
    let _fixed = e
        .session
        .circuit
        .add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    let mut probe = Component::new(Kind::Probe, Point::new(100, 100));
    probe.facing = slew_core::Facing::West;
    let moving = e.session.circuit.add_component(probe);
    e.session.selection.insert(moving);
    e.auto_wire = false;

    // Keyboard nudge separates overlapping ports without adding wires when disabled.
    e.nudge(Point::new(40, 0));
    assert!(e.session.circuit.wires.is_empty());
    assert_eq!(
        e.session.circuit.component(moving).unwrap().position,
        Point::new(140, 100)
    );

    // Undo back to overlapping, then drag-move with setting disabled: still zero wires.
    e.undo();
    assert_eq!(
        e.session.circuit.component(moving).unwrap().position,
        Point::new(100, 100)
    );
    let mut i = frame(1.);
    drag(&mut i, Point::new(110, 100), Point::new(150, 120));
    e.interact(&i, &[]);
    release(&mut i);
    e.interact(&i, &[]);
    assert!(e.session.circuit.wires.is_empty());
    assert_eq!(
        e.session.circuit.component(moving).unwrap().position,
        Point::new(140, 120)
    );

    // Moving a port off an existing wire or rotating a wired gate leaves wires unchanged.
    let gate = e.session.circuit.add_component(Component::new(
        Kind::Gate(slew_core::Gate::Not),
        Point::new(300, 100),
    ));
    let gate_in = e.session.circuit.component(gate).unwrap().ports()[1];
    e.session.circuit.add_wire(Point::new(200, 100), gate_in);
    e.session.selection.clear();
    e.session.selection.insert(gate);
    e.nudge(Point::new(20, 20));
    assert_eq!(e.session.circuit.wires.len(), 1);
    assert_eq!(
        (e.session.circuit.wires[0].a, e.session.circuit.wires[0].b),
        (Point::new(200, 100), gate_in)
    );
    e.undo();
    e.session.selection.clear();
    e.session.selection.insert(gate);
    e.rotate();
    assert_eq!(e.session.circuit.wires.len(), 1);
    assert_eq!(
        (e.session.circuit.wires[0].a, e.session.circuit.wires[0].b),
        (Point::new(200, 100), gate_in)
    );

    // Re-enable setting: moving overlapping ports creates a connecting wire again.
    e.undo();
    e.auto_wire = true;
    e.session.selection.clear();
    e.session.selection.insert(gate);
    e.nudge(Point::new(20, 0));
    assert!(
        e.session
            .circuit
            .wires
            .iter()
            .any(|w| w.contains(gate_in + Point::new(20, 0)))
    );
}
