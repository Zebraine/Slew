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
    for quality in [RouteQuality::Legacy, RouteQuality::Tidy] {
        let mut c = c.clone();
        let mut batch = route_batch(
            &c,
            std::slice::from_ref(&net),
            &BatchConfig {
                quality,
                ..config.clone()
            },
        )
        .unwrap();
        let net = batch.nets.pop().unwrap();
        assert_eq!(net.pass, 1);
        apply(&mut c, net.route);
        assert!(c.components.len() + c.wires.len() <= crate::MAX_CIRCUIT_ITEMS);
        let layout = c.layout_diagnostics();
        assert!(layout.wire_body_collisions.is_empty());
        assert_eq!(layout.boundary_hugging_wires.len(), 2);
    }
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
            label: None,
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

#[test]
fn reserve_dense_register_and_mux_exits_before_crossing_their_input_banks() {
    for (kind, ports) in [
        (Kind::Register, &[(1, 0), (3, 60), (4, -60)][..]),
        (
            Kind::Plexer(crate::Plexer::Multiplexer),
            &[(2, -60), (3, 60)][..],
        ),
    ] {
        let mut c = Circuit::default();
        let mut part = Component::new(kind, Point::ZERO);
        part.bits = 1;
        let id = c.add_component(part);
        let mut jobs = vec![request(vec![
            pin(&mut c, -40, -120, Facing::South),
            pin(&mut c, -40, 120, Facing::North),
        ])];
        for &(i, y) in ports {
            jobs.push(request(vec![pin(&mut c, -200, y, Facing::East), (id, i)]));
        }
        let config = BatchConfig {
            congestion_passes: 1,
            ..Default::default()
        };
        let plan = route_batch(&c, &jobs, &config).unwrap();
        for &(a, b) in &plan.nets[0].route.wires {
            assert!(!Rect::new(a, b).touches(Rect::new(Point::new(-50, -10), Point::new(-40, 10))));
        }
        for net in plan.nets {
            apply(&mut c, net.route);
        }
        let d = c.layout_diagnostics();
        assert!(d.boundary_hugging_wires.is_empty());
        assert!(d.wire_body_collisions.is_empty());
        assert!(d.dangling_wire_ends.is_empty());
    }
}

#[test]
fn optimized_retry_routes_the_only_exit_before_a_flexible_neighbor() {
    let mut c = Circuit::default();
    let vertical = request(vec![
        pin(&mut c, 10, -70, Facing::South),
        pin(&mut c, 10, 70, Facing::North),
    ]);
    let mut corner = request(vec![
        pin(&mut c, 200, 200, Facing::West),
        pin(&mut c, 0, 0, Facing::East),
    ]);
    // The second net must turn immediately at (10, 0).
    corner.constraints.keepouts = [(0, -10), (0, 10), (20, 0)]
        .map(|(x, y)| Keepout {
            min: Point::new(x, y),
            max: Point::new(x, y),
            label: None,
        })
        .into();
    let jobs = [vertical, corner];
    let config = BatchConfig {
        congestion_passes: 1,
        ..Default::default()
    };
    let Err(RouteError::InNet {
        index, attempts, ..
    }) = route_batch(&c, &jobs, &config)
    else {
        panic!("request order should block the bend");
    };
    assert_eq!(index, 1);
    assert_eq!(attempts.pops, 6);
    assert_eq!(attempts.neighbors, BTreeSet::from([0]));
    assert!(attempts.blockers.iter().any(|b| b.reason == "turn_on_wire"));
    let plan = route_batch_ordered(&c, &jobs, &config, false).unwrap();
    assert_eq!(plan.nets[1].recovery_strategy, Some("promote_blocked_net"));
    assert!(plan.nets[1].recovered);
    assert_eq!(plan.nets[1].trial_index, 0);
    for net in plan.nets {
        apply(&mut c, net.route);
    }
    assert_eq!(c.connectivity().net_count, 2);
    assert!(c.layout_diagnostics().dangling_wire_ends.is_empty());
}

#[test]
fn low_crossing_budget_retries_at_balanced_cost_without_tunnels() {
    let mut c = Circuit::default();
    let net = request(vec![
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 3000, 3000, Facing::West),
    ]);
    for x in (50..3000).step_by(30) {
        c.add_wire(Point::new(x, -500), Point::new(x, 3500));
    }
    let config = BatchConfig {
        preset: RoutePreset::LowCrossing,
        congestion_passes: 1,
        ..Default::default()
    };
    let result = route_batch(&c, &[net], &config).unwrap();
    let route = &result.nets[0];
    assert!(
        route
            .attempts
            .samples
            .iter()
            .any(|s| s.rejection == Some("budget_exhausted"))
    );
    assert!(route.recovered);
    assert_eq!(route.recovery_strategy, Some("balanced_crossing_cost"));
    assert_eq!(route.crossing_cost, 8);
    assert!(route.route.tunnels.is_empty());
    assert!(route.attempts.pops <= 80000);
}
