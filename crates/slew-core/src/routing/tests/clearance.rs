use super::*;
use crate::InterfacePort;

fn package(c: &mut Circuit, facing: Facing) -> Id {
    let mut part = Component::new(Kind::Subcircuit(2), Point::ZERO);
    part.facing = facing;
    part.interface.min = Point::new(-80, -40);
    part.interface.max = Point::new(0, 40);
    part.interface.ports = [-20, 20]
        .map(|y| InterfacePort {
            offset: Point::new(0, y),
            bits: 1,
            ..Default::default()
        })
        .into();
    c.add_component(part)
}

#[test]
fn same_face_ports_leave_one_clear_grid_step_on_every_side() {
    for facing in Facing::ALL {
        let mut c = Circuit::default();
        let id = package(&mut c, facing);
        let [a, b] = [-20, 20].map(|y| facing.transform(Point::new(0, y)));
        let out = facing.transform(Point::new(GRID, 0));
        let plan = route(&c, &[(id, 0), (id, 1)], RouteStyle::Wire, None).unwrap();
        assert_eq!(plan.wires, [(a, a + out), (a + out, b + out), (b + out, b)]);
        apply(&mut c, plan);
        assert!(c.layout_diagnostics().boundary_hugging_wires.is_empty());
        c.wires.clear();
        let wire = c.add_wire(b, a).unwrap();
        let layout = c.layout_diagnostics();
        assert!(layout.wire_body_collisions.is_empty());
        assert_eq!(
            layout.boundary_hugging_wires,
            [BoundaryHuggingWire {
                component_id: id,
                wire_id: wire,
                from: [b.x, b.y],
                to: [a.x, a.y],
            }]
        );
    }
}

#[test]
fn passing_wire_and_pin_exits_stay_clear_after_simplification() {
    let mut c = Circuit::default();
    let part = package(&mut c, Facing::East);
    let ports = [
        pin(&mut c, -150, -40, Facing::East),
        pin(&mut c, 80, -40, Facing::West),
    ];
    let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
    assert!(plan.wires.iter().any(|(a, b)| a.y == -50 && b.y == -50));
    apply(&mut c, plan);
    assert!(c.layout_diagnostics().boundary_hugging_wires.is_empty());

    c.wires.clear();
    let guide = RouteGuide {
        corner: RouteCorner::Hv,
        ..Default::default()
    };
    let plan = route_with_guide(&c, &ports, RouteStyle::Wire, None, Some(&guide)).unwrap();
    apply(&mut c, plan);
    // An explicit HV can enter a pin sideways, but still clears the package.
    assert!(
        c.layout_diagnostics()
            .boundary_hugging_wires
            .iter()
            .all(|w| w.component_id != part)
    );

    let mut c = Circuit::default();
    let source = pin(&mut c, 0, 0, Facing::East);
    let other = pin(&mut c, -100, 100, Facing::East);
    for ports in [[source, other], [other, source]] {
        let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
        assert!(
            plan.wires
                .iter()
                .any(|&(a, b)| Wire { id: 0, a, b }.contains(Point::new(10, 0)))
        );
    }
}

#[test]
fn direct_auto_prefers_clear_vertical_exit_and_point_contacts_are_free() {
    let mut c = Circuit::default();
    let id = package(&mut c, Facing::South);
    let ports = [(id, 0), pin(&mut c, 120, 80, Facing::West)];
    let guide = RouteGuide {
        mode: RouteMode::Direct,
        ..Default::default()
    };
    let plan = route_with_guide(&c, &ports, RouteStyle::Wire, None, Some(&guide)).unwrap();
    assert_eq!(plan.wires[0], (Point::new(20, 0), Point::new(20, 80)));
    apply(&mut c, plan);
    assert!(c.layout_diagnostics().boundary_hugging_wires.is_empty());
    let p = Point::new;
    let body = Rect::new(p(0, 0), p(20, 20));
    for (a, b) in [
        (p(-10, 0), p(0, 0)),
        (p(0, 10), p(-10, 10)),
        (p(0, 10), p(0, 10)),
        (p(0, 10), p(20, 0)),
    ] {
        assert!(!crate::routing::clearance::hugs_body(a, b, body));
    }
    assert!(!crate::routing::clearance::hugs_body(
        p(0, 0),
        p(10, 0),
        Rect::new(p(0, 0), p(20, 0))
    ));
}

#[test]
fn a_dense_sheet_can_retry_without_losing_outline_diagnostics() {
    let mut c = Circuit::default();
    let net = request(vec![
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 0, 100, Facing::East),
    ]);
    // Leave room for two segments. Both normal exits would need three.
    for i in 0..crate::MAX_CIRCUIT_ITEMS - 4 {
        let y = i as i32 * GRID;
        c.add_wire(Point::new(1000, y), Point::new(1020, y))
            .unwrap();
    }
    let config = BatchConfig {
        congestion_passes: 2,
        ..Default::default()
    };
    let mut batch = route_batch(&c, &[net], &config).unwrap();
    let net = batch.nets.pop().unwrap();
    assert_eq!(net.pass, 1);
    apply(&mut c, net.route);
    assert!(c.components.len() + c.wires.len() <= crate::MAX_CIRCUIT_ITEMS);
    let layout = c.layout_diagnostics();
    assert!(layout.wire_body_collisions.is_empty());
    assert_eq!(layout.boundary_hugging_wires.len(), 2);
}

#[test]
fn trapped_port_can_use_a_reported_outline_without_crossing_a_keepout() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 100, 100, Facing::West),
    ];
    let blocked = Point::new(10, 0);
    let constraints = RouteConstraints {
        keepouts: vec![Keepout {
            min: blocked,
            max: blocked,
            label: false,
        }],
        ..Default::default()
    };
    let plan = route_fixed(&c, &ports, None, &constraints).unwrap();
    apply(&mut c, plan);
    let layout = c.layout_diagnostics();
    assert!(layout.wire_body_collisions.is_empty());
    assert!(
        layout
            .boundary_hugging_wires
            .iter()
            .any(|w| w.component_id == ports[0].0)
    );
    assert!(!c.wires.iter().any(|w| w.contains(blocked)));
}
