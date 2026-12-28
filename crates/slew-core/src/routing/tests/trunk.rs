use super::*;
use RouteCorner::{Auto, Hv, Vh};
use RouteMode::{Direct, Guided};
use RouteTrunk::{Polyline, X, Y};

fn guide(trunk: RouteTrunk, mode: RouteMode) -> RouteGuide {
    RouteGuide {
        trunk: Some(trunk),
        mode,
        ..Default::default()
    }
}

fn plan(c: &Circuit, ports: &[(Id, usize)], guide: &RouteGuide) -> Result<Route, RouteError> {
    route_with_guide(c, ports, RouteStyle::WireOrTunnel, None, Some(guide))
}

fn bus(c: &mut Circuit, vertical: bool) -> Vec<(Id, usize)> {
    [(0, 0), (200, 80), (0, 160), (200, 240)]
        .map(|(x, y)| {
            if vertical {
                pin(c, x, y, if x == 0 { Facing::East } else { Facing::West })
            } else {
                pin(c, y, x, if x == 0 { Facing::South } else { Facing::North })
            }
        })
        .to_vec()
}

fn assert_attached(c: &Circuit, count: usize) {
    let nets = c.connectivity();
    let net = nets.terminals[0].net;
    assert!(nets.terminals[..count].iter().all(|t| t.net == net));
    assert!(nets.terminals[count..].iter().all(|t| t.net != net));
    assert!(nets.wire_nets.iter().all(|&n| n == net));
}

#[test]
fn corridors_span_exactly_four_perpendicular_taps_on_either_axis() {
    for mode in [Direct, Guided] {
        for vertical in [true, false] {
            let mut c = Circuit::default();
            let ports = bus(&mut c, vertical);
            let p = |x, y| {
                if vertical {
                    Point::new(x, y)
                } else {
                    Point::new(y, x)
                }
            };
            let trunk = if vertical { X(100) } else { Y(100) };
            let route = plan(&c, &ports, &guide(trunk, mode)).unwrap();
            assert!(route.tunnels.is_empty());
            assert_eq!(
                route.wires,
                [
                    (p(100, 0), p(100, 240)),
                    (p(0, 0), p(100, 0)),
                    (p(200, 80), p(100, 80)),
                    (p(0, 160), p(100, 160)),
                    (p(200, 240), p(100, 240)),
                ]
            );
            apply(&mut c, route);
            assert_attached(&c, 4);
            assert_eq!(c.metrics().junctions, 2);
        }
    }
}

#[test]
fn single_junction_and_already_connected_locations_never_float() {
    let mut c = Circuit::default();
    let a = pin(&mut c, 0, 0, Facing::East);
    let b = pin(&mut c, 200, 0, Facing::West);
    let p = Point::new;
    let g = guide(X(100), Direct);
    assert_eq!(plan(&c, &[a, a], &g).unwrap(), Route::default());
    let route = plan(&c, &[a, b, a], &g).unwrap();
    assert_eq!(route.wires, [(p(0, 0), p(100, 0)), (p(200, 0), p(100, 0))]);
    apply(&mut c, route);
    let g = guide(Y(60), Guided);
    let route = plan(&c, &[a, b], &g).unwrap();
    assert_eq!(route.wires.len(), 3);
    apply(&mut c, route);
    assert_attached(&c, 2);
    assert_eq!(plan(&c, &[b, a], &g).unwrap(), Route::default());
}

#[test]
fn polyline_retains_straight_stops_bends_and_user_supplied_ends() {
    let p = Point::new;
    let points = [p(80, -40), p(80, 40), p(80, 120), p(120, 120), p(120, 280)];
    for mode in [Direct, Guided] {
        let mut c = Circuit::default();
        let ports = bus(&mut c, true);
        let mut stops = points.to_vec();
        stops.insert(1, points[0]);
        let route = plan(&c, &ports, &guide(Polyline(stops), mode)).unwrap();
        assert_eq!(
            route.wires,
            [
                (points[0], points[1]),
                (points[1], points[2]),
                (points[2], points[3]),
                (points[3], points[4]),
                (p(0, 0), p(80, 0)),
                (p(200, 80), p(80, 80)),
                (p(0, 160), p(80, 160)),
                (p(80, 160), p(80, 120)),
                (p(200, 240), p(120, 240)),
            ]
        );
        apply(&mut c, route);
        assert_attached(&c, 4);
    }
}

#[test]
fn direct_polyline_and_diagonal_taps_honor_corner_and_auto_fallback() {
    let p = Point::new;
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 300, 200, Facing::West),
    ];
    let mut g = guide(Polyline(vec![p(80, 40), p(180, 120)]), Direct);
    for (corner, elbow, tap) in [
        (Auto, p(180, 40), p(80, 0)),
        (Hv, p(180, 40), p(80, 0)),
        (Vh, p(80, 120), p(0, 40)),
    ] {
        g.corner = corner;
        let route = plan(&c, &ports, &g).unwrap();
        assert_eq!(route.wires[0], (p(80, 40), elbow));
        assert_eq!(route.wires[2], (p(0, 0), tap));
        let mut routed = c.clone();
        apply(&mut routed, route);
        assert_attached(&routed, 2);
    }
    c.add_wire(p(180, 10), p(180, 60));
    g.corner = Hv;
    assert!(
        matches!(plan(&c, &ports, &g), Err(RouteError::BlockedAt {blocker,waypoint:Some(1)}) if blocker.point==p(180, 40))
    );
    g.corner = Auto;
    assert_eq!(plan(&c, &ports, &g).unwrap().wires[0].1, p(80, 120));
}

#[test]
fn blocked_taps_shift_the_outer_junction_and_spine_detours_stay_local() {
    let p = Point::new;
    for obstacle in [p(50, 0), p(100, 0), p(100, 10), p(100, 120)] {
        let mut c = Circuit::default();
        let ports = bus(&mut c, true);
        pin(&mut c, obstacle.x, obstacle.y, Facing::West);
        assert!(
            matches!(plan(&c, &ports, &guide(X(100), Direct)), Err(RouteError::BlockedAt {blocker,waypoint:None}) if blocker.point==obstacle)
        );
        assert!(c.wires.is_empty());
        let route = plan(&c, &ports, &guide(X(100), Guided)).unwrap();
        assert!(route.tunnels.is_empty());
        if obstacle.y == 120 {
            assert!(route.wires.contains(&(p(100, 0), p(100, 80))));
            assert!(route.wires.contains(&(p(100, 160), p(100, 240))));
        } else if obstacle.y == 0 {
            let (first, last) = route.wires[0];
            assert_eq!(first.x, 100);
            assert_eq!(last, p(100, 240));
            assert!(first.y > 0);
            assert!(route.wires[1..].iter().any(|&(_, to)| to == first));
        }
        apply(&mut c, route);
        assert_attached(&c, 4);
        for w in &c.wires {
            for end in [w.a, w.b] {
                assert!(
                    c.components[..4].iter().any(|t| t.position == end)
                        || c.wires
                            .iter()
                            .any(|other| other.id != w.id && other.contains(end)),
                    "unattached end {end:?} on {:?}",
                    c.wires
                );
            }
        }
    }
}

#[test]
fn guided_taps_can_start_on_existing_wires_and_join_a_polyline_interior() {
    let mut c = Circuit::default();
    let ports = bus(&mut c, true);
    let p = Point::new;
    pin(&mut c, 50, 0, Facing::West);
    c.add_wire(p(0, 0), p(0, 60));
    let trunk = Polyline(vec![p(100, -40), p(100, 280)]);
    assert!(
        matches!(plan(&c, &ports, &guide(trunk.clone(), Direct)), Err(RouteError::BlockedAt {blocker,waypoint:None}) if blocker.point==p(50, 0))
    );
    let route = plan(&c, &ports, &guide(trunk, Guided)).unwrap();
    let (a, b) = route.wires[1];
    assert_eq!((a.x, b.x), (0, 100));
    assert_eq!(a.y, b.y);
    assert!((20..=60).contains(&a.y));
    apply(&mut c, route);
    assert_attached(&c, 4);
}

#[test]
fn foreign_wire_interiors_allow_only_straight_crossings() {
    let p = Point::new;
    let mut c = Circuit::default();
    let ports = bus(&mut c, true);
    let g = guide(X(100), Direct);
    c.add_wire(p(80, 40), p(120, 40));
    let mut crossing = c.clone();
    apply(&mut crossing, plan(&c, &ports, &g).unwrap());
    assert_eq!(crossing.connectivity().net_count, 2);
    assert_eq!(crossing.metrics().wire_crossings, 1);
    for (a, b) in [
        (p(100, 110), p(100, 150)),
        (p(100, 115), p(120, 115)),
        (p(100, 150), p(130, 150)),
    ] {
        let mut blocked = c.clone();
        blocked.add_wire(a, b);
        assert!(
            matches!(plan(&blocked, &ports, &g), Err(RouteError::BlockedAt {blocker,waypoint:None}) if blocker.point==a)
        );
    }
}

#[test]
fn trunk_validation_checks_widths_first_then_shape_grid_and_style() {
    let mut c = Circuit::default();
    let ports = bus(&mut c, true);
    let p = Point::new;
    for (trunk, index) in [
        (X(1), None),
        (Y(-1_000_010), None),
        (X(i32::MIN), None),
        (Polyline(vec![]), None),
        (Polyline(vec![p(0, 0)]), None),
        (Polyline(vec![p(0, 0); 33]), Some(32)),
        (Polyline(vec![p(0, 0); 2]), None),
        (Polyline(vec![p(10, 10), p(20, -21)]), Some(1)),
        (Polyline(vec![p(1_000_010, 0), p(10, 10)]), Some(0)),
    ] {
        assert!(
            matches!(plan(&c,&ports,&guide(trunk, Guided)), Err(RouteError::InvalidGuide { waypoint,.. }) if waypoint == index)
        );
    }
    let mut g = guide(X(100), Guided);
    for (style, name) in [
        (RouteStyle::Tunnel, None),
        (RouteStyle::WireOrTunnel, Some("net")),
    ] {
        assert!(matches!(
            route_with_guide(&c, &ports, style, name, Some(&g)),
            Err(RouteError::InvalidGuide { .. })
        ));
    }
    g.waypoints.push(RouteWaypoint::Y(40));
    assert!(matches!(
        plan(&c, &ports, &g),
        Err(RouteError::InvalidGuide { .. })
    ));
    c.components[2].bits = 8;
    assert_eq!(
        plan(&c, &ports, &g),
        Err(RouteError::WidthMismatch(vec![
            Some(1),
            Some(1),
            Some(8),
            Some(1)
        ]))
    );
}

#[test]
fn batch_pins_a_long_trunk_before_short_automatic_wires() {
    let mut c = Circuit::default();
    let mut fixed = request(bus(&mut c, true));
    fixed.guide = Some(guide(X(100), Direct));
    let auto = request(vec![
        pin(&mut c, 100, -40, Facing::South),
        pin(&mut c, 140, 0, Facing::West),
    ]);
    let jobs = [auto, fixed];
    let run = |passes| {
        route_batch_ordered(
            &c,
            &jobs,
            &BatchConfig {
                congestion_passes: passes,
                max_wire_span: Some(100),
                tunnel_policy: TunnelMode::Auto,
                ..Default::default()
            },
            false,
        )
        .unwrap()
    };
    let first = run(1);
    let best = run(6);
    assert_eq!(first.nets[1].route, best.nets[1].route);
    assert_eq!(best.nets[1].route.wires.len(), 5);
    assert_eq!(best.nets[0].span, 80);
    assert!(!best.nets[0].route.wires.is_empty());
    assert!(
        best.nets
            .iter()
            .all(|n| n.route.tunnels.is_empty() && n.crossings == best.total_crossings)
    );
    for net in best.nets {
        apply(&mut c, net.route);
    }
    assert_eq!(c.metrics().wire_crossings, best.total_crossings);
    assert_eq!(c.connectivity().net_count, 2);
}

#[test]
fn exact_attachments_distinguish_crossings_contacts_and_shared_taps() {
    let p = Point::new;
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 200, 80, Facing::West),
        pin(&mut c, 300, 160, Facing::West),
    ];
    let mut fixed = RouteConstraints {
        fixed_root: true,
        taps: vec![(ports[1], p(100, 140)), (ports[2], p(100, 110))],
        ..Default::default()
    };
    let g = guide(X(100), Direct);
    let crossing = route_fixed(&c, &ports, Some(&g), &fixed).unwrap();
    let mut routed = c.clone();
    apply(&mut routed, crossing);
    assert_attached(&routed, 3);
    let at = p(200, 110);
    assert_eq!(routed.wires.iter().filter(|w| w.contains(at)).count(), 2);
    assert!(!routed.junctions().contains(&at));

    // A requested terminal makes that same crossing a real electrical contact.
    let mut joined = c.clone();
    let contact = pin(&mut joined, 200, 110, Facing::West);
    let all = [ports[0], ports[1], ports[2], contact];
    assert!(matches!(
        route_fixed(&joined, &all, Some(&g), &fixed),
        Err(RouteError::AtTap { .. })
    ));

    // It is fine for branches leading to the same stop to share segments.
    fixed.taps[1].1 = p(100, 140);
    let shared = route_fixed(&c, &ports, Some(&g), &fixed).unwrap();
    apply(&mut c, shared);
    assert_attached(&c, 3);
    assert!(c.junctions().contains(&p(200, 140)));
}

#[test]
fn an_automatic_spine_rejects_an_existing_bypass_between_pinned_branches() {
    let p = Point::new;
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 100, 0, Facing::East),
        pin(&mut c, 240, 80, Facing::West),
        pin(&mut c, 240, 160, Facing::West),
    ];
    let constraints = RouteConstraints {
        fixed_root: true,
        taps: vec![(ports[1], p(100, 80)), (ports[2], p(100, 160))],
        ..Default::default()
    };
    assert!(route_fixed(&c, &ports, None, &constraints).is_ok());
    c.add_wire(p(180, 80), p(180, 160));
    // Make the existing link part of the requested source net.
    c.add_wire(p(180, 80), p(240, 80));
    // Even if two terminals already share a net, each pin has its own constraint.
    c.add_wire(p(180, 160), p(240, 160));
    assert!(matches!(
        route_fixed(&c, &ports, None, &constraints),
        Err(RouteError::AtTap { .. })
    ));
}

#[test]
fn w3_bounded_taps_recheck_the_same_spine_and_respect_direct() {
    let p = Point::new;
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 240, 80, Facing::West),
        pin(&mut c, 240, 160, Facing::West),
    ];
    let mut fixed = RouteConstraints {
        taps: vec![(ports[1], p(100, 140)), (ports[2], p(100, 100))],
        ..Default::default()
    };
    let mut g = guide(Polyline(vec![p(100, 0), p(100, 200)]), Guided);
    assert!(matches!(
        route_fixed(&c, &ports, Some(&g), &fixed),
        Err(RouteError::AtTap { .. })
    ));
    fixed.tap_search = TapSearch::Bounded;
    let route = route_fixed(&c, &ports, Some(&g), &fixed).unwrap();
    assert_eq!(route.spine, [(p(100, 0), p(100, 200))]);
    let spine = route.spine.clone();
    g.mode = Direct;
    assert!(matches!(
        route_fixed(&c, &ports, Some(&g), &fixed),
        Err(RouteError::AtTap { .. })
    ));
    apply(&mut c, route);
    c.normalize_wires_at(&fixed.taps.iter().map(|t| t.1).collect());
    verify_taps(&c, &ports, &fixed.taps, &spine).unwrap();
    c.add_wire(p(100, 50), p(240, 50));
    c.add_wire(p(240, 50), p(240, 80));
    c.normalize_wires();
    assert!(matches!(
        verify_taps(&c, &ports, &fixed.taps, &spine),
        Err(RouteError::AtTap { .. })
    ));
}

#[test]
fn w3_bounded_tap_exhaustion_does_not_reset_leg_budget() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 240, 80, Facing::West),
        pin(&mut c, 240, 160, Facing::West),
    ];
    let nets = c.connectivity();
    let terminals = nets.terminals.iter().collect::<Vec<_>>();
    let mut layout = Layout::new(&c, &nets);
    layout.costs.pops = 3;
    let fixed = RouteConstraints {
        taps: vec![
            (ports[1], Point::new(100, 140)),
            (ports[2], Point::new(100, 100)),
        ],
        tap_search: TapSearch::Bounded,
        ..Default::default()
    };
    let failure = layout
        .constrained(&terminals, Some(&guide(X(100), Guided)), &fixed)
        .unwrap_err();
    assert!(
        matches!(failure,RouteError::AtTap{error,..} if matches!(*error,RouteError::SearchFailed(ref f) if f.reason=="budget_exhausted" && !f.contact_proof.is_empty()))
    );
    assert!(layout.attempts.borrow().pops <= 3);
}
