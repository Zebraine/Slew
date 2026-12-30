use crate::{plugin::api, *};
use std::collections::BTreeSet;

#[test]
fn external_label_bounds_follow_world_sides_and_extend_visual_bounds() {
    let p = Point::new;
    let mut pin = Component::new(Kind::Pin, p(10, -20));
    assert_eq!(pin.label_bounds(), None);
    assert_eq!(pin.visual_bounds(), pin.grid_bounds());
    pin.label = "A".into();
    let (min, max) = pin.grid_bounds();
    for (side, a, b) in [
        (Facing::North, p(-18, -63), p(6, -44)),
        (Facing::South, p(-18, 4), p(6, 23)),
        (Facing::West, p(-54, -30), p(-30, -10)),
        (Facing::East, p(18, -30), p(42, -10)),
    ] {
        pin.label_facing = side;
        assert_eq!(pin.label_bounds(), Some((a, b)));
        assert_eq!(
            pin.visual_bounds(),
            (
                p(min.x.min(a.x), min.y.min(a.y)),
                p(max.x.max(b.x), max.y.max(b.y))
            )
        );
    }
    pin.facing = Facing::South;
    pin.label = "DATA\nB".into();
    assert_eq!(pin.label_bounds(), Some((p(34, -55), p(69, -17))));
}

#[test]
fn inline_and_blank_labels_use_body_bounds_and_other_labels_default_north() {
    for kind in [Kind::Text, Kind::Tunnel, Kind::Joystick, Kind::Button] {
        let mut c = Component::new(kind, Point::ZERO);
        c.label = "Label".into();
        if kind == Kind::Button {
            assert!(c.label_bounds().is_some());
            c.label_center = true;
        }
        assert_eq!(c.label_bounds(), None);
        assert_eq!(c.visual_bounds(), c.grid_bounds());
    }
    for kind in [
        Kind::Gate(Gate::Not),
        Kind::Splitter,
        Kind::PlaRom,
        Kind::Plugin,
    ] {
        let mut c = Component::new(kind, Point::ZERO);
        c.label = "  \n".into();
        assert_eq!(c.label_bounds(), None);
        c.label = "Label".into();
        c.label_facing = Facing::South;
        assert_eq!(c.label_bounds().unwrap().1.y, c.grid_bounds().0.y - 8);
    }
}

fn check(mut c: Component) {
    for facing in Facing::ALL {
        c.facing = facing;
        let (min, max) = c.grid_bounds();
        assert!(min.x <= max.x && min.y <= max.y);
        let mut names = BTreeSet::new();
        for (i, p) in c.ports().into_iter().enumerate() {
            assert!(c.port_role(i).is_some());
            assert!(c.port_side(i).is_some());
            let name = c.port_name(i).unwrap();
            assert!(
                !name.trim().is_empty() && names.insert(name),
                "{:?} port {i}",
                c.kind
            );
            assert!(
                (min.x..=max.x).contains(&p.x) && (min.y..=max.y).contains(&p.y),
                "{:?} {facing:?} port {i}",
                c.kind
            );
        }
        for i in [c.local_ports().len(), usize::MAX] {
            assert_eq!(c.port_name(i), None, "{:?}", c.kind);
            assert_eq!(c.port_role(i), None);
            assert_eq!(c.port_side(i), None);
        }
    }
}

fn check_ports(mut c: Component, expected: &[(PortRole, Facing)]) {
    c.position = Point::new(-120, 370);
    for (turns, facing) in Facing::ALL.into_iter().enumerate() {
        c.facing = facing;
        assert_eq!(c.ports().len(), expected.len());
        for (i, &(role, side)) in expected.iter().enumerate() {
            let side = (0..turns).fold(side, |s, _| s.next());
            assert_eq!(c.port_role(i), Some(role), "{:?} {facing:?} {i}", c.kind);
            assert_eq!(c.port_side(i), Some(side), "{:?} {facing:?} {i}", c.kind);
        }
    }
}

#[test]
fn port_roles_and_sides_follow_electrical_direction_and_world_edges() {
    use Facing::*;
    use PortRole::*;
    let new = |kind| Component::new(kind, Point::ZERO);
    let out = (Output, East);
    let back = (Input, West);
    let bottom = (Input, South);
    let top = (Input, North);
    for kind in [Kind::Pin, Kind::Clock, Kind::Constant, Kind::PullResistor] {
        check_ports(new(kind), &[out]);
    }
    let mut pin = new(Kind::Pin);
    pin.output = true;
    check_ports(pin, &[(Input, East)]);
    for kind in [Kind::Power, Kind::Ground] {
        check_ports(new(kind), &[(Output, West)]);
    }
    check_ports(new(Kind::Tunnel), &[(Bidirectional, East)]);
    check_ports(new(Kind::Gate(Gate::And)), &[out, back, back]);
    let mut splitter = [(Bidirectional, East); 5];
    splitter[0].1 = West;
    check_ports(new(Kind::Splitter), &splitter);
    check_ports(
        new(Kind::Arithmetic(Arithmetic::Adder)),
        &[out, back, back, top, (Output, South)],
    );
    check_ports(
        new(Kind::Register),
        &[out, back, bottom, back, back, top, bottom],
    );
    let mut ram = new(Kind::Ram);
    for interface in [MemoryInterface::SharedSync, MemoryInterface::SharedAsync] {
        ram.memory.interface = interface;
        let count = ram.ports().len();
        check_ports(
            ram.clone(),
            &[(Bidirectional, East), back, bottom, bottom, bottom][..count],
        );
    }
    ram.memory.interface = MemoryInterface::Separate;
    check_ports(ram, &[out, back, back, bottom]);
}

#[test]
fn mux_select_follows_screen_side_while_data_ports_follow_facing() {
    use Facing::*;
    let mut mux = Component::new(Kind::Plexer(Plexer::Multiplexer), Point::ZERO);
    for (facing, select) in Facing::ALL.into_iter().zip([South, West, South, West]) {
        mux.facing = facing;
        assert_eq!(mux.port_side(0), Some(facing));
        assert_eq!(mux.port_role(0), Some(PortRole::Output));
        assert_eq!(mux.port_side(1), Some(select));
        for i in 1..4 {
            assert_eq!(mux.port_role(i), Some(PortRole::Input));
        }
        for i in 2..4 {
            assert_eq!(mux.port_side(i), Some(facing.next().next()));
        }
    }
}

#[test]
fn interface_and_plugin_corner_ports_prefer_the_facing_axis() {
    use Facing::*;
    use PortRole::*;
    let mut c = Component::new(Kind::Subcircuit(1), Point::ZERO);
    c.interface.ports = vec![
        InterfacePort {
            pin: 1,
            ..Default::default()
        },
        InterfacePort {
            pin: 2,
            output: true,
            ..Default::default()
        },
    ];
    let expected = [(Input, West), (Output, East)];
    check_ports(c.clone(), &expected);
    c.interface.min = Point::new(0, -10);
    c.interface.max = Point::new(0, 10);
    check_ports(c.clone(), &expected);
    c.interface.max.x = 30;
    c.interface.ports[0].offset = c.interface.min;
    c.interface.ports[1].offset = c.interface.max;
    check_ports(c, &expected);
    let plugin = Component::from_plugin(
        api::Component {
            plugin: "demo".into(),
            version: "1".into(),
            properties: Default::default(),
            tool: api::Tool {
                id: "logic".into(),
                name: "Logic".into(),
                bounds: [[-20, -10], [0, 10]],
                ports: [
                    ("a", [-20, -10], false),
                    ("b", [10, 10], true),
                    ("en", [-10, -10], false),
                ]
                .into_iter()
                .map(|(id, at, output)| api::Port {
                    id: id.into(),
                    label: id.into(),
                    at,
                    width: 1,
                    output,
                })
                .collect(),
                graphics: vec![],
                properties: vec![],
                actions: vec![],
            },
        },
        Point::ZERO,
    );
    check_ports(plugin, &[(Input, West), (Output, East), (Input, North)]);
}

#[test]
fn all_terminal_names_are_unique_and_world_bounds_include_every_port() {
    let at = Point::new(-210, 370);
    for kind in [
        Kind::ControlledBuffer,
        Kind::ControlledInverter,
        Kind::PullResistor,
        Kind::Transistor,
        Kind::TransmissionGate,
        Kind::Pin,
        Kind::Tunnel,
        Kind::Text,
        Kind::Constant,
        Kind::Power,
        Kind::Ground,
        Kind::Probe,
        Kind::Splitter,
        Kind::BitExtender,
        Kind::Clock,
        Kind::Register,
        Kind::Counter,
        Kind::ShiftRegister,
        Kind::Random,
        Kind::Button,
        Kind::Switch,
        Kind::DipSwitch,
        Kind::Slider,
        Kind::Joystick,
        Kind::Keyboard,
        Kind::Tty,
        Kind::Led,
        Kind::SevenSegment,
        Kind::HexDisplay,
        Kind::RgbLed,
        Kind::DotMatrix,
        Kind::Rom,
        Kind::PlaRom,
        Kind::Ram,
    ]
    .into_iter()
    .chain(Gate::ALL.map(Kind::Gate))
    .chain(Parity::ALL.map(Kind::Parity))
    .chain(FlipFlop::ALL.map(Kind::FlipFlop))
    .chain(Latch::ALL.map(Kind::Latch))
    .chain(Plexer::ALL.map(Kind::Plexer))
    .chain(Arithmetic::ALL.map(Kind::Arithmetic))
    {
        let mut c = Component::new(kind, at);
        check(c.clone());
        c.gate_options.negated = 1;
        c.extension = Extension::Input;
        c.latch_enable = LatchEnable::None;
        c.sequential.counter_old = true;
        c.plexing.multibit = false;
        c.plexing.enable = true;
        c.arithmetic.bit_inputs = 8;
        c.io.matrix_input = MatrixInput::Rows;
        c.memory.interface = MemoryInterface::Separate;
        check(c);
    }
    let mut instance = Component::new(Kind::Subcircuit(1), at);
    for (i, label) in [" A ", "A", " ", " pin_3 ", " B "].into_iter().enumerate() {
        instance.interface.ports.push(InterfacePort {
            pin: i as u64 + 1,
            offset: Point::new(20, i as i32 * 10),
            label: label.into(),
            ..Default::default()
        });
    }
    assert_eq!(
        [0, 1, 2, 3, 4].map(|i| instance.port_name(i).unwrap()),
        ["pin_1", "pin_2", "pin_3_", "pin_3", "B"]
    );
    check(instance);
    let plugin = Component::from_plugin(
        api::Component {
            plugin: "demo".into(),
            version: "1".into(),
            properties: Default::default(),
            tool: api::Tool {
                id: "test".into(),
                name: "Test".into(),
                bounds: [[-20, -10], [0, 10]],
                ports: vec![api::Port {
                    id: "ready".into(),
                    label: "Ready".into(),
                    at: [10, 0],
                    width: 1,
                    output: true,
                }],
                graphics: vec![],
                properties: vec![],
                actions: vec![],
            },
        },
        at,
    );
    assert_eq!(plugin.port_name(0).as_deref(), Some("ready"));
    assert_eq!(
        plugin.grid_bounds(),
        (Point::new(-230, 360), Point::new(-200, 380))
    );
    check(plugin);
}

#[test]
fn selector_group_index_and_encoder_validity_follow_terminal_roles() {
    let selector = Component::new(Kind::Plexer(Plexer::BitSelector), Point::ZERO);
    assert_eq!(
        [0, 1, 2].map(|i| selector.port_name(i).unwrap()),
        ["out", "data", "group"]
    );
    let encoder = Component::new(Kind::Plexer(Plexer::PriorityEncoder), Point::ZERO);
    assert_eq!(
        [0, 1, 2, 3, 4].map(|i| encoder.port_name(i).unwrap()),
        ["out", "valid", "en_out", "en", "in0"]
    );
}

#[test]
fn frame_is_an_inert_bounded_annotation() {
    let mut p = Project::default();
    let c = Component::new(Kind::Frame, Point::new(-10, 40));
    assert!(c.kind.is_annotation() && c.kind.has_label() && !c.kind.rotatable());
    assert_eq!(c.grid_bounds(), (c.position, Point::new(190, 180)));
    assert!(c.ports().is_empty());
    assert_eq!((c.color, c.frame.fill_alpha), ([23, 88, 203], 41));
    p.main_circuit_mut().circuit.add_component(c);
    for (width, height, valid) in [
        (20, 10000, true),
        (19, 20, false),
        (20, 10001, false),
        (10000, 20, true),
    ] {
        let c = &mut p.main_circuit_mut().circuit.components[0];
        c.frame.width = width;
        c.frame.height = height;
        assert_eq!(p.validate().is_ok(), valid);
    }
    p.main_circuit_mut().circuit.components[0].position.x = i32::MAX;
    assert!(p.validate().is_err());
}
