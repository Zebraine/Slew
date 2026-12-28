use super::*;
use RouteCorner::{Auto, Hv, Vh};
use RouteWaypoint::{Point as At, X, Y};

fn pair(c: &mut Circuit, x: i32, y: i32) -> [(Id, usize); 2] {
    [pin(c, 0, 0, Facing::East), pin(c, x, y, Facing::West)]
}

fn direct(waypoints: Vec<RouteWaypoint>, corner: RouteCorner) -> RouteGuide {
    RouteGuide {
        waypoints,
        trunk: None,
        mode: RouteMode::Direct,
        corner,
    }
}

fn plan(c: &Circuit, ports: &[(Id, usize)], guide: &RouteGuide) -> Result<Route, RouteError> {
    route_with_guide(c, ports, RouteStyle::Wire, None, Some(guide))
}

#[test]
fn corridors_resolve_against_the_next_anchor_and_deduplicate() {
    let mut c = Circuit::default();
    let ports = pair(&mut c, 200, 100);
    let p = Point::new;
    for (waypoints, expected) in [
        (vec![X(70)], vec![p(70, 0), p(70, 100)]),
        (vec![Y(30)], vec![p(0, 30), p(200, 30)]),
        (vec![X(70), Y(30)], vec![p(70, 0), p(70, 30), p(200, 30)]),
        (vec![Y(30), X(70)], vec![p(0, 30), p(70, 30), p(70, 100)]),
        (
            vec![X(70), At(p(120, 30)), Y(60)],
            vec![p(70, 0), p(70, 30), p(120, 30), p(120, 60), p(200, 60)],
        ),
        (
            vec![Y(30), At(p(120, 60)), X(160)],
            vec![p(0, 30), p(120, 30), p(120, 60), p(160, 60), p(160, 100)],
        ),
        (
            vec![X(0), At(p(0, 100)), At(p(0, 100)), Y(100)],
            vec![p(0, 100)],
        ),
    ] {
        let route = plan(&c, &ports, &direct(waypoints, Auto)).unwrap();
        let mut points = vec![Point::ZERO];
        points.extend(expected);
        points.push(p(200, 100));
        assert_eq!(
            route.wires,
            points.windows(2).map(|e| (e[0], e[1])).collect::<Vec<_>>()
        );
    }
}

#[test]
fn rejects_invalid_guides_even_on_existing_nets_and_checks_widths_first() {
    let mut c = Circuit::default();
    let ports = pair(&mut c, 200, 0);
    c.add_wire(Point::ZERO, Point::new(200, 0));
    for (waypoints, index) in [
        (vec![X(10), X(20)], 1),
        (vec![Y(10), Y(20)], 1),
        (vec![At(Point::new(21, 0))], 0),
        (vec![Y(10), X(-1_000_010)], 1),
        (vec![X(10), Y(i32::MIN)], 1),
        (vec![At(Point::new(0, 1_000_010))], 0),
        (vec![X(1)], 0),
        (vec![Y(-1)], 0),
        (vec![At(Point::ZERO); 33], 32),
    ] {
        assert!(matches!(plan(&c, &ports, &direct(waypoints, Hv)),
            Err(RouteError::InvalidGuide { waypoint: Some(i), .. }) if i == index));
    }
    let guide = direct(vec![Y(40)], Auto);
    assert!(matches!(
        route_with_guide(&c, &ports, RouteStyle::Tunnel, None, Some(&guide)),
        Err(RouteError::InvalidGuide { .. })
    ));
    let extra = pin(&mut c, 100, 100, Facing::North);
    for g in [
        guide,
        direct(vec![], Auto),
        RouteGuide {
            corner: Hv,
            ..Default::default()
        },
    ] {
        assert!(matches!(
            plan(&c, &[ports[0], ports[1], extra], &g),
            Err(RouteError::InvalidGuide { .. })
        ));
    }
    c.components[0].bits = 8;
    assert_eq!(
        plan(&c, &ports, &direct(vec![Y(21)], Hv)),
        Err(RouteError::WidthMismatch(vec![Some(8), Some(1)]))
    );
}

#[test]
fn explicit_path_on_connected_ports_reaches_each_leg_and_repeats_as_noop() {
    let mut c = Circuit::default();
    let ports = pair(&mut c, 200, 0);
    let p = Point::new;
    c.add_wire(p(0, 0), p(200, 0));
    assert_eq!(
        plan(&c, &ports, &direct(vec![], Hv)).unwrap(),
        Route::default()
    );
    let guide = RouteGuide {
        waypoints: vec![Y(70)],
        ..Default::default()
    };
    let route = plan(&c, &ports, &guide).unwrap();
    assert_eq!(
        route.wires,
        [
            (p(0, 0), p(0, 70)),
            (p(0, 70), p(200, 70)),
            (p(200, 70), p(200, 0))
        ]
    );
    apply(&mut c, route);
    assert_eq!(plan(&c, &ports, &guide).unwrap(), Route::default());
    assert_eq!(c.connectivity().net_count, 1);
}

#[test]
fn guided_legs_keep_requested_dogleg_and_straight_stops_while_avoiding_rom() {
    let mut c = Circuit::default();
    let ports = pair(&mut c, 360, 0);
    let p = Point::new;
    let rom = Component::new(Kind::Rom, p(270, 0));
    let body = Rect::body(&rom);
    c.add_component(rom);
    let stops = [
        p(0, 0),
        p(20, 0),
        p(40, 0),
        p(40, 60),
        p(100, 60),
        p(100, 0),
    ];
    let guide = RouteGuide {
        waypoints: stops[1..].iter().copied().map(At).collect(),
        ..Default::default()
    };
    let route = plan(&c, &ports, &guide).unwrap();
    for (i, edge) in stops.windows(2).enumerate() {
        assert_eq!(route.wires[i], (edge[0], edge[1]));
    }
    assert_eq!(route.wires.last().unwrap().1, p(360, 0));
    for &(a, b) in &route.wires {
        let edge = Rect::new(a, b);
        assert!(
            edge.max.x <= body.min.x
                || edge.min.x >= body.max.x
                || edge.max.y <= body.min.y
                || edge.min.y >= body.max.y
        );
    }
    assert!(
        matches!(plan(&c, &ports, &direct(vec![], Auto)), Err(RouteError::BlockedAt { point, .. }) if body.contains(point))
    );
    apply(&mut c, route);
    let nets = c.connectivity();
    assert_eq!(nets.terminals[0].net, nets.terminals[1].net);
}

#[test]
fn corners_choose_the_exit_axis_and_only_direct_auto_tries_the_other_elbow() {
    let mut c = Circuit::default();
    let ports = pair(&mut c, 200, 100);
    let p = Point::new;
    for (corner, elbow) in [(Hv, p(200, 0)), (Vh, p(0, 100)), (Auto, p(200, 0))] {
        let mut guide = direct(vec![], corner);
        let expected = [(p(0, 0), elbow), (elbow, p(200, 100))];
        assert_eq!(plan(&c, &ports, &guide).unwrap().wires, expected);
        if corner != Auto {
            guide.mode = RouteMode::Guided;
            assert_eq!(plan(&c, &ports, &guide).unwrap().wires, expected);
        }
    }
    c.add_wire(p(200, -30), p(200, 30));
    assert_eq!(
        plan(&c, &ports, &direct(vec![], Hv)),
        Err(RouteError::BlockedAt {
            point: p(200, 0),
            waypoint: None
        })
    );
    assert_eq!(
        plan(&c, &ports, &direct(vec![], Auto)).unwrap().wires[0].1,
        p(0, 100)
    );
    c.add_wire(p(-30, 100), p(30, 100));
    assert!(matches!(
        plan(&c, &ports, &direct(vec![], Auto)),
        Err(RouteError::BlockedAt { .. })
    ));
    assert!(plan(&c, &ports, &RouteGuide::default()).is_ok());
}

#[test]
fn foreign_contacts_block_stops_and_segments_but_allow_straight_crossings() {
    let p = Point::new;
    for at in [p(40, 0), p(45, 0)] {
        for end in [p(100, 0), p(at.x, -20)] {
            let mut c = Circuit::default();
            let ports = pair(&mut c, 200, 0);
            c.add_wire(at, end);
            assert_eq!(
                plan(&c, &ports, &direct(vec![], Hv)),
                Err(RouteError::BlockedAt {
                    point: at,
                    waypoint: None
                })
            );
        }
    }
    let mut c = Circuit::default();
    let ports = pair(&mut c, 400, 0);
    c.add_wire(p(50, -20), p(50, 20));
    let route = plan(&c, &ports, &direct(vec![], Auto)).unwrap();
    apply(&mut c, route);
    assert_eq!(c.connectivity().net_count, 2);
    pin(&mut c, 100, 80, Facing::East);
    c.add_component(Component::new(Kind::Rom, p(300, 100)));
    for point in [p(50, 0), p(100, 80), p(240, 100)] {
        for mode in [RouteMode::Guided, RouteMode::Direct] {
            let guide = RouteGuide {
                waypoints: vec![At(p(20, 0)), At(point)],
                trunk: None,
                mode,
                corner: Auto,
            };
            assert_eq!(
                plan(&c, &ports, &guide),
                Err(RouteError::BlockedAt {
                    point,
                    waypoint: Some(1)
                })
            );
        }
    }
}

#[test]
fn batch_pins_long_guides_before_short_automatic_nets_and_keeps_request_order() {
    let mut c = Circuit::default();
    let ports = pair(&mut c, 400, 0);
    let tap = Point::new(200, 0);
    let auto = request(vec![
        pin(&mut c, 200, -40, Facing::South),
        pin(&mut c, 200, 40, Facing::North),
    ]);
    let mut guided = request(ports.to_vec());
    guided.guide = Some(direct(vec![At(tap)], Auto));
    let jobs = [auto, guided];
    let run = |passes| {
        route_batch(
            &c,
            &jobs,
            &BatchConfig {
                congestion_passes: passes,
                max_wire_span: Some(100),
                tunnel_policy: TunnelMode::Auto,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let first = run(1);
    let best = run(6);
    assert_eq!(first.nets[1].route, best.nets[1].route);
    assert_eq!(
        best.nets[1].route.wires,
        [(Point::ZERO, tap), (tap, Point::new(400, 0))]
    );
    assert_eq!(best.nets[0].span, 80);
    assert!(!best.nets[0].route.wires.is_empty());
    assert!(
        best.nets[0]
            .route
            .wires
            .iter()
            .all(|&(a, b)| !Rect::new(a, b).contains(tap))
    );
    for net in best.nets {
        apply(&mut c, net.route);
    }
    assert_eq!(c.connectivity().net_count, 2);
}
