use super::*;
use crate::Wire;

mod clearance;
mod diagnostics;
mod guided;
mod tidy;
mod trunk;

fn pin(circuit: &mut Circuit, x: i32, y: i32, facing: Facing) -> (Id, usize) {
    let mut component = Component::new(Kind::Pin, Point::new(x, y));
    component.facing = facing;
    (circuit.add_component(component), 0)
}

fn apply(circuit: &mut Circuit, plan: Route) {
    for (a, b) in plan.wires {
        assert!(routable(a) && routable(b));
        circuit.add_wire(a, b).unwrap();
    }
    for tunnel in plan.tunnels {
        circuit.add_component(tunnel);
    }
    circuit.normalize_wires();
}

#[test]
fn routes_around_an_ic_and_coalesces_steps() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 280, 0, Facing::West),
    ];
    let rom = Component::new(Kind::Rom, Point::new(210, 0));
    let (min, max) = rom.grid_bounds();
    c.add_component(rom);
    let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
    assert_eq!(plan.wires.len(), 5); // Leave both port faces before turning.
    assert_eq!(
        plan.wires,
        route(&c, &ports, RouteStyle::Wire, None).unwrap().wires
    );
    for &(a, b) in &plan.wires {
        let w = Rect::new(a, b);
        assert!(w.max.x <= min.x || w.min.x >= max.x || w.max.y <= min.y || w.min.y >= max.y);
    }
    apply(&mut c, plan);
    assert!(
        route(&c, &ports, RouteStyle::Wire, None)
            .unwrap()
            .wires
            .is_empty()
    );
}

#[test]
fn no_short_at_a_collinear_obstacle_elbow_or_off_grid_end() {
    for (x, y) in [(40, 0), (45, 0), (40, 40)] {
        let mut c = Circuit::default();
        let ports = [
            pin(&mut c, 0, 0, Facing::East),
            pin(&mut c, 120, 0, Facing::West),
        ];
        let elbow = Point::new(x, y);
        c.add_wire(Point::new(x, -50), elbow);
        c.add_wire(elbow, Point::new(90, y));
        let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
        for &(a, b) in &plan.wires {
            let segment = Wire { id: 0, a, b };
            assert!(!c.wires.iter().any(|w| w.touches(segment)));
        }
        apply(&mut c, plan);
        assert_eq!(c.connectivity().net_count, 2);
    }
}

#[test]
fn four_terminal_tree_branches_on_wire_interiors_and_avoids_foreign_pin() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 200, 0, Facing::West),
        pin(&mut c, 60, -100, Facing::South),
        pin(&mut c, 140, 100, Facing::North),
    ];
    pin(&mut c, 140, 50, Facing::East);
    let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
    assert!(
        plan.wires
            .contains(&(Point::new(60, 0), Point::new(60, -100)))
    );
    apply(&mut c, plan);
    let nets = c.connectivity();
    assert!(
        nets.terminals[..4]
            .iter()
            .all(|p| p.net == nets.terminals[0].net)
    );
    assert_ne!(nets.terminals[4].net, nets.terminals[0].net);
    assert!(
        route(&c, &ports, RouteStyle::Wire, None)
            .unwrap()
            .wires
            .is_empty()
    );
}

#[test]
fn reuses_matching_tunnels_and_branches_away_from_foreign_crossing() {
    let mut c = Circuit::default();
    let a = pin(&mut c, 0, 0, Facing::East);
    let b = pin(&mut c, 600, -100, Facing::South);
    let mut t = Component::new(Kind::Tunnel, Point::new(100, 0));
    t.facing = Facing::West;
    c.add_component(t);
    c.add_component(Component::new(Kind::Tunnel, Point::new(500, 0)));
    c.add_wire(Point::ZERO, Point::new(100, 0));
    c.add_wire(Point::new(500, 0), Point::new(700, 0));
    c.add_wire(Point::new(600, -40), Point::new(600, 40));
    let plan = route(&c, &[a, b], RouteStyle::Wire, None).unwrap();
    assert!(
        !plan
            .wires
            .iter()
            .any(|&(a, b)| [a, b].contains(&Point::new(600, 0)))
    );
    apply(&mut c, plan);
    let nets = c.connectivity();
    assert_eq!(nets.net_count, 2);
    assert_eq!(nets.terminals[0].net, nets.terminals[1].net);
}

#[test]
fn blocked_tree_discards_partial_legs_and_falls_back_to_fresh_tunnels() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 100, 0, Facing::West),
        pin(&mut c, 400, 0, Facing::East),
    ];
    for pin in &mut c.components {
        pin.bits = 8;
    }
    let mut used = Component::new(Kind::Tunnel, Point::new(50, 200));
    used.label = "net_1".into();
    c.add_component(used);
    for y in (-280..=280).step_by(70) {
        c.add_component(Component::new(Kind::Rom, Point::new(300, y)));
    }
    assert!(
        matches!(route(&c, &ports, RouteStyle::Wire, None),Err(RouteError::SearchFailed(f)) if !f.blockers.is_empty() && f.pops_used<=f.pop_limit)
    );
    assert_eq!(
        route(&c, &ports, RouteStyle::WireOrTunnel, Some("net_1")).unwrap_err(),
        RouteError::InvalidTunnelName
    );
    let plan = route(&c, &ports, RouteStyle::WireOrTunnel, None).unwrap();
    assert_eq!(plan.wires.len(), 3);
    assert_eq!(plan.tunnels.len(), 3);
    for (t, &(a, b)) in plan.tunnels.iter().zip(&plan.wires) {
        assert_eq!(t.position, b);
        assert_eq!(t.bits, 8);
        assert_eq!(t.label, "net_2");
        assert_eq!(a, b + t.facing.transform(Point::new(20, 0)));
        assert!(
            !c.components
                .iter()
                .any(|c| Rect::body(c).touches(Rect::body(t)))
        );
    }
    apply(&mut c, plan);
    assert!(
        route(&c, &ports, RouteStyle::Tunnel, None)
            .unwrap()
            .tunnels
            .is_empty()
    );
}

#[test]
fn boxed_in_terminal_cannot_escape_by_tunnel() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 200, 0, Facing::West),
    ];
    for (x, y) in [(10, 0), (0, -10), (0, 10)] {
        pin(&mut c, x, y, Facing::East);
    }
    assert!(
        matches!(route(&c,&ports,RouteStyle::WireOrTunnel,None),Err(RouteError::StubFailed{blockers,..}) if !blockers.is_empty())
    );
}

#[test]
fn either_endpoint_order_can_branch_from_the_middle_of_a_long_bus() {
    let mut c = Circuit::default();
    let bus = pin(&mut c, -600_000, 0, Facing::East);
    let tap = pin(&mut c, 0, 80, Facing::North);
    c.add_wire(Point::new(-600_000, 0), Point::new(600_000, 0));
    for endpoints in [[bus, tap], [tap, bus]] {
        let plan = route(&c, &endpoints, RouteStyle::Wire, None).unwrap();
        assert_eq!(plan.wires.len(), 1);
        let (a, b) = plan.wires[0];
        assert_eq!((a.min(b), a.max(b)), (Point::ZERO, Point::new(0, 80)));
    }
}

#[test]
fn joining_crossing_interiors_requires_an_actual_junction() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, -100, 0, Facing::East),
        pin(&mut c, 0, -100, Facing::South),
    ];
    c.add_wire(Point::new(-100, 0), Point::new(100, 0));
    c.add_wire(Point::new(0, -100), Point::new(0, 100));
    assert_eq!(c.connectivity().net_count, 2);
    let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
    assert!(!plan.wires.is_empty());
    apply(&mut c, plan);
    assert_eq!(c.connectivity().net_count, 1);
    assert_eq!(c.junctions(), [Point::ZERO]);
}

#[test]
fn fanout_grows_from_nearest_points_regardless_of_tail_order() {
    let mut c = Circuit::default();
    let root = pin(&mut c, 0, 0, Facing::East);
    let far = pin(&mut c, 900, 240, Facing::West);
    let above = pin(&mut c, 100, -100, Facing::South);
    let below = pin(&mut c, 100, 100, Facing::North);
    let plan = route(&c, &[root, far, below, above], RouteStyle::Wire, None).unwrap();
    assert_eq!(
        plan.wires,
        route(&c, &[root, above, far, below], RouteStyle::Wire, None)
            .unwrap()
            .wires
    );
    assert_eq!(plan.wires[0].0, Point::ZERO);
    assert_eq!(plan.wires[1].1, Point::new(100, -100));
    apply(&mut c, plan);
    assert_eq!(c.connectivity().net_count, 1);
}

#[test]
fn long_diagonal_route_progresses_across_a_bank_of_buses() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 5000, 5000, Facing::West),
    ];
    for x in (100..5000).step_by(100) {
        c.add_wire(Point::new(x, -500), Point::new(x, 5500));
    }
    let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
    assert_eq!(plan.wires.len(), 3);
    apply(&mut c, plan);
    let nets = c.connectivity();
    assert_eq!(nets.terminals[0].net, nets.terminals[1].net);
    assert_eq!(nets.net_count, 50);
}

#[test]
fn bends_keep_foreign_pin_exits_open_when_both_elbows_are_clear() {
    for (x, y, facing) in [(110, 0, Facing::West), (-10, 100, Facing::East)] {
        let mut c = Circuit::default();
        let ports = [
            pin(&mut c, 0, 0, Facing::East),
            pin(&mut c, 100, 100, Facing::West),
        ];
        pin(&mut c, x, y, facing);
        let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
        assert_eq!(plan.wires.len(), 3);
        let elbow = plan.wires[0].1;
        assert!(elbow.x.abs_diff(x) + elbow.y.abs_diff(y) > GRID as u32);
    }
}

#[test]
fn simplification_keeps_pins_and_branch_points() {
    let mut c = Circuit::default();
    pin(&mut c, 0, 0, Facing::East);
    pin(&mut c, 120, 0, Facing::West);
    let p = Point::new;
    let mut path = vec![
        (p(0, 0), p(20, 0)),
        (p(20, 0), p(40, 0)),
        (p(40, 0), p(40, 30)),
        (p(40, 30), p(120, 30)),
        (p(120, 30), p(120, 0)),
    ];
    let mut before = c.clone();
    apply(
        &mut before,
        Route {
            wires: path.clone(),
            ..Default::default()
        },
    );
    Layout::new(&c, &c.connectivity()).simplify(&mut path, &[]);
    assert_eq!(path, [(Point::ZERO, p(120, 0))]);
    apply(
        &mut c,
        Route {
            wires: path,
            ..Default::default()
        },
    );
    assert_eq!(before.connectivity().net_count, c.connectivity().net_count);
    assert_eq!(c.connectivity().net_count, 1);
    let mut path = vec![(p(0, 0), p(40, 0)), (p(40, 0), p(120, 0))];
    Layout::new(&c, &c.connectivity()).simplify(&mut path, &[(p(40, 0), p(40, 30))]);
    assert_eq!(path.len(), 2);
}

fn request(endpoints: Vec<(Id, usize)>) -> NetRequest {
    NetRequest {
        endpoints,
        name: Some("enable".into()),
        ..Default::default()
    }
}

#[test]
fn negotiated_crossings_improve_deterministically() {
    let mut c = Circuit::default();
    let mut jobs = vec![];
    for x in [80, 160, 240] {
        jobs.push(request(vec![
            pin(&mut c, x, -40, Facing::South),
            pin(&mut c, x, 40, Facing::North),
        ]));
    }
    jobs.push(request(vec![
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 320, 0, Facing::West),
    ]));
    let plan = |passes| {
        route_batch(
            &c,
            &jobs,
            &BatchConfig {
                congestion_passes: passes,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let first = plan(1);
    let best = plan(4);
    assert_eq!(first.total_crossings, 3);
    assert!(best.total_crossings < first.total_crossings);
    assert_eq!(best, plan(4));
    let hybrid = route_batch(
        &c,
        &jobs,
        &BatchConfig {
            tunnel_policy: TunnelMode::Congested,
            max_crossings: Some(0),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hybrid.nets[3].route.tunnels.len(), 2);
    for net in best.nets {
        apply(&mut c, net.route);
    }
    assert_eq!(c.metrics().wire_crossings, best.total_crossings);
    assert_eq!(c.connectivity().net_count, 4);
}

#[test]
fn hybrid_thresholds_and_named_tunnels() {
    let mut c = Circuit::default();
    let mut jobs = vec![];
    for (y, x) in [(0, 200), (200, 2000), (400, 500)] {
        let mut ends = vec![
            pin(&mut c, 0, y, Facing::East),
            pin(&mut c, x, y, Facing::West),
        ];
        if y == 400 {
            ends.push(pin(&mut c, 250, 600, Facing::North));
        }
        jobs.push(request(ends));
    }
    let config = BatchConfig {
        max_fanout_direct: Some(3),
        max_wire_span: Some(400),
        ..Default::default()
    };
    for (policy, expected) in [
        (TunnelMode::Never, [0, 0, 0]),
        (TunnelMode::GlobalOnly, [0, 0, 3]),
        (TunnelMode::Congested, [0, 2, 3]),
        (TunnelMode::Auto, [0, 2, 0]),
    ] {
        let config = BatchConfig {
            tunnel_policy: policy,
            ..if policy == TunnelMode::Auto {
                BatchConfig::default()
            } else {
                config.clone()
            }
        };
        let plan = route_batch(&c, &jobs, &config).unwrap();
        let mut sheet = c.clone();
        for (net, count) in plan.nets.into_iter().zip(expected) {
            assert_eq!(net.route.tunnels.len(), count);
            apply(&mut sheet, net.route);
        }
        assert_eq!(sheet.connectivity().net_count, 3);
        let labels: BTreeSet<_> = sheet
            .components
            .iter()
            .filter(|c| c.kind == Kind::Tunnel)
            .map(|c| c.label.as_str())
            .collect();
        if policy == TunnelMode::Congested {
            assert_eq!(labels, BTreeSet::from(["enable", "enable_2"]));
        }
    }
}

#[test]
fn metrics_distinguish_crossings_junctions_and_tunnel_links() {
    let mut c = Circuit::default();
    assert_eq!(c.metrics(), CircuitMetrics::default());
    let p = Point::new;
    pin(&mut c, 0, 0, Facing::East);
    pin(&mut c, 300, 0, Facing::West);
    c.add_wire(p(0, 0), p(300, 0));
    c.add_wire(p(100, -50), p(100, 50));
    c.add_wire(p(200, 0), p(200, 50));
    for x in [0, 300] {
        let mut tunnel = Component::new(Kind::Tunnel, p(x, 0));
        tunnel.label = "Bus".into();
        c.add_component(tunnel);
    }
    let m = c.metrics();
    assert_eq!(
        (m.components, m.tunnels, m.non_tunnel_components),
        (4, 2, 2)
    );
    assert_eq!(
        (m.wires, m.total_wire_length, m.wire_crossings, m.junctions),
        (3, 450, 1, 1)
    );
    assert_eq!(m.multi_endpoint_nets, 1);
    let n = &m.top_longest_nets[0];
    assert_eq!(n.label.as_deref(), Some("Bus"));
    assert_eq!(
        (n.span, n.wire_length, n.crossings, n.fanout),
        (350, 350, 1, 2)
    );
    assert_eq!(m, c.metrics());
}

#[test]
#[ignore = "release throughput check"]
fn six_hundred_local_nets() {
    let mut c = Circuit::default();
    let mut jobs = vec![];
    for row in 0..30 {
        for col in 0..20 {
            let x = col * 600;
            let y = row * 100;
            jobs.push(request(vec![
                pin(&mut c, x, y, Facing::East),
                pin(&mut c, x + 400, y + 30, Facing::West),
            ]));
        }
    }
    for quality in [RouteQuality::Legacy, RouteQuality::Tidy] {
        let start = std::time::Instant::now();
        let batch = route_batch(
            &c,
            &jobs,
            &BatchConfig {
                quality,
                ..Default::default()
            },
        )
        .unwrap();
        let elapsed = start.elapsed();
        let pops: usize = batch.nets.iter().map(|n| n.attempts.pops).sum();
        eprintln!("{quality:?} {elapsed:?} {pops} pops");
        assert_eq!(batch.nets.len(), 600);
        assert_eq!(batch.total_crossings, 0);
        assert!(batch.nets.iter().all(|r| r.route.wires.len() == 3));
    }
}

#[test]
fn auto_can_tap_a_remote_stub_when_one_label_would_hit_a_foreign_wire() {
    let mut c = Circuit::default();
    let crowded = pin(&mut c, 0, 0, Facing::East);
    let local = pin(&mut c, 200, 0, Facing::West);
    let remote = pin(&mut c, 2500, 0, Facing::West);
    c.add_wire(Point::new(10, -80), Point::new(10, 80));
    let auto = BatchConfig {
        tunnel_policy: TunnelMode::Auto,
        ..Default::default()
    };
    let job = request(vec![crowded, local, remote]);
    let direct = route_batch(
        &c,
        std::slice::from_ref(&job),
        &BatchConfig {
            preset: RoutePreset::ZeroTunnel,
            ..auto.clone()
        },
    )
    .unwrap();
    assert!(direct.nets[0].route.tunnels.is_empty());
    let pair = request(vec![crowded, remote]);
    let flexible = route_batch(&c, std::slice::from_ref(&pair), &auto).unwrap();
    assert!(flexible.nets[0].route.tunnels.is_empty());
    assert!(matches!(
        route_batch(
            &c,
            &[pair],
            &BatchConfig {
                max_wire_span: Some(1000),
                ..auto.clone()
            }
        ),
        Err(RouteError::InNet { index: 0, .. })
    ));
    let mut batch = route_batch(&c, &[job], &auto).unwrap();
    let net = batch.nets.pop().unwrap();
    assert_eq!(net.route.tunnels.len(), 2);
    assert_eq!(net.crossings, 1);
    apply(&mut c, net.route);
    let nets = c.connectivity();
    assert_eq!(nets.net_count, 2);
    assert!(nets.terminals.iter().all(|p| p.net != nets.wire_nets[0]));
}

#[test]
fn explicit_taps_bind_the_actual_spine_and_never_reverse() {
    let mut c = Circuit::default();
    let a = pin(&mut c, 0, 0, Facing::East);
    let b = pin(&mut c, 240, 80, Facing::West);
    let d = pin(&mut c, 240, 160, Facing::West);
    let mut net = request(vec![a, b, d]);
    net.guide = Some(RouteGuide {
        trunk: Some(RouteTrunk::X(100)),
        ..Default::default()
    });
    net.constraints = RouteConstraints {
        fixed_root: true,
        taps: vec![(b, Point::new(100, 60))],
        allow_reverse: Some(false),
        ..Default::default()
    };
    let cfg = BatchConfig::default();
    let result = route_batch_ordered(&c, &[net.clone()], &cfg, true).unwrap();
    assert!(!result.nets[0].reversed);
    let mut routed = c.clone();
    apply(&mut routed, result.nets[0].route.clone());
    assert!(routed.junctions().contains(&Point::new(100, 60)));
    assert_eq!(routed.connectivity().net_count, 1);
    net.constraints.taps[0].1.x = 110;
    assert!(matches!(
        route_batch(&c, &[net], &cfg),
        Err(RouteError::InNet {
            index: 0,
            trial_index: Some(0),
            ..
        })
    ));
}

#[test]
fn w3_checked_geometry_distinguishes_insulated_crossings_and_joins() {
    let p = Point::new;
    let mut c = Circuit::default();
    c.add_wire(p(80, -30), p(80, 30));
    let nets = c.connectivity();
    let check = |points: &[Point], allowed: &BTreeSet<_>| {
        check_polyline(
            &c,
            &nets,
            &polyline(points, RouteCorner::Auto, false).unwrap(),
            allowed,
            &BTreeSet::new(),
        )
    };
    let none = BTreeSet::new();
    assert!(check(&[p(0, 0), p(100, 0)], &none).is_ok());
    assert!(check(&[p(80, 0), p(100, 0)], &none).is_err());
    let taps = BTreeSet::from([(p(80, 0), nets.wire_nets[0])]);
    assert!(check(&[p(80, 0), p(100, 0)], &taps).is_ok());
    assert!(check(&[p(80, 0), p(80, 50)], &taps).is_err());
    let path = [p(0, 0), p(100, 0), p(100, 100), p(50, 100), p(50, -50)];
    assert_eq!(
        polyline(&path, RouteCorner::Auto, false)
            .unwrap_err()
            .reason,
        "self_contact"
    );
    assert!(polyline(&path, RouteCorner::Auto, true).is_ok());
}

#[test]
fn keepouts_cover_unsnapped_steps_shortcuts_and_only_exempt_own_terminals() {
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 180, 0, Facing::West),
    ];
    let mut constraints = RouteConstraints {
        keepouts: vec![
            Keepout {
                min: Point::ZERO,
                max: Point::new(22, 20),
                label: Some(RouteLabel::default()),
            },
            Keepout {
                min: Point::new(75, -15),
                max: Point::new(76, 15),
                label: None,
            },
        ],
        ..Default::default()
    };
    let route = route_fixed(&c, &ports, None, &constraints).unwrap();
    assert!(route.wires.len() >= 3);
    let k = constraints.keepouts[1];
    assert!(
        route
            .wires
            .iter()
            .all(|&(a, b)| !Rect::new(a, b).touches(Rect::new(k.min, k.max)))
    );
    for label in [true, false] {
        let barrier = Keepout {
            min: Point::new(75, -500),
            max: Point::new(76, 500),
            label: label.then(RouteLabel::default),
        };
        constraints.keepouts[1] = barrier;
        let Err(RouteError::SearchFailed(e)) = route_fixed(&c, &ports, None, &constraints) else {
            panic!()
        };
        assert!(e.blockers.iter().any(|b| b.reason
            == if label { "label_keepout" } else { "keepout" }
            && b.bounds == Some((barrier.min, barrier.max))));
    }
}

#[test]
fn frames_and_callouts_never_obstruct_routes_or_create_body_findings() {
    for y in [0, -70] {
        let mut c = Circuit::default();
        let ports = [
            pin(&mut c, 0, 0, Facing::East),
            pin(&mut c, 240, 0, Facing::West),
        ];
        let direct = route(&c, &ports, RouteStyle::Wire, None).unwrap();
        c.add_component(Component::new(Kind::Frame, Point::new(-10, y)));
        let mut callout = Component::new(Kind::Callout, Point::new(80, -20));
        callout.callout.dy = 40;
        c.add_component(callout);
        let plan = route(&c, &ports, RouteStyle::Wire, None).unwrap();
        assert_eq!(plan.wires, direct.wires);
        apply(&mut c, plan);
        let diagnostics = c.layout_diagnostics();
        assert!(diagnostics.overlapping_components.is_empty());
        assert!(diagnostics.wire_body_collisions.is_empty());
        assert!(diagnostics.boundary_hugging_wires.is_empty());
    }
}
