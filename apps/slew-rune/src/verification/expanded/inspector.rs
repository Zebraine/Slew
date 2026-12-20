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
fn plugin_action_argument() {
    use slew_plugin_api as api;
    let manifest = api::Manifest {
        abi: api::ABI_VERSION,
        id: "test.rune".into(),
        name: "Display".into(),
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
