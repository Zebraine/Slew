use super::*;
use crate::{Facing, GRID, Gate};
#[test]
fn moving_a_wire_keeps_attached_branch_and_fixed_pin_connected() {
    let mut d = Circuit::default();
    let pin = d.add_component(Component::new(Kind::Pin, Point::ZERO));
    let moving = d.add_wire(Point::ZERO, Point::new(100, 0)).unwrap();
    d.add_wire(Point::new(50, 0), Point::new(50, 100));
    d.move_selection(&BTreeSet::from([moving]), Point::new(20, 30));
    assert_eq!(d.component(pin).unwrap().position, Point::ZERO);
    assert!(
        d.wires
            .iter()
            .any(|w| w.id == moving && w.a == Point::new(20, 30) && w.b == Point::new(120, 30))
    );
    assert_eq!(d.connected_wires(moving).len(), d.wires.len());
}
#[test]
fn moving_a_whole_selection_translates_each_wire_once() {
    let mut d = Circuit::default();
    d.add_component(Component::new(Kind::Pin, Point::new(50, 0)));
    d.add_wire(Point::ZERO, Point::new(100, 0));
    d.move_selection(&d.ids(), Point::new(20, 30));
    assert_eq!(d.wires.len(), 1);
    assert_eq!(
        (d.wires[0].a, d.wires[0].b),
        (Point::new(20, 30), Point::new(120, 30))
    );
    assert_eq!(d.components[0].position, Point::new(70, 30));
}
#[test]
fn gates_have_grid_aligned_ports_in_all_orientations() {
    for gate in Gate::ALL {
        for facing in Facing::ALL {
            for inputs in 2..=8 {
                let mut c = Component::new(Kind::Gate(gate), Point::new(120, 80));
                c.facing = facing;
                c.gate_options.inputs = inputs;
                let ports = c.ports();
                assert_eq!(ports.len(), usize::from(c.input_count()) + 1);
                assert_eq!(
                    ports.iter().copied().collect::<BTreeSet<_>>().len(),
                    ports.len()
                );
                assert!(ports.iter().all(|p| p.x % GRID == 0 && p.y % GRID == 0));
            }
        }
    }
}
#[test]
fn moving_connected_gate_keeps_terminal_and_branch() {
    let mut d = Circuit::default();
    let id = d.add_component(Component::new(Kind::Gate(Gate::And), Point::new(200, 100)));
    let port = d.component(id).unwrap().ports()[1];
    d.add_wire(Point::new(0, port.y), port);
    d.add_wire(Point::new(50, port.y), Point::new(50, 200));
    d.move_selection(&BTreeSet::from([id]), Point::new(40, 30));
    assert!(
        d.wires
            .iter()
            .any(|w| w.a == port + Point::new(40, 30) || w.b == port + Point::new(40, 30))
    );
    assert!(d.junctions().contains(&Point::new(50, port.y)));
    assert!(d.wires.iter().all(|w| w.a.x == w.b.x || w.a.y == w.b.y));
}
#[test]
fn moving_a_terminal_on_a_wire_interior_preserves_both_sides() {
    let mut d = Circuit::default();
    let id = d.add_component(Component::new(Kind::Pin, Point::new(50, 0)));
    d.add_wire(Point::ZERO, Point::new(100, 0));
    d.move_selection(&BTreeSet::from([id]), Point::new(0, 30));
    let seed = d.wires[0].id;
    assert_eq!(d.connected_wires(seed).len(), d.wires.len());
    assert!(d.wires.iter().any(|w| w.contains(Point::new(50, 30))));
}
#[test]
fn crossing_is_separate_until_an_endpoint_forms_a_junction() {
    let mut d = Circuit::default();
    let a = d.add_wire(Point::new(0, 50), Point::new(100, 50)).unwrap();
    let b = d.add_wire(Point::new(50, 0), Point::new(50, 100)).unwrap();
    assert!(!d.connected_wires(a).contains(&b));
    assert!(d.junctions().is_empty());
    d.add_wire(Point::new(50, 50), Point::new(80, 50));
    assert!(d.connected_wires(a).contains(&b));
    assert!(d.junctions().contains(&Point::new(50, 50)));
}
#[test]
fn same_named_tunnels_join_separate_wires_without_changing_geometry() {
    let mut d = Circuit::default();
    for x in [0, 200] {
        let mut t = Component::new(Kind::Tunnel, Point::new(x, 0));
        t.label = "DATA".into();
        d.add_component(t);
    }
    let a = d.add_wire(Point::ZERO, Point::new(0, 50)).unwrap();
    let b = d.add_wire(Point::new(200, 0), Point::new(200, 50)).unwrap();
    assert!(d.connected_wires(a).contains(&b));
    d.components[1].bits = 4;
    assert!(d.connected_wires(a).contains(&b));
    d.components[1].label = "data".into();
    assert!(!d.connected_wires(a).contains(&b));
}
#[test]
fn rotation_preserves_existing_port_connections() {
    let mut d = Circuit::default();
    let id = d.add_component(Component::new(Kind::Gate(Gate::Not), Point::new(100, 100)));
    let before = d.component(id).unwrap().ports()[1];
    d.add_wire(Point::new(0, 100), before);
    let mut changed = d.component(id).unwrap().clone();
    changed.facing = Facing::South;
    d.replace_component(changed);
    assert!(d.wires.iter().any(|w| w.contains(Point::new(100, 80))));
    assert!(d.wires.iter().all(|w| w.a.x == w.b.x || w.a.y == w.b.y));
}

#[test]
fn disabling_auto_wire_prevents_all_automatic_wire_transformations() {
    // 1. Overlapping component ports separated without creating bridge wires.
    let mut wired = Circuit::default();
    let _fixed = wired.add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    let moving = wired.add_component(Component::new(Kind::Probe, Point::new(100, 100)));
    wired.move_selection_options(&BTreeSet::from([moving]), Point::new(40, 20), true, |_| {});
    assert!(!wired.wires.is_empty());

    let mut detached = Circuit::default();
    let _fixed = detached.add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    let moving = detached.add_component(Component::new(Kind::Probe, Point::new(100, 100)));
    detached.move_selection_options(&BTreeSet::from([moving]), Point::new(40, 20), false, |_| {});
    assert!(detached.wires.is_empty());
    assert_eq!(
        detached.component(moving).unwrap().position,
        Point::new(140, 120)
    );

    // 2. Port touching a wire interior or endpoint leaves the wire untouched when moved.
    let mut port_on_wire = Circuit::default();
    let pin = port_on_wire.add_component(Component::new(Kind::Pin, Point::new(50, 100)));
    let w_id = port_on_wire
        .add_wire(Point::new(0, 100), Point::new(100, 100))
        .unwrap();
    port_on_wire.move_selection_options(&BTreeSet::from([pin]), Point::new(0, 40), false, |_| {});
    assert_eq!(port_on_wire.wires.len(), 1);
    assert_eq!(port_on_wire.wires[0].id, w_id);
    assert_eq!(
        (port_on_wire.wires[0].a, port_on_wire.wires[0].b),
        (Point::new(0, 100), Point::new(100, 100))
    );

    // 3. Moving a selected wire touching a fixed pin or unselected branch translates only the
    //    selected wire without bridging or stretching unselected wires.
    let mut wire_move = Circuit::default();
    wire_move.add_component(Component::new(Kind::Pin, Point::ZERO));
    let moving_wire = wire_move.add_wire(Point::ZERO, Point::new(100, 0)).unwrap();
    let branch_wire = wire_move
        .add_wire(Point::new(50, 0), Point::new(50, 100))
        .unwrap();
    wire_move.move_selection_options(
        &BTreeSet::from([moving_wire]),
        Point::new(20, 30),
        false,
        |_| {},
    );
    assert_eq!(wire_move.wires.len(), 2);
    assert!(
        wire_move.wires.iter().any(|w| w.id == moving_wire
            && w.a == Point::new(20, 30)
            && w.b == Point::new(120, 30))
    );
    assert!(
        wire_move
            .wires
            .iter()
            .any(|w| w.id == branch_wire && w.a == Point::new(50, 0) && w.b == Point::new(50, 100))
    );

    // 4. Rotating or editing a component leaves attached wires untouched when auto_wire is off.
    let mut rotated = Circuit::default();
    let gate = rotated.add_component(Component::new(Kind::Gate(Gate::Not), Point::new(100, 100)));
    let input = rotated.component(gate).unwrap().ports()[1];
    rotated.add_wire(Point::new(0, 100), input);
    let mut changed = rotated.component(gate).unwrap().clone();
    changed.facing = Facing::South;
    rotated.replace_component_options(changed, false, |_| {});
    assert_eq!(rotated.wires.len(), 1);
    assert_eq!(
        (rotated.wires[0].a, rotated.wires[0].b),
        (Point::new(0, 100), input)
    );
}
