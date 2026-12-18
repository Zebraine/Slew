use crate::{plugin::api, *};
use std::collections::BTreeSet;

fn check(mut c: Component) {
    for facing in Facing::ALL {
        c.facing = facing;
        let (min, max) = c.grid_bounds();
        assert!(min.x <= max.x && min.y <= max.y);
        let mut names = BTreeSet::new();
        for (i, p) in c.ports().into_iter().enumerate() {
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
        assert_eq!(c.port_name(c.local_ports().len()), None, "{:?}", c.kind);
        assert_eq!(c.port_name(usize::MAX), None);
    }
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
