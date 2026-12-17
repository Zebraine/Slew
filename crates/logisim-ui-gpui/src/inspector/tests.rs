use super::*;
use logisim_core::{Gate, Geometry, Paint, Point};
use logisim_editor::appearance::{AppearanceEditor, Target};
use logisim_plugin_api::{self as api, PropertyKind};

fn selected(c: Component) -> CanvasModel {
    let mut m = CanvasModel::default();
    let id = m.editor.session.circuit.add_component(c);
    m.editor.session.selection.insert(id);
    m.editor.sync_project();
    m
}
fn slot(m: &CanvasModel, label: &str) -> usize {
    Form::build(m)
        .rows
        .into_iter()
        .find_map(|r| match r {
            Row::Field(i, k, _) if k == label => Some(i),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {label}"))
}
fn change(m: &mut CanvasModel, k: &str, v: Value) {
    let i = slot(m, k);
    Form::apply(m, i, v, false)
}
fn target(m: &CanvasModel) -> &Component {
    Form::target(m).unwrap()
}

#[test]
fn gate_drag_and_label_are_separate_undo_transactions() {
    let mut m = selected(Component::new(Kind::Gate(Gate::And), Point::ZERO));
    let original = target(&m).clone();
    let inputs = slot(&m, "Inputs");
    for n in 3..=6 {
        Form::apply(&mut m, inputs, Value::Number(n), true)
    }
    m.editor.commit_properties();
    assert_eq!(target(&m).input_count(), 6);
    change(&mut m, "Label", Value::Text("读出 Ready".into()));
    assert_eq!(target(&m).label, "读出 Ready");
    m.editor.undo();
    assert_eq!(target(&m).input_count(), 6);
    assert_eq!(target(&m).label, original.label);
    m.editor.undo();
    assert_eq!(target(&m), &original);
    assert!(!m.editor.can_undo());
    m.editor.redo();
    assert_eq!(target(&m).input_count(), 6)
}

#[test]
fn width_changes_maintain_dependent_values_and_templates_stay_out_of_undo() {
    let mut c = Component::new(Kind::Slider, Point::ZERO);
    c.io.slider_value = 255;
    let mut m = selected(c);
    change(&mut m, "Data bits", Value::Number(3));
    assert_eq!(target(&m).io.slider_value, 7);
    m.editor.undo();
    assert_eq!(target(&m).io.slider_value, 255);
    m.editor.set_tool(Tool::Place(Kind::Counter));
    change(&mut m, "Data bits", Value::Number(5));
    assert_eq!(m.editor.template.sequential.counter_max, 31);
    assert!(!m.editor.can_undo());
    m.editor.set_tool(Tool::Place(Kind::Splitter));
    change(&mut m, "Fan out", Value::Number(3));
    change(&mut m, "Bit 0", Value::Index(3));
    assert_eq!(target(&m).splitter.mapping[0], Some(2));
}
#[test]
fn memory_pla_display_and_terminals_round_trip() {
    for (kind, key, value) in [
        (Kind::Rom, "Address bits", Value::Number(13)),
        (Kind::Ram, "Data bits", Value::Number(19)),
        (Kind::PlaRom, "AND terms", Value::Number(17)),
        (
            Kind::DotMatrix,
            "On color",
            Value::Color(vec![11, 22, 33, 44]),
        ),
        (Kind::Keyboard, "Buffer length", Value::Number(123)),
        (Kind::Tty, "Display rows", Value::Number(24)),
        (Kind::Pin, "Three-state input", Value::Check(false)),
    ] {
        let mut c = Component::new(kind, Point::ZERO);
        if kind == Kind::Pin {
            c.pin.three_state = true
        }
        let mut m = selected(c);
        let before = target(&m).clone();
        change(&mut m, key, value);
        assert_ne!(target(&m), &before, "{kind:?}");
        if kind.is_memory() {
            assert!(Form::build(&m).rows.iter().any(|r| matches!(
                r,
                Row::Button(
                    _,
                    Action::Dialog(Dialog::Memory { placing: false, .. }),
                    true
                )
            )))
        }
        m.editor.undo();
        assert_eq!(target(&m), &before)
    }
}

#[test]
fn artwork_shape_and_port_move_keep_pin_identity_and_undo() {
    let mut m = selected(Component::new(Kind::Pin, Point::new(10, 30)));
    let id = target(&m).id;
    m.editor.session.context.appearance_mode = true;
    let mut a = AppearanceEditor::current(&m.editor);
    let shape = a
        .add(
            Geometry::Rect {
                a: Point::ZERO,
                b: Point::new(80, 80),
                radius: 0,
            },
            Paint::default(),
        )
        .unwrap();
    m.editor.session.circuit.appearance = Some(a.clone());
    m.editor.sync_project();
    m.appearance
        .select_target(&mut m.editor, Target::Shape(shape));
    let i = slot(&m, "Corner radius ");
    for n in [2, 5, 8] {
        Form::apply(&mut m, i, Value::Number(n), true)
    }
    m.editor.commit_properties();
    let changed = AppearanceEditor::current(&m.editor);
    assert!(
        changed
            .shapes
            .iter()
            .any(|s| s.id == shape && matches!(s.geometry, Geometry::Rect { radius: 8, .. }))
    );
    m.appearance.select_target(&mut m.editor, Target::Port(id));
    change(&mut m, "X", Value::Number(113));
    assert_eq!(AppearanceEditor::current(&m.editor).ports[&id].x, 110);
    assert_eq!(
        m.editor.session.circuit.component(id).unwrap().position,
        Point::new(10, 30)
    );
    m.editor.undo();
    assert_eq!(AppearanceEditor::current(&m.editor), changed);
    m.editor.undo();
    assert_eq!(AppearanceEditor::current(&m.editor), a);
}

#[test]
fn plugin_kinds_arguments_and_faults_use_manifest_definitions() {
    let props = [
        ("bool", "false", PropertyKind::Boolean),
        ("int", "1", PropertyKind::Integer { min: 0, max: 10 }),
        (
            "mode",
            "a",
            PropertyKind::Choice {
                values: vec!["a".into(), "b".into()],
            },
        ),
    ];
    let manifest = api::Manifest {
        execution: None,
        abi: 3,
        id: "test".into(),
        version: "1".into(),
        name: "Unit".into(),
        tools: vec![api::Tool {
            id: "demo".into(),
            name: "Display".into(),
            bounds: [[0, 0], [20, 20]],
            ports: vec![],
            graphics: vec![],
            properties: props
                .into_iter()
                .map(|(id, default, kind)| api::Property {
                    id: id.into(),
                    label: id.into(),
                    default: default.into(),
                    kind,
                })
                .collect(),
            actions: vec![api::Action {
                id: "run".into(),
                label: "Start".into(),
                argument: Some("Argument".into()),
            }],
        }],
    };
    let mut m = selected(Component::from_plugin(
        manifest.components().remove(0),
        Point::ZERO,
    ));
    assert!(
        Form::build(&m)
            .rows
            .iter()
            .any(|r| matches!(r,Row::Error(s) if s.contains("Missing plugin")))
    );
    m.libraries.push(manifest.into());
    change(&mut m, "bool", Value::Check(true));
    change(&mut m, "int", Value::Number(90));
    change(&mut m, "mode", Value::Index(1));
    let p = &target(&m).plugin.as_ref().unwrap().properties;
    assert_eq!(p["bool"], "true");
    assert_eq!(p["int"], "10");
    assert_eq!(p["mode"], "b");
    m.editor.undo();
    assert_eq!(target(&m).plugin.as_ref().unwrap().properties["mode"], "a");
    assert!(
        Form::build(&m)
            .rows
            .iter()
            .any(|r| matches!(r,Row::Argument(_,_,s,_) if s=="Argument"))
    );
    let id = target(&m).id;
    m.editor
        .simulation
        .view
        .plugin_errors
        .insert(id, "fault".into());
    let form = Form::build(&m);
    assert!(
        form.rows
            .iter()
            .any(|r| matches!(r,Row::Button(_,Action::Invoke(_,key),false) if key=="run"))
    );
    assert!(
        form.rows
            .iter()
            .any(|r| matches!(r,Row::Error(s) if s=="fault"))
    );
}

#[test]
fn every_catalogue_tool_has_a_renderable_grid_and_valid_slot_sequence() {
    let mut m = CanvasModel::default();
    for group in logisim_editor::workspace::library::groups() {
        for &kind in &group.tools {
            m.editor.set_tool(Tool::Place(kind));
            let form = Form::build(&m);
            let fields: Vec<_> = form
                .rows
                .iter()
                .filter_map(|row| {
                    if let Row::Field(i, ..) = row {
                        Some(*i)
                    } else {
                        None
                    }
                })
                .collect();
            assert!(!fields.is_empty(), "{kind:?}");
            assert_eq!(fields, (0..form.slot).collect::<Vec<_>>())
        }
    }
}
