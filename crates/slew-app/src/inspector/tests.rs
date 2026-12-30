use super::*;
use slew_core::{Gate, Geometry, Paint, Point};
use slew_editor::appearance::{AppearanceEditor, Target};
use slew_plugin_api::{self as api, PropertyKind};

fn selected(c: Component) -> WorkspaceState {
    let mut m = WorkspaceState::default();
    let id = m.editor.session.circuit.add_component(c);
    m.editor.session.selection.insert(id);
    m.editor.sync_project();
    m
}
fn slot(m: &WorkspaceState, label: &str) -> usize {
    Form::build(m)
        .rows
        .into_iter()
        .find_map(|r| match r {
            Row::Field(i, k, _) if k == label => Some(i),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {label}"))
}
fn change(m: &mut WorkspaceState, k: &str, v: Value) {
    let i = slot(m, k);
    Form::apply(m, i, v, false)
}
fn target(m: &WorkspaceState) -> &Component {
    Form::target(m).unwrap()
}

#[test]
fn directional_label_locations_only_offer_center_on_buttons() {
    for kind in [
        Kind::Subcircuit(2),
        Kind::Pin,
        Kind::Clock,
        Kind::Button,
        Kind::Switch,
        Kind::DipSwitch,
        Kind::Slider,
        Kind::Led,
        Kind::RgbLed,
        Kind::Probe,
    ] {
        let mut m = selected(Component::new(kind, Point::ZERO));
        change(&mut m, "Label location", Value::Index(2));
        assert_eq!(target(&m).label_facing, Facing::West);
        change(&mut m, "Label location", Value::Index(4));
        let button = kind == Kind::Button;
        assert_eq!(target(&m).label_center, button);
        assert!(
            Form::build(&m).rows.iter().any(|r| matches!(r,
                Row::Field(_, k, Control::Facing { selected, allow_center })
                    if k == "Label location" && *allow_center == button
                        && *selected == if button { 4 } else { 2 }
            )),
            "{kind:?}"
        );
        change(&mut m, "Label location", Value::Index(0));
        assert!(!target(&m).label_center);
        assert_eq!(target(&m).label_facing, Facing::East);
    }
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
        abi: 5,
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
    let missing = Form::build(&m);
    assert!(
        missing
            .rows
            .iter()
            .any(|r| matches!(r, Row::Error(s) if s.contains("Missing plugin")))
    );
    assert!(missing.rows.iter().any(|r| matches!(r,
        Row::Button(s, Action::File(slew_editor::FileAction::ResolvePlugins), true)
            if s == "Load Wasm Plugin…"
    )));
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
    let mut m = WorkspaceState::default();
    for group in slew_editor::workspace::library::groups() {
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

#[test]
fn legacy_unary_gate_sizes_are_filtered_without_normalizing_the_document() {
    use slew_core::GateSize;
    for gate in [Gate::Buffer, Gate::Not] {
        let mut c = Component::new(Kind::Gate(gate), Point::ZERO);
        c.gate_options.size = GateSize::Medium;
        let m = selected(c);
        let before = target(&m).clone();
        let size = Form::build(&m).rows.into_iter().find_map(|r| match r {
            Row::Field(_, k, Control::Choice(names, index)) if k == "Gate size" => {
                Some((names, index))
            }
            _ => None,
        });
        if gate == Gate::Buffer {
            assert!(size.is_none());
        } else {
            assert_eq!(size, Some((vec!["Narrow".into(), "Wide".into()], 0)));
        }
        assert_eq!(target(&m), &before);
        assert!(!m.editor.can_undo());
    }
}

#[test]
fn localized_terminal_and_logic_edits_keep_attached_wires_and_undo_atomically() {
    use slew_core::{Arithmetic, Latch, Plexer};
    use slew_editor::{Language, i18n::with_language};
    for language in Language::ALL {
        with_language(language, || {
            for (kind, key, value) in [
                (Kind::Keyboard, "Character encoding", Value::Index(1)),
                (Kind::Tty, "Character encoding", Value::Index(1)),
                (Kind::Gate(Gate::Xor), "XOR mode", Value::Index(1)),
                (
                    Kind::Arithmetic(Arithmetic::BitAdder),
                    "Inputs",
                    Value::Number(4),
                ),
                (
                    Kind::Plexer(Plexer::DisplayDecoder),
                    "Bus input",
                    Value::Check(false),
                ),
                (
                    Kind::Random,
                    "Seed (0 = automatic)",
                    Value::Number(i64::from(i32::MIN)),
                ),
                (
                    Kind::ControlledInverter,
                    "Negate control input",
                    Value::Check(true),
                ),
                (
                    Kind::Latch(Latch::Sr),
                    "Active-low preset / clear",
                    Value::Check(true),
                ),
            ] {
                let mut m = selected(Component::new(kind, Point::new(300, 200)));
                let port = target(&m).ports()[0];
                m.editor
                    .session
                    .circuit
                    .add_wire(port, port + Point::new(100, 0))
                    .unwrap();
                m.editor.sync_project();
                let before = m.editor.session.circuit.clone();
                change(&mut m, tr(key), value);
                let edited = target(&m);
                match kind {
                    Kind::Keyboard | Kind::Tty => assert_eq!(edited.bits, 16),
                    Kind::Gate(_) => assert!(edited.gate_options.xor_odd),
                    Kind::Arithmetic(_) => assert_eq!(edited.arithmetic.bit_inputs, 4),
                    Kind::Plexer(_) => assert!(!edited.plexing.multibit),
                    Kind::Random => assert_eq!(edited.sequential.random_seed, i32::MIN),
                    Kind::ControlledInverter => assert!(edited.bus.negate_control),
                    Kind::Latch(_) => assert!(edited.sequential.negate_controls),
                    _ => unreachable!(),
                }
                let after = m.editor.session.circuit.clone();
                assert_ne!(before, after, "{kind:?}");
                assert_eq!(after.wires, before.wires, "{kind:?}");
                m.editor.undo();
                assert_eq!(m.editor.session.circuit, before);
                assert!(!m.editor.can_undo());
                m.editor.redo();
                assert_eq!(m.editor.session.circuit, after);
            }
        });
    }
}

#[test]
fn plugin_source_is_read_only_and_rotation_keeps_the_tool_and_wires() {
    let tool = api::Tool {
        id: "first".into(),
        name: "Plugin tool A".into(),
        bounds: [[-20, -20], [20, 20]],
        ports: vec![api::Port {
            id: "out".into(),
            label: "Output".into(),
            at: [20, 0],
            width: 4,
            output: true,
        }],
        graphics: vec![api::Shape::Text {
            at: [-20, -20],
            text: "Pin".into(),
            size: 10,
            color: [0, 0, 0, 255],
        }],
        properties: vec![api::Property {
            id: "mode".into(),
            label: "Address".into(),
            default: "first".into(),
            kind: api::PropertyKind::Choice {
                values: vec!["first".into(), "second".into()],
            },
        }],
        actions: vec![api::Action {
            id: "go".into(),
            label: "User action".into(),
            argument: None,
        }],
    };
    let manifest = api::Manifest {
        abi: 5,
        id: "test.graphics".into(),
        version: "1".into(),
        name: "User library".into(),
        tools: vec![
            tool.clone(),
            api::Tool {
                id: "second".into(),
                name: "Plugin tool B".into(),
                ..tool
            },
        ],
    };
    manifest.validate().unwrap();
    let mut c = Component::from_plugin(manifest.components().remove(0), Point::new(200, 200));
    c.label = "User label".into();
    c.plugin
        .as_mut()
        .unwrap()
        .properties
        .insert("mode".into(), "second".into());
    let mut model = selected(c);
    let mut lib = api::presentation::Library::from(manifest);
    lib.presentation.translations.insert(
        "zh-CN".into(),
        [("User library".into(), "用户库".into())].into(),
    );
    model.libraries.push(lib);
    for (language, source) in [
        (slew_editor::Language::English, "Source User library"),
        (slew_editor::Language::SimplifiedChinese, "来源 用户库"),
    ] {
        slew_editor::i18n::with_language(language, || {
            let form = Form::build(&model);
            assert!(form.rows.windows(3).any(|rows| matches!(rows,
                [Row::Section(1, _), Row::Note(s), Row::Field(0, label, Control::Text(..))]
                if s == source && label == tr("Label")
            )));
            assert!(!form.rows.iter().any(|r| matches!(r,
                Row::Field(_, k, _) if k == tr("Component") || k == tr("Source")
            )));
        });
    }
    model
        .editor
        .session
        .circuit
        .add_wire(Point::new(220, 200), Point::new(240, 200))
        .unwrap();
    model.editor.sync_project();
    let before = model.editor.session.circuit.clone();
    change(&mut model, "Facing", Value::Index(1));
    let edited = target(&model);
    let plugin = edited.plugin.as_ref().unwrap();
    assert_eq!(plugin.tool.id, "first");
    assert_eq!(plugin.properties["mode"], "second");
    assert_eq!(edited.facing, Facing::South);
    assert_eq!(edited.ports(), [Point::new(200, 220)]);
    assert_eq!(edited.label, "User label");
    assert_eq!(model.editor.session.circuit.wires, before.wires);
    let rotated = model.editor.session.circuit.clone();
    model.editor.undo();
    assert_eq!(model.editor.session.circuit, before);
    model.editor.redo();
    assert_eq!(model.editor.session.circuit, rotated);
}

#[test]
fn only_sr_latches_can_drop_enable_and_layout_changes_keep_manual_control_positions() {
    use slew_core::{ControlPosition, Latch, LatchEnable};
    for latch in [Latch::D, Latch::Sr] {
        let mut m = selected(Component::new(Kind::Latch(latch), Point::ZERO));
        change(&mut m, "Trigger", Value::Index(2));
        if latch == Latch::D {
            assert_eq!(target(&m).latch_enable, LatchEnable::High);
            assert!(!m.editor.can_undo());
            continue;
        }
        assert!(!target(&m).latch_has_enable());
        change(&mut m, "New layout", Value::Check(false));
        assert_eq!(target(&m).sequential.controls, ControlPosition::Legacy);
        change(&mut m, "Preset / clear positions", Value::Index(1));
        change(&mut m, "New layout", Value::Check(true));
        assert_eq!(target(&m).sequential.controls, ControlPosition::BelowAbove);
        m.editor.undo();
        assert!(!target(&m).sequential.new_layout);
        assert_eq!(target(&m).sequential.controls, ControlPosition::BelowAbove);
    }
}

#[test]
fn circuit_inspector_keeps_label_without_simulation_issues_and_omits_live_section() {
    let mut m = selected(Component::new(Kind::Button, Point::ZERO));
    let id = target(&m).id;
    let rows = Form::build(&m).rows;
    assert!(matches!(&rows[..], [Row::Header(_),
            Row::Button(_, Action::Command(Command::ToolRotate), _),
            Row::Button(_, Action::Command(Command::Duplicate), true),
            Row::Button(_, Action::Delete, true),
            Row::Section(1, properties), ..] if properties == tr("Properties")));
    assert!(!rows.iter().any(|r| matches!(r, Row::Section(0, _))));
    m.editor.session.selection.clear();
    m.editor
        .simulation
        .view
        .issues
        .push(slew_editor::SimulationIssue {
            message: "example".into(),
            targets: [id].into(),
        });
    let rows = Form::build(&m).rows;
    assert!(
        matches!(&rows[..], [Row::Header(_), Row::Note(_), Row::Section(2,_), Row::Field(0, label, _), ..] if label == tr("Circuit label"))
    );
    assert!(!rows.iter().any(|r| matches!(
        r,
        Row::Section(0 | 4, _) | Row::Button(_, Action::Issue(_), _)
    )));
}

#[test]
fn font_choice_preserves_unavailable_names_and_undo_restores_them() {
    for kind in [Kind::Text, Kind::Pin] {
        let mut c = Component::new(kind, Point::ZERO);
        c.font.family = "Unavailable family".into();
        let mut m = selected(c);
        let form = Form::build(&m);
        assert!(form.rows.iter().any(|row| matches!(row, Row::Field(_, _, Control::FontFamily(name)) if name == "Unavailable family")));
        change(&mut m, "Font family", Value::Text("DejaVu Serif".into()));
        assert_eq!(target(&m).font.family, "DejaVu Serif");
        m.editor.undo();
        assert_eq!(target(&m).font.family, "Unavailable family");
        assert!(!m.editor.can_undo());
    }
}

#[test]
fn frame_properties_round_trip_without_requantizing_untouched_opacity() {
    let mut c = Component::new(Kind::Frame, Point::ZERO);
    c.frame.fill_alpha = 42;
    let mut m = selected(c.clone());
    let a = Point::new(-10, 30);
    m.editor.session.circuit.add_wire(a, Point::new(300, 30));
    m.editor.sync_project();
    let wires = m.editor.session.circuit.wires.clone();
    for (name, value) in [
        ("Label", Value::Text("ALU".into())),
        ("Width", Value::Number(500)),
        ("Height", Value::Number(30)),
        ("Color", Value::Color(vec![2, 3, 4, 255])),
        ("Font family", Value::Text("Noto Sans".into())),
        ("Font size", Value::Number(22)),
        ("Bold", Value::Check(true)),
        ("Italic", Value::Check(true)),
    ] {
        change(&mut m, name, value);
    }
    let f = target(&m);
    assert_eq!(f.label, "ALU");
    assert_eq!((f.frame.width, f.frame.height), (500, 30));
    assert_eq!(f.color, [2, 3, 4]);
    assert_eq!(f.font.family, "Noto Sans");
    assert_eq!(f.font.size, 22);
    assert!(f.font.bold && f.font.italic);
    assert_eq!(f.frame.fill_alpha, 42);
    for (percent, alpha) in [(0, 0), (16, 41), (100, 255)] {
        change(&mut m, "Fill opacity", Value::Number(percent));
        assert_eq!(target(&m).frame.fill_alpha, alpha);
    }
    assert_eq!(m.editor.session.circuit.wires, wires);
    m.editor.undo();
    assert_eq!(target(&m).frame.fill_alpha, 41);
    m.editor.redo();
    assert_eq!(target(&m).frame.fill_alpha, 255);
}

#[test]
fn native_properties_preserve_wires_and_each_edit_is_one_transaction() {
    use Value::*;
    use slew_core::{BreakpointMode, CalloutArrow, CalloutElbow, LedBarOrder, ReductionOp};
    let exercise = |kind, edits: &[(&str, Value)]| {
        let mut m = selected(Component::new(kind, Point::new(200, 100)));
        for port in target(&m).ports() {
            m.editor
                .session
                .circuit
                .add_wire(port, port + Point::new(0, 30));
        }
        m.editor.sync_project();
        let wires = m.editor.session.circuit.wires.clone();
        for (field, value) in edits {
            let before = target(&m).clone();
            change(&mut m, field, value.clone());
            let after = target(&m).clone();
            assert_ne!(before, after, "{kind:?} {field}");
            assert_eq!(m.editor.session.circuit.wires, wires, "{kind:?} {field}");
            m.editor.undo();
            assert_eq!(target(&m), &before, "{kind:?} {field}");
            m.editor.redo();
            assert_eq!(target(&m), &after, "{kind:?} {field}");
        }
        m
    };
    let facing = ("Facing", Index(1));
    let active = ("Active high", Check(false));
    let bits = ("Data bits", Number(16));
    let mut m = exercise(
        Kind::BitSlice,
        &[
            facing.clone(),
            ("Input bits", Number(16)),
            ("LSB", Number(7)),
            ("Output bits", Number(9)),
        ],
    );
    let c = target(&m);
    assert_eq!((c.input_bits, c.bit_slice.lsb, c.bits), (16, 7, 9));
    change(&mut m, "Input bits", Number(4));
    assert_eq!((target(&m).bit_slice.lsb, target(&m).bits), (3, 1));
    change(&mut m, "Output bits", Number(32));
    assert_eq!(target(&m).bits, 1);
    m.editor.undo();
    assert_eq!(
        (
            target(&m).input_bits,
            target(&m).bit_slice.lsb,
            target(&m).bits
        ),
        (16, 7, 9)
    );

    let m = exercise(
        Kind::ReductionGate,
        &[facing.clone(), bits.clone(), ("Operation", Index(5))],
    );
    assert_eq!(
        (target(&m).bits, target(&m).reduction.op),
        (16, ReductionOp::Xnor)
    );
    let m = exercise(
        Kind::ResetPulse,
        &[
            facing.clone(),
            ("Pulse ticks", Number(70_000)),
            active.clone(),
        ],
    );
    assert_eq!(target(&m).reset_pulse.ticks, 65_535);
    assert!(!target(&m).reset_pulse.active_high);

    let m = exercise(
        Kind::LedBar,
        &[
            facing.clone(),
            ("Data bits", Number(1)),
            ("Bit order", Index(1)),
            active.clone(),
            ("On color", Color(vec![1, 2, 3, 255])),
            ("Off color", Color(vec![4, 5, 6, 255])),
        ],
    );
    let bar = target(&m);
    assert_eq!(
        (bar.bits, bar.led_bar.bit_order),
        (2, LedBarOrder::LsbFirst)
    );
    assert!(!bar.io.active_high);
    assert_eq!(bar.io.on_color, [1, 2, 3, 255]);
    assert_eq!(bar.io.off_color, [4, 5, 6, 255]);
    let mut m = exercise(
        Kind::HexDisplay,
        &[("Digits", Number(10)), ("Decimal point", Check(true))],
    );
    assert_eq!((target(&m).io.hex_digits, target(&m).bits), (8, 4));
    assert_eq!(target(&m).ports().len(), 2);
    m.editor.undo();
    assert_eq!(target(&m).ports().len(), 1);
    change(&mut m, "Digits", Number(0));
    assert!(target(&m).io.hex_show_dp && target(&m).io.hex_digits == 1);

    let m = exercise(
        Kind::Breakpoint,
        &[
            facing,
            active,
            ("Mode", Index(1)),
            bits,
            ("Enabled", Check(false)),
            ("Message", Text("stop here".into())),
        ],
    );
    let c = target(&m);
    assert_eq!(c.breakpoint.mode, BreakpointMode::AssertEqual);
    assert!(!c.breakpoint.active_high && !c.breakpoint.enabled);
    assert_eq!(c.breakpoint.message, "stop here");
    assert_eq!(c.bits, 16);
    assert!(
        !Form::build(&m)
            .rows
            .iter()
            .any(|r| matches!(r,Row::Field(_,k,_) if k=="Active high"))
    );

    let mut m = exercise(
        Kind::Callout,
        &[
            ("Delta X", Number(-100)),
            ("Delta Y", Number(230)),
            ("Elbow", Index(2)),
            ("Arrow", Index(1)),
            ("Color", Color(vec![7, 8, 9, 189])),
            ("Label", Text("Path".into())),
            ("Font family", Text("DejaVu Sans".into())),
            ("Font size", Number(18)),
            ("Bold", Check(true)),
            ("Italic", Check(true)),
        ],
    );
    let c = target(&m);
    assert_eq!(
        (c.callout.dx, c.callout.dy, c.callout.elbow, c.callout.arrow),
        (-100, 230, CalloutElbow::Vh, CalloutArrow::Both)
    );
    assert_eq!((c.color, c.color_alpha), ([7, 8, 9], 189));
    assert_eq!(c.label, "Path");
    assert_eq!(c.font.family, "DejaVu Sans");
    assert!(c.font.size == 18 && c.font.bold && c.font.italic);
    change(&mut m, "Delta X", Number(0));
    change(&mut m, "Delta Y", Number(0));
    assert_eq!(target(&m).callout.dy, 230);
}

#[test]
fn native_inspector_translates_choices_without_changing_control_slots() {
    use slew_editor::i18n::{Language, with_language};
    for kind in [
        Kind::BitSlice,
        Kind::ReductionGate,
        Kind::ResetPulse,
        Kind::LedBar,
        Kind::HexDisplay,
        Kind::Breakpoint,
        Kind::Callout,
    ] {
        let m = selected(Component::new(kind, Point::ZERO));
        let fields = |lang| {
            with_language(lang, || {
                Form::build(&m)
                    .rows
                    .into_iter()
                    .filter_map(|r| match r {
                        Row::Field(i, label, c) => Some((
                            i,
                            label,
                            if let Control::Choice(options, _) = c {
                                options
                            } else {
                                vec![]
                            },
                        )),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
        };
        let en = fields(Language::English);
        let zh = fields(Language::SimplifiedChinese);
        assert_eq!(en.len(), zh.len());
        for ((slot, label, items), (index, name, choices)) in en.into_iter().zip(zh) {
            assert_eq!(slot, index);
            if matches!(label.as_str(), "X" | "Y") {
                assert_eq!(label, name);
            } else {
                assert_ne!(label, name, "{kind:?} {name}");
            }
            assert_eq!(items.len(), choices.len());
            for (item, choice) in items.iter().zip(choices) {
                assert_ne!(*item, choice);
            }
        }
    }
}
