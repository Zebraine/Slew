#![forbid(unsafe_code)]
use super::*;
use slew_editor::appearance::{AppearanceEditor, Target};

fn slot(w: &TestWindow, label: &str) -> usize {
    Form::build(&w.rt.state.m)
        .rows
        .into_iter()
        .find_map(|r| match r {
            Row::Field(i, name, _) if name == label => Some(i),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {label}"))
}
#[test]
fn facing_pads_select_directions_and_optional_center() {
    use slew_core::Facing;
    let mut w = TestWindow::new(0);
    let up = slot(&w, "Label up");
    w.reveal_and_click(&format!("facing{up}-west"));
    assert_eq!(w.rt.state.m.editor.session.circuit.label.up, Facing::West);
    w.act(A::Tool(Tool::Place(Kind::Button)));
    let facing = slot(&w, "Facing");
    assert!(w.rt.presented(&format!("choice{facing}")).is_none());
    assert!(w.rt.presented(&format!("facing{facing}-center")).is_none());
    for dir in Facing::ALL {
        let key = format!("facing{facing}-{}", dir.name().to_ascii_lowercase());
        w.reveal_and_click(&key);
        assert_eq!(w.rt.state.m.editor.template.facing, dir);
        let cell =
            w.rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(&key))
                .unwrap();
        assert_eq!(cell.help.as_deref(), Some(dir.name()));
        assert!(cell.focusable && cell.border_color.is_none());
        assert_eq!(cell.fill, ui::chrome(&w.rt.state).indicator);
    }
    let location = slot(&w, "Label location");
    let key = |dir| format!("facing{location}-{dir}");
    w.reveal_and_click(&key("center"));
    assert!(w.rt.state.m.editor.template.label_center);
    let [x, y, width, height] = w.rt.presented(&key("center")).unwrap().0;
    assert_eq!((width, height), (24., 24.));
    for (dir, dx, dy) in [
        ("north", 0., -1.),
        ("south", 0., 1.),
        ("west", -1., 0.),
        ("east", 1., 0.),
    ] {
        let [left, top, _, _] = w.rt.presented(&key(dir)).unwrap().0;
        assert_eq!((left - x, top - y), (dx * (width + 2.), dy * (height + 2.)));
    }
    w.reveal_and_click(&key("south"));
    assert!(!w.rt.state.m.editor.template.label_center);
    assert_eq!(w.rt.state.m.editor.template.label_facing, Facing::South);
    w.close();
}

#[test]
fn slider_and_mapping() {
    let mut c = slew_core::Circuit::default();
    let mut slider = Component::new(Kind::Slider, Point::new(180, 200));
    slider.bits = 8;
    slider.io.slider_value = 10;
    let id = c.add_component(slider);
    let mut splitter = Component::new(Kind::Splitter, Point::new(320, 200));
    splitter.bits = 8;
    splitter.splitter.fanout = 4;
    splitter.splitter.distribute(8, false);
    let bus = c.add_component(splitter);
    let mut w = fixture("slider", &Project::single("Slider", c));
    w.act(A::Issue([id].into()));
    w.act(A::Section(3));
    for key in ["rotateTarget", "duplicateTarget", "deleteTarget"] {
        w.visible_in("inspector", key);
    }
    let i = slot(&w, "Value (hex)");
    let key = format!("slider{i}");
    w.reveal("sidebar", &key);
    let ([x, y, width, _], _) = w.rt.presented(&key).unwrap();
    w.rt.pointer_down(x + 6., y + 6.);
    for fraction in [0.2, 0.5, 0.9] {
        w.rt.pointer_move(x + 6. + (width - 12.) * fraction, y + 6.);
        w.frame(None);
        let value = w.rt.state.shell.number_preview.as_ref().unwrap().2;
        assert!((value as f32 - 255. * fraction).abs() < 1.);
        assert_eq!(Form::target(&w.rt.state.m).unwrap().io.slider_value, 10);
        assert!(!w.rt.state.m.editor.can_undo());
    }
    w.rt.pointer_up(x + width, y + 6.);
    w.frame(None);
    assert_eq!(Form::target(&w.rt.state.m).unwrap().io.slider_value, 255);
    w.act(A::Command(C::Undo));
    assert_eq!(
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .component(id)
            .unwrap()
            .io
            .slider_value,
        10
    );
    assert!(!w.rt.state.m.editor.can_undo());
    w.act(A::Issue([bus].into()));
    let i = slot(&w, "Bit 0");
    w.reveal_and_click(&format!("choice{i}"));
    assert_eq!(w.rt.state.popup.as_ref().unwrap().levels[0].items.len(), 5);
    w.click("menuRow-0-4");
    assert_eq!(
        Form::target(&w.rt.state.m).unwrap().splitter.mapping[0],
        Some(3)
    );
    w.reveal_and_click(&format!("choice{i}"));
    w.key(Key::Home, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(
        Form::target(&w.rt.state.m).unwrap().splitter.mapping[0],
        None
    );
    w.close();
}
#[test]
fn plugin_source_precedes_label_and_action_argument_stays_editable() {
    use slew_plugin_api as api;
    let manifest = api::Manifest {
        abi: api::ABI_VERSION,
        id: "test.rune".into(),
        name: "Display library".into(),
        version: "1".into(),
        tools: vec![api::Tool {
            id: "action".into(),
            name: "Display".into(),
            bounds: [[0, 0], [30, 30]],
            ports: vec![],
            graphics: vec![],
            properties: vec![],
            actions: vec![api::Action {
                id: "invoke".into(),
                label: "Invoke".into(),
                argument: Some("Text".into()),
            }],
        }],
    };
    let mut w = TestWindow::new(0);
    let m = &mut w.rt.state.m;
    let id = m
        .editor
        .session
        .circuit
        .add_component(Component::from_plugin(
            manifest.components().remove(0),
            Point::new(800, 180),
        ));
    m.libraries.push(manifest.into());
    m.editor.sync_project();
    w.act(A::Issue([id].into()));
    let nodes = w.rt.elements();
    let source = nodes
        .iter()
        .find(|e| e.text.as_deref() == Some("Source Display library"))
        .unwrap();
    assert!(!source.focusable && source.border_color.is_none());
    assert!(source.rect[1] < w.rt.presented("prop0").unwrap().0[1]);
    assert!(!nodes.iter().any(|e| e.text.as_deref() == Some("Component")));
    let key = format!("argument-{id}-0");
    w.reveal("sidebar", &key);
    w.replace(&key, "sample 42");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(
        w.rt.state.m.editor.simulation.plugin_arguments[&(id, "invoke".into())],
        "sample 42"
    );
    w.close();
}
#[test]
fn appearance_controls() {
    let mut circuit = slew_core::Circuit::default();
    let pins = ["Clock", "Data"].map(|label| {
        let mut pin = Component::new(
            Kind::Pin,
            Point::new(150, 100 + 100 * circuit.components.len() as i32),
        );
        pin.label = label.to_owned();
        circuit.add_component(pin)
    });
    let mut project = Project::single("Art", circuit);
    let mut art = project.main_circuit().editable_appearance();
    art.shapes.clear();
    let ids = [20, 40, 60].map(|x| {
        art.add(
            slew_core::Geometry::Rect {
                a: Point::new(x, 10),
                b: Point::new(x + 40, 60),
                radius: 0,
            },
            Default::default(),
        )
        .unwrap()
    });
    project.main_circuit_mut().circuit.appearance = Some(art);
    let mut w = fixture("artwork", &project);
    w.act(A::Mode(true));
    w.act(A::Target(Target::Anchor));
    let facing = slot(&w, "Facing");
    w.reveal_and_click(&format!("facing{facing}-north"));
    assert_eq!(
        AppearanceEditor::current(&w.rt.state.m.editor).facing,
        slew_core::Facing::North
    );
    w.act(A::Target(Target::Shape(ids[1])));
    let current = |w: &TestWindow| AppearanceEditor::current(&w.rt.state.m.editor);
    for (cmd, index) in [
        (C::AppearanceRaise, 2),
        (C::AppearanceLower, 1),
        (C::AppearanceFront, 2),
        (C::AppearanceBack, 0),
    ] {
        w.reveal_and_click(cmd.id());
        assert_eq!(current(&w).shapes[index].id, ids[1]);
    }
    let x = slot(&w, "X");
    let key = format!("prop{x}");
    w.reveal("sidebar", &key);
    w.replace(&key, "33");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(current(&w).shapes[0].geometry.handles()[0].x, 33);
    w.reveal_and_click(&key);
    for n in 1..=3 {
        w.key(Key::Tab, Mods::NONE);
        w.visible_in("inspector", &format!("prop{}", x + n));
        assert!(matches!(w.rt.state.edit,Some(Edit::Number(i,_)) if i==x+n));
    }
    w.key(Key::Escape, Mods::NONE);
    let fill = slot(&w, "Fill");
    w.reveal_and_click(&format!("check{fill}"));
    assert!(current(&w).shapes[0].paint.fill.is_some());
    w.reveal("sidebar", "ports");
    w.replace("ports", "data");
    assert!(w.rt.presented(&format!("port{}", pins[0])).is_none());
    w.reveal_and_click(&format!("port{}", pins[1]));
    assert_eq!(
        w.rt.state.m.appearance.selected,
        [Target::Port(pins[1])].into()
    );
    w.close();
}

#[test]
fn parity_bits_and_color_drafts_commit_once() {
    let mut c = slew_core::Circuit::default();
    let mut gate = Component::new(Kind::Parity(slew_core::Parity::Odd), Point::new(200, 200));
    gate.parity.inputs = 32;
    gate.color = [18; 3];
    let id = c.add_component(gate);
    let mut w = fixture("parity", &Project::single("Parity", c));
    w.act(A::Issue([id].into()));
    w.reveal_and_click("bit0");
    assert_eq!(Form::target(&w.rt.state.m).unwrap().parity.negated, 1 << 31);
    let i = Form::build(&w.rt.state.m)
        .rows
        .into_iter()
        .find_map(|r| match r {
            Row::Field(i, _, Control::Color(v)) if v == [18; 3] => Some(i),
            _ => None,
        })
        .unwrap();
    let prop = format!("prop{i}");
    w.reveal("sidebar", &prop);
    w.replace(&prop, "#12ABzz");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.elements().iter().any(|e| {
        e.key.as_deref() == Some("error") && e.text.as_deref() == Some("Enter 6 hex digits")
    }));
    let color = |w: &TestWindow| {
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .component(id)
            .unwrap()
            .color
    };
    assert_eq!(color(&w), [18; 3]);
    w.replace(&prop, "#12AB34");
    w.key(Key::Tab, Mods::NONE);
    assert_eq!(color(&w), [18, 171, 52]);
    w.reveal_and_click(&format!("color{i}"));
    w.replace("channel1", "23");
    w.click("dismiss");
    assert_eq!(color(&w), [18, 171, 52]);
    w.reveal_and_click(&format!("color{i}"));
    w.replace("channel1", "23");
    w.click("accept");
    assert_eq!(color(&w), [18, 23, 52]);
    w.act(A::Command(C::Undo));
    assert_eq!(color(&w), [18, 171, 52]);
    w.act(A::Command(C::Undo));
    assert_eq!(color(&w), [18; 3]);
    w.act(A::Command(C::Undo));
    assert!(!w.rt.state.m.editor.can_undo());
    w.close();
}

#[test]
fn shrinking_a_property_only_truncates_data_on_release_and_undo_restores_it() {
    let mut c = slew_core::Circuit::default();
    let mut targets = vec![];
    for (i, kind) in [Kind::Rom, Kind::Ram, Kind::PlaRom, Kind::Splitter]
        .into_iter()
        .enumerate()
    {
        let mut part = Component::new(kind, Point::new(200 + 300 * i as i32, 180));
        let labels: &[&str] = match kind {
            Kind::Rom | Kind::Ram => {
                part.memory.address_bits = 24;
                part.bits = 32;
                part.memory.contents.set(0xffffff, 0xdeadbeef);
                &["Address bits", "Data bits"]
            }
            Kind::Splitter => {
                part.bits = 32;
                part.splitter.distribute(32, false);
                part.splitter.mapping[31] = None;
                &["Data bits"]
            }
            _ => {
                part.pla.resize(32, 32, 32);
                part.pla.set_input(31, 31, slew_core::PlaInput::Inverted);
                part.pla.set_output(31, 31, true);
                &["Input bits", "AND terms", "Output bits"]
            }
        };
        targets.push((c.add_component(part), labels));
    }
    let mut w = TestWindow::with_state(State::new(None, None));
    w.rt.state.m.replace_circuit(c);
    for (id, labels) in targets {
        for label in labels {
            w.act(A::Issue([id].into()));
            let before = w.rt.state.m.editor.session.circuit.clone();
            let key = format!("slider{}", slot(&w, label));
            w.reveal("sidebar", &key);
            let ([x, y, width, h], _) = w.rt.presented(&key).unwrap();
            let y = y + h / 2.;
            for shrink in [false, true] {
                w.rt.pointer_down(x + width / 2., y);
                w.rt.pointer_move(x, y);
                w.frame(None);
                assert_eq!(w.rt.state.m.editor.session.circuit, before);
                let end = if shrink { x } else { x + width };
                w.rt.pointer_move(end, y);
                w.rt.pointer_up(end, y);
                w.frame(None);
                if shrink {
                    assert_ne!(w.rt.state.m.editor.session.circuit, before, "{label}");
                    w.act(A::Command(C::Undo));
                }
                assert_eq!(w.rt.state.m.editor.session.circuit, before);
                assert!(!w.rt.state.m.editor.can_undo());
            }
        }
    }
    w.close();
}

#[test]
fn frame_canvas_gestures_and_inspector_edit_one_annotation() {
    let p = Point::new;
    let mut c = slew_core::Circuit::default();
    let pin = c.add_component(Component::new(Kind::Pin, p(190, 160)));
    let mut w = fixture("frame-gestures", &Project::single("Frames", c));
    w.rt.state.view.camera = slew_editor::Camera {
        zoom: 1.,
        offset: slew_editor::Vec2F::ZERO,
    };
    w.act(A::Tool(Tool::Place(Kind::Frame)));
    let screen = |w: &TestWindow, at| {
        let s = &w.rt.state;
        let point = s.view.screen(at);
        (s.slot[0] + point.x, s.slot[1] + point.y)
    };
    let click = |w: &mut TestWindow, at| {
        let (x, y) = screen(w, at);
        w.click_at(x, y);
    };
    let drag = |w: &mut TestWindow, from, to| {
        let (x, y) = screen(w, from);
        let (u, v) = screen(w, to);
        w.rt.pointer_move(x, y);
        w.rt.pointer_down(x, y);
        w.rt.pointer_move(u, v);
        w.frame(None);
        w.rt.pointer_up(u, v);
        w.frame(None);
    };
    click(&mut w, p(101, 98));
    let bounds = |w: &TestWindow| Form::target(&w.rt.state.m).unwrap().grid_bounds();
    assert_eq!(bounds(&w), (p(100, 100), p(300, 240)));
    w.act(A::Command(C::Undo));
    assert_eq!(w.rt.state.m.editor.session.circuit.components.len(), 1);
    w.act(A::Tool(Tool::Place(Kind::Frame)));
    drag(&mut w, p(102, 98), p(334, 273));
    let original = (p(100, 100), p(330, 270));
    assert_eq!(bounds(&w), original);
    let id = Form::target(&w.rt.state.m).unwrap().id;
    for (from, to, expected) in [
        (p(100, 100), p(82, 74), (p(80, 70), p(330, 270))),
        (p(330, 270), p(345, 290), (p(100, 100), p(350, 290))),
    ] {
        let (x, y) = screen(&w, from);
        w.rt.pointer_move(x, y);
        w.frame(None);
        assert_eq!(w.rt.cursor(), rune::Cursor::ResizeNwse);
        drag(&mut w, from, to);
        assert_eq!(bounds(&w), expected);
        w.act(A::Command(C::Undo));
        assert_eq!(bounds(&w), original);
    }
    click(&mut w, p(180, 160));
    assert_eq!(Form::target(&w.rt.state.m).unwrap().id, pin);
    drag(&mut w, p(140, 120), p(240, 195));
    assert_eq!(w.rt.state.m.editor.session.selection, [pin].into());
    click(&mut w, p(330, 200));
    assert_eq!(Form::target(&w.rt.state.m).unwrap().id, id);
    for (name, value) in [
        ("Label", "Address"),
        ("Width", "250"),
        ("Height", "180"),
        ("Fill opacity", "0"),
    ] {
        let key = format!("prop{}", slot(&w, name));
        w.reveal("sidebar", &key);
        w.replace(&key, value);
        w.key(Key::Enter, Mods::NONE);
    }
    let f = Form::target(&w.rt.state.m).unwrap();
    assert_eq!(f.label, "Address");
    assert_eq!(
        (f.frame.width, f.frame.height, f.frame.fill_alpha),
        (250, 180, 0)
    );
    w.act(A::Command(C::Undo));
    assert_eq!(Form::target(&w.rt.state.m).unwrap().frame.fill_alpha, 41);
    let color = slot(&w, "Color");
    w.reveal_and_click(&format!("color{color}"));
    w.replace("hex", "EF6A24FF");
    w.click("accept");
    assert_eq!(Form::target(&w.rt.state.m).unwrap().color, [239, 106, 36]);
    click(&mut w, p(230, 160));
    assert!(w.rt.state.m.editor.session.selection.is_empty());
    click(&mut w, p(112, 89));
    assert_eq!(Form::target(&w.rt.state.m).unwrap().id, id);
    w.close();
}

#[test]
fn native_primitive_inspector_controls_edit_the_placement_template() {
    let mut w = TestWindow::new(0);
    for (kind, label, value) in [
        (Kind::BitSlice, "LSB", "5"),
        (Kind::ResetPulse, "Pulse ticks", "42"),
        (Kind::HexDisplay, "Digits", "4"),
        (Kind::Callout, "Delta X", "-70"),
    ] {
        w.act(A::Tool(Tool::Place(kind)));
        let key = format!("prop{}", slot(&w, label));
        w.reveal("sidebar", &key);
        w.replace(&key, value);
        w.key(Key::Enter, Mods::NONE);
        let c = &w.rt.state.m.editor.template;
        match kind {
            Kind::BitSlice => assert_eq!(c.bit_slice.lsb, 5),
            Kind::ResetPulse => assert_eq!(c.reset_pulse.ticks, 42),
            Kind::HexDisplay => {
                assert_eq!(c.io.hex_digits, 4);
                assert!(!c.io.hex_show_dp);
                w.reveal_and_click(&format!("check{}", slot(&w, "Decimal point")));
                assert!(w.rt.state.m.editor.template.io.hex_show_dp);
            }
            Kind::Callout => assert_eq!(c.callout.dx, -70),
            _ => unreachable!(),
        }
    }
    for (kind, label, index) in [
        (Kind::ReductionGate, "Operation", 4),
        (Kind::LedBar, "Bit order", 1),
        (Kind::Breakpoint, "Mode", 1),
        (Kind::Callout, "Elbow", 2),
    ] {
        w.act(A::Tool(Tool::Place(kind)));
        w.reveal_and_click(&format!("choice{}", slot(&w, label)));
        w.click(&format!("menuRow-0-{index}"));
        let c = &w.rt.state.m.editor.template;
        match kind {
            Kind::ReductionGate => assert_eq!(c.reduction.op, slew_core::ReductionOp::Xor),
            Kind::LedBar => assert_eq!(c.led_bar.bit_order, slew_core::LedBarOrder::LsbFirst),
            Kind::Breakpoint => {
                assert_eq!(c.breakpoint.mode, slew_core::BreakpointMode::AssertEqual);
                slot(&w, "Data bits");
            }
            Kind::Callout => assert_eq!(c.callout.elbow, slew_core::CalloutElbow::Vh),
            _ => unreachable!(),
        }
    }
    w.close();
}

#[test]
fn native_primitive_canvas_and_breakpoint_status_follow_live_snapshots() {
    let p = Point::new;
    let mut c = slew_core::Circuit::default();
    c.add_component(Component::new(Kind::Clock, p(80, 60)));
    let pulse = c.add_component(Component::new(Kind::ResetPulse, p(120, 120)));
    let mut stop = Component::new(Kind::Breakpoint, p(220, 120));
    stop.breakpoint.active_high = false;
    stop.label = "Boot".into();
    stop.breakpoint.message = "Release reset".into();
    let stop = c.add_component(stop);
    c.add_wire(p(120, 120), p(220, 120));
    let mut source = Component::new(Kind::Pin, p(120, 220));
    source.bits = 16;
    c.add_component(source);
    let mut hex = Component::new(Kind::HexDisplay, p(250, 220));
    hex.io.set_hex_digits(4);
    c.add_component(hex);
    c.add_wire(p(120, 220), p(250, 220));
    let mut bar = Component::new(Kind::LedBar, p(250, 270));
    bar.bits = 16;
    c.add_component(bar);
    c.add_wire(p(250, 220), p(250, 270));
    let mut slice = Component::new(Kind::BitSlice, p(200, 320));
    slice.input_bits = 16;
    c.add_component(slice);
    c.add_wire(p(120, 220), p(120, 320));
    c.add_wire(p(120, 320), p(160, 320));
    c.add_component(Component::new(Kind::ReductionGate, p(290, 320)));
    c.add_wire(p(200, 320), p(250, 320));
    let mut callout = Component::new(Kind::Callout, p(340, 80));
    callout.callout.dx = -80;
    callout.callout.dy = 40;
    callout.callout.elbow = slew_core::CalloutElbow::Vh;
    callout.label = "Watch".into();
    c.add_component(callout);
    let mut w = fixture("native-instruments", &Project::single("Instruments", c));
    w.live_canvas();
    let v = &w.rt.state.m.editor.simulation.view;
    assert_eq!(v.reset_pulse_remaining[&pulse], 2);
    assert_eq!(v.hex_indicators.values().next().unwrap().len(), 4);
    assert_eq!(v.led_bar_lights.values().next().unwrap().len(), 16);
    w.compare_cold("native displays");
    let initial = v.hex_indicators.clone();
    let source = *v.inputs.keys().next().unwrap();
    w.act(A::Sim(slew_editor::SimulationAction::SetInput {
        id: source,
        value: 0xabcd,
    }));
    w.until(|s| s.m.editor.simulation.view.inputs[&source].value == 0xabcd);
    assert_ne!(initial, w.rt.state.m.editor.simulation.view.hex_indicators);
    w.compare_cold("native displays changed");
    for tick in 1..=2 {
        w.click("sim1");
        w.until(|s| s.m.editor.simulation.view.ticks == tick);
        w.compare_cold("native tick");
    }
    let v = &w.rt.state.m.editor.simulation.view;
    assert!(!v.enabled && v.active_breakpoints.contains(&stop));
    assert_eq!(v.state_label(), "Paused at breakpoint");
    w.frame(Some("native-instruments"));
    let tree = w.rt.a11y_json();
    assert!(tree.contains("Paused at breakpoint") && tree.contains("Boot · Release reset"));
    w.click("sim0");
    w.until(|s| s.m.editor.simulation.view.enabled);
    assert!(w.rt.presented("breakpointHit").is_none());
    w.act(A::Tool(Tool::Poke));
    let s = &w.rt.state;
    let point = s.view.screen(p(110, 120));
    w.click_at(s.slot[0] + point.x, s.slot[1] + point.y);
    w.until(|s| s.m.editor.simulation.view.reset_pulse_remaining[&pulse] == 2);
    assert!(
        w.rt.state
            .m
            .editor
            .simulation
            .view
            .active_breakpoints
            .is_empty()
    );
    w.compare_cold("native pulse reloaded");
    w.close();
}
