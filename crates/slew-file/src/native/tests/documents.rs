use super::*;
use slew_core::{ArtworkFont, Component, Kind, TextAnchor, plugin::api};

#[test]
fn custom_vector_artwork_and_styled_text_roundtrip_with_exact_pin_bindings() {
    let mut p = Project::default();
    let child = p.add("part".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let mut input = Component::new(Kind::Pin, Point::new(100, 100));
    input.bits = 4;
    let pin = c.add_component(input);
    let mut output = Component::new(Kind::Pin, Point::new(200, 100));
    output.output = true;
    let out = c.add_component(output);
    let mut symbol = Appearance {
        anchor: Point::new(100, 100),
        ports: BTreeMap::from([(pin, Point::new(110, 100)), (out, Point::new(110, 130))]),
        facing: Facing::East,
        shapes: vec![],
    };
    let a = Point::new(50, 50);
    let b = Point::new(80, 80);
    for shape in [
        Geometry::Rect { a, b, radius: 5 },
        Geometry::Curve {
            a,
            control: Point::new(80, 50),
            b,
        },
        Geometry::Rect { a, b, radius: 0 },
        Geometry::Ellipse { a, b },
        Geometry::Poly {
            points: vec![a, b, Point::new(120, 50)],
            closed: false,
        },
        Geometry::Poly {
            points: vec![a, b, Point::new(50, 80)],
            closed: true,
        },
        Geometry::Text {
            at: Point::new(100, 201),
            text: "A & B".into(),
            font: ArtworkFont {
                size: 18,
                bold: true,
                italic: true,
                ..Default::default()
            },
            anchor: TextAnchor::Middle,
        },
    ] {
        symbol
            .add(
                shape,
                Paint {
                    fill: Some([0; 3]),
                    width: 2,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    c.appearance = Some(symbol.clone());
    let instance = p.instance(child, Point::new(300, 150)).unwrap();
    p.main_circuit_mut().circuit.add_component(instance);
    IdentityAssignments::default().complete(&mut p).unwrap();
    for position in [Point::new(100, 100), Point::new(330, 140)] {
        let c = &mut p.circuit_mut(child).unwrap().circuit;
        let mut moved = c.component(pin).unwrap().clone();
        moved.position = position;
        c.replace_component(moved);
        p.refresh_interfaces(true);
        let bytes = serialize_native(&p).unwrap();
        let reopened = parse_native(&bytes).unwrap();
        assert_eq!(serialize_native(&reopened).unwrap(), bytes);
        let instance = &reopened.main_circuit().circuit.components[0];
        assert_eq!(
            instance.ports(),
            [Point::new(310, 150), Point::new(310, 180)]
        );
        assert_eq!(instance.port_width(0), Some(4));
        let part = &reopened.named("part").unwrap().circuit;
        let saved = part.appearance.as_ref().unwrap();
        assert_eq!(saved.bounds(), symbol.bounds());
        assert_eq!(saved.shapes, symbol.shapes);
        let input = part.components.iter().find(|c| !c.output).unwrap();
        assert_eq!(input.position, position);
        assert_eq!(saved.ports[&input.id], Point::new(110, 100));
    }
}

#[test]
fn plugin_definition_keeps_the_recorded_source_identity() {
    let mut p = Project::default();
    let source = PluginSource {
        plugin: "org.logisim-rs.course".into(),
        version: "1.0.0".into(),
        path: "course.wasm".into(),
        fallback: String::new(),
    };
    let component = api::Component {
        plugin: source.plugin.clone(),
        version: source.version.clone(),
        tool: api::Tool {
            id: "probe".into(),
            name: "Probe".into(),
            bounds: [[-20, -20], [20, 20]],
            ports: vec![api::Port {
                id: "in".into(),
                label: "Data".into(),
                at: [-20, 0],
                width: 32,
                output: false,
            }],
            graphics: vec![],
            properties: vec![],
            actions: vec![],
        },
        properties: Default::default(),
    };
    p.plugin_sources.push(source.clone());
    p.main_circuit_mut()
        .circuit
        .add_component(Component::from_plugin(component.clone(), Point::ZERO));
    IdentityAssignments::default().complete(&mut p).unwrap();
    let bytes = serialize_native(&p).unwrap();
    let reopened = parse_native(&bytes).unwrap();
    assert_eq!(serialize_native(&reopened).unwrap(), bytes);
    assert_eq!(reopened.plugin_sources, [source]);
    assert_eq!(
        reopened.main_circuit().circuit.components[0]
            .plugin
            .as_ref(),
        Some(&component)
    );
}
