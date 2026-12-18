use super::*;
use crate::input::CanvasInput;
use crate::{PointF, RectF, editor::Tool as CircuitTool, project::CircuitCommand};

fn sample(at: Point) -> CanvasInput {
    let mut sample = CanvasInput {
        rect: RectF::from_min_size(PointF::new(0., 0.), Vec2F::new(900., 800.)),
        ..Default::default()
    };
    sample.pointer = Some(sample.screen(at));
    sample
}
fn drag(art: &mut AppearanceEditor, e: &mut Editor, from: Point, to: Point) {
    let mut i = sample(to);
    i.dragging = true;
    i.drag_origin = Some(i.screen(from));
    art.interact(e, &i);
}
fn release(art: &mut AppearanceEditor, e: &mut Editor, at: Point) {
    art.interact(
        e,
        &CanvasInput {
            drag_stopped: true,
            ..sample(at)
        },
    );
}
fn click(art: &mut AppearanceEditor, e: &mut Editor, at: Point) {
    art.interact(
        e,
        &CanvasInput {
            clicked: true,
            ..sample(at)
        },
    );
}

#[test]
fn moving_an_overlapping_port_and_reverting_refresh_instances_without_moving_wires() {
    let mut e: Editor = Editor::default();
    let mut art = AppearanceEditor::default();
    let main = e.session.context.active;
    e.edit_project(CircuitCommand::Add, "child".into()).unwrap();
    let child = e.session.context.active;
    e.set_tool(CircuitTool::Place(Kind::Pin));
    e.place(Point::new(100, 100));
    let pin = e.session.circuit.components[0].id;
    e.switch_circuit(main);
    e.set_tool(CircuitTool::Place(Kind::Subcircuit(child)));
    e.place(Point::new(200, 200));
    let origin = e.session.circuit.components[0].ports()[0];
    e.session
        .circuit
        .add_wire(origin - Point::new(100, 0), origin);
    e.switch_circuit(child);
    e.session.context.appearance_mode = true;
    let before = e.session.project.main_circuit().circuit.clone();
    let a = AppearanceEditor::current(&e);
    assert_eq!(a.anchor, a.ports[&pin]);
    let delta = Point::new(-20, 30);
    let end = a.anchor + delta;
    art.select_target(&mut e, Target::Port(pin));
    drag(&mut art, &mut e, a.anchor, end);
    assert_eq!(art.preview(&e).ports[&pin], end);
    assert!(e.session.circuit.appearance.is_none());
    art.cancel();
    assert_eq!(art.preview(&e), a);
    drag(&mut art, &mut e, a.anchor, end);
    release(&mut art, &mut e, end);
    assert_eq!(art.preview(&e).anchor, a.anchor);
    let parent = &e.session.project.main_circuit().circuit;
    assert_eq!(parent.components[0].ports()[0], origin + delta);
    assert_eq!(parent.wires, before.wires);
    art.revert(&mut e);
    assert_eq!(e.session.project.main_circuit().circuit, before);
    e.undo();
    assert_eq!(e.session.project.main_circuit().circuit.wires, before.wires);
    assert_eq!(art.preview(&e).ports[&pin], end);
    e.undo();
    assert_eq!(e.session.project.main_circuit().circuit, before);
}

#[test]
fn polyline_handles_layers_and_clipboard_keep_artwork_identity() {
    let mut e: Editor = Editor::default();
    let mut art = AppearanceEditor::default();
    art.set_tool(&mut e, Tool::Polyline);
    let a = Point::new(200, 100);
    let b = Point::new(300, 120);
    let c = Point::new(320, 170);
    for p in [a, b, c] {
        click(&mut art, &mut e, p);
    }
    art.edit_keys(&mut e, |key| key == EditKey::Enter);
    let shape = art.preview(&e).shapes.last().unwrap().clone();
    assert_eq!(
        shape.geometry,
        Geometry::Poly {
            points: vec![a, b, c],
            closed: false
        }
    );
    art.tool = Tool::Select;
    let moved = b + Point::new(10, 30);
    drag(&mut art, &mut e, b, moved);
    release(&mut art, &mut e, moved);
    assert_eq!(
        art.preview(&e).shapes.last().unwrap().geometry.handles()[1],
        moved
    );
    art.command(&mut e, Command::Back);
    assert_eq!(art.preview(&e).shapes[0].id, shape.id);
    art.command(&mut e, Command::Copy);
    assert!(art.take_clipboard().is_some());
    assert!(art.take_clipboard().is_none());
    art.command(&mut e, Command::Paste);
    let pasted = art.preview(&e).shapes.last().unwrap().clone();
    assert_ne!(pasted.id, shape.id);
    assert_eq!(pasted.geometry.handles()[1], moved + Point::new(10, 10));
    assert_eq!(art.selected, BTreeSet::from([Target::Shape(pasted.id)]));
}

#[test]
fn curve_requires_a_control_point_and_invalid_inspector_geometry_is_ignored() {
    let mut e: Editor = Editor::default();
    let mut art = AppearanceEditor::default();
    art.set_tool(&mut e, Tool::Curve);
    let a = Point::new(200, 100);
    let b = Point::new(300, 120);
    let control = Point::new(320, 170);
    drag(&mut art, &mut e, a, b);
    release(&mut art, &mut e, b);
    assert!(!e.can_undo());
    click(&mut art, &mut e, control);
    let before = art.preview(&e);
    assert_eq!(
        before.shapes.last().unwrap().geometry,
        Geometry::Curve { a, control, b }
    );
    let mut invalid = before.clone();
    invalid.shapes.last_mut().unwrap().geometry = Geometry::Poly {
        points: vec![a],
        closed: false,
    };
    art.edit_properties(&mut e, &before, invalid, false);
    assert_eq!(art.preview(&e), before);
    e.undo();
    assert!(!e.can_undo());
}
