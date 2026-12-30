use super::*;

fn config() -> BatchConfig {
    BatchConfig {
        quality: RouteQuality::Tidy,
        congestion_passes: 1,
        ..Default::default()
    }
}

fn label(owner: Option<Id>, min: Point, max: Point) -> Keepout {
    Keepout {
        min,
        max,
        label: Some(RouteLabel {
            owner,
            kind: "label",
            source: "core_estimate",
            soft: true,
            ..Default::default()
        }),
    }
}

#[test]
fn soft_turn_inside_one_rectangle_pays_one_entry_plus_intersected_distance() {
    let p = Point::new;
    let mut c = Circuit::default();
    let job = request(vec![
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 40, 40, Facing::North),
    ]);
    let mut config = config();
    config
        .keepouts
        .push(label(None, p(-500, -500), p(500, 500)));
    let result = route_batch(&c, &[job], &config).unwrap();
    let route = &result.nets[0];
    assert_eq!(
        route.route.wires,
        [(p(0, 0), p(40, 0)), (p(40, 0), p(40, 40))]
    );
    assert_eq!(route.label_hits.len(), 2);
    assert_eq!(route.score.unwrap().soft_text, 48 + 80 * 3);
    assert_eq!(route.label_hits[1].penalty, 40 * 3);
}

#[test]
fn escape_ends_on_first_exit_and_only_the_bound_port_owns_a_caption() {
    let p = Point::new;
    let mut c = Circuit::default();
    let split = c.add_component(Component::new(Kind::Splitter, p(0, 0)));
    let nets = c.connectivity();
    let port = nets
        .terminals
        .iter()
        .find(|t| t.component.id == split && t.index == 1)
        .unwrap();
    let at = port.point;
    let offset = |x, y| at + p(x, y);
    let mut text = label(Some(split), offset(-5, -5), offset(15, 25));
    let path = [
        (at, offset(10, 0)),
        (offset(10, 0), offset(10, 40)),
        (offset(10, 40), offset(0, 40)),
        (offset(0, 40), offset(0, 10)),
    ];
    for binding in [Some(1), Some(2), None] {
        let k = text.label.as_mut().unwrap();
        k.port_index = binding;
        k.branch = binding.map(|b| b - 1);
        let mut layout = Layout::new(&c, &nets);
        layout.exclude(&[text], &[port]);
        let mut hits = vec![];
        let cost = layout.text.assess(&path, |h| hits.push(h));
        if binding == Some(1) {
            assert_eq!(cost, 8 + 15);
            assert_eq!(hits[0].relation, "self_branch_caption");
            assert_eq!(hits[0].penalty + hits[1].penalty, 0);
            assert_eq!(hits[2].penalty, 8 + 15);
        } else {
            assert_eq!(cost, 2 * 48 + 3 * (10 + 25 + 15));
            assert!(hits.iter().all(|h| h.relation == "unrelated"));
        }
    }
}

#[test]
fn necessary_reverse_escape_has_no_forward_or_fanout_detour_cost() {
    let p = Point::new;
    let mut c = Circuit::default();
    pin(&mut c, 0, 0, Facing::East);
    pin(&mut c, -150, 80, Facing::East);
    let nets = c.connectivity();
    let mut layout = Layout::new(&c, &nets);
    layout.objective = Some(Objective {
        pair: Some([p(0, 0), p(-150, 80)]),
        ..Default::default()
    });
    let path = [
        (p(0, 0), p(40, 0)),
        (p(40, 0), p(40, 80)),
        (p(40, 80), p(-150, 80)),
    ];
    let score = layout.price_leg(&path);
    assert_eq!(score.forward_backtracks, 0);
    assert_eq!(score.detour, 0);
    layout.objective = Some(Objective {
        pair: Some([p(0, 0), p(50, 80)]),
        ..Default::default()
    });
    let mut forward = path.to_vec();
    forward.extend([
        (p(-150, 80), p(-150, 100)),
        (p(-150, 100), p(50, 100)),
        (p(50, 100), p(50, 80)),
    ]);
    let score = layout.price_leg(&forward);
    assert_eq!(score.forward_backtracks, 30);
    assert_eq!(score.detour, 710);
    layout.objective = Some(Objective::default());
    let score = layout.price_leg(&path);
    assert_eq!((score.detour, score.forward_backtracks), (0, 0));
}

#[test]
fn new_elbow_can_cross_once_but_cannot_move_a_tap_or_create_a_contact() {
    let p = Point::new;
    let path = vec![
        (p(0, 0), p(10, 0)),
        (p(10, 0), p(10, 40)),
        (p(10, 40), p(-40, 40)),
        (p(-40, 40), p(-40, 100)),
        (p(-40, 100), p(100, 100)),
    ];
    let mut c = Circuit::default();
    c.add_wire(p(-20, 70), p(20, 70));
    let try_path = |c: &Circuit, trunk: &[(Point, Point)], limit| {
        let topology = c.connectivity();
        let mut layout = Layout::new(c, &topology);
        layout.objective = Some(Objective {
            crossing_limit: limit,
            ..Default::default()
        });
        layout.exclude(
            &[Keepout {
                min: p(60, 0),
                max: p(60, 0),
                label: None,
            }],
            &[],
        );
        let mut new = path.clone();
        layout.simplify(&mut new, trunk);
        new
    };
    let shortcut = vec![(p(0, 0), p(0, 100)), (p(0, 100), p(100, 100))];
    assert_eq!(try_path(&c, &[], None), shortcut);
    assert_ne!(try_path(&c, &[], Some(0)), shortcut);
    let tap = p(-40, 60);
    let held = [(tap, p(-80, 60))];
    let retained = try_path(&c, &held, None);
    assert!(retained.iter().any(|&(a, b)| Rect::new(a, b).contains(tap)));
    c.add_wire(tap, p(-80, 60));
    let retained = try_path(&c, &[], None);
    assert!(retained.iter().any(|&(a, b)| Rect::new(a, b).contains(tap)));
    c.add_wire(p(0, 55), p(60, 55));
    let retained = try_path(&c, &[], None);
    assert!(
        !retained
            .iter()
            .any(|&(a, b)| Rect::new(a, b).contains(p(0, 55)))
    );
}

#[test]
fn prospective_width_caption_retries_short_stub_before_publication() {
    let p = Point::new;
    let mut c = Circuit::default();
    let mut job = request(vec![
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 400, 0, Facing::West),
    ]);
    for component in &mut c.components {
        component.bits = 32;
    }
    job.style = Some(RouteStyle::Tunnel);
    let mut config = config();
    config.tunnel_policy = TunnelMode::Explicit;
    let original = route_batch(&c, std::slice::from_ref(&job), &config).unwrap();
    let first = &original.nets[0].route.tunnels[0];
    let caption = first
        .estimated_labels()
        .into_iter()
        .find(|l| l.kind == "width_caption")
        .unwrap();
    let (min, max) = caption.bounds;
    let start = p(min.x + 1, (min.y + max.y) / 2);
    let end = start + p(3, 0);
    let wire = c.add_wire(start, end).unwrap();
    let legacy = route_batch(
        &c,
        std::slice::from_ref(&job),
        &BatchConfig {
            quality: RouteQuality::Legacy,
            ..config.clone()
        },
    )
    .unwrap();
    assert_eq!(&legacy.nets[0].route.tunnels[0], first);
    let new = route_batch(&c, &[job], &config).unwrap();
    let net = &new.nets[0];
    assert_ne!(net.route.tunnels[0].position, first.position);
    assert!(
        net.attempts
            .blockers
            .iter()
            .any(|b| b.reason == "tunnel_caption" && b.wire == Some(wire))
    );
    assert!(net.attempts.count <= 2 * 4 * 4);
    for t in &net.route.tunnels {
        for l in t.estimated_labels() {
            assert!(!Rect::new(l.bounds.0, l.bounds.1).touches(Rect::new(start, end)));
        }
    }
}

#[test]
fn exhausted_discounted_search_preserves_a_complete_crossing_route() {
    let p = Point::new;
    let mut c = Circuit::default();
    let ports = [
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 120, 0, Facing::West),
    ];
    c.add_wire(p(60, -500), p(60, 500));
    let nets = c.connectivity();
    let (terminals, _) = resolve(&nets, &ports, None, None, false).unwrap();
    let mut layout = Layout::new(&c, &nets);
    layout.objective = Some(Objective {
        pair: Some([p(0, 0), p(120, 0)]),
        ..Default::default()
    });
    layout.costs.pops = 22;
    let plan = layout.tree(&terminals).unwrap();
    assert_eq!(plan.wires, [(p(0, 0), p(120, 0))]);
    let trace = layout.attempts.into_inner();
    assert_eq!(trace.retries, 1);
    assert!(trace.failed_constraints.contains("budget_exhausted"));
    assert!(trace.pops <= 22);
}

#[test]
fn exact_waypoints_and_unsnapped_foreign_contacts_survive_tidy_retries() {
    let p = Point::new;
    let mut c = Circuit::default();
    let mut job = request(vec![
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 160, 0, Facing::West),
    ]);
    let frozen = (p(75, 0), p(75, 30));
    c.add_wire(frozen.0, frozen.1);
    let config = BatchConfig {
        keepouts: vec![label(None, p(5, -55), p(155, 55))],
        ..config()
    };
    let automatic = route_batch(&c, std::slice::from_ref(&job), &config).unwrap();
    assert!(
        !automatic.nets[0]
            .route
            .wires
            .iter()
            .any(|&(a, b)| Rect::new(a, b).contains(frozen.0))
    );
    let stops = [p(20, 0), p(20, -80), p(120, -80), p(120, 0)];
    job.guide = Some(RouteGuide {
        mode: RouteMode::Direct,
        waypoints: stops.map(RouteWaypoint::Point).into(),
        ..Default::default()
    });
    let fixed = route_batch(&c, &[job], &config).unwrap();
    assert_eq!(
        fixed.nets[0]
            .route
            .wires
            .iter()
            .take(4)
            .map(|&(_, b)| b)
            .collect::<Vec<_>>(),
        stops
    );
    assert_eq!((c.wires[0].a, c.wires[0].b), frozen);
    assert_eq!(fixed.nets[0].attempts.pops, 0);
}

#[test]
fn detours_without_crossings_retry_and_crossing_caps_clip_both_searches() {
    let p = Point::new;
    let mut c = Circuit::default();
    let job = request(vec![
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 160, 0, Facing::West),
    ]);
    let config = BatchConfig {
        keepouts: vec![Keepout {
            min: p(70, -60),
            max: p(90, 60),
            label: None,
        }],
        ..config()
    };
    let detour = route_batch(&c, std::slice::from_ref(&job), &config).unwrap();
    let selected = &detour.nets[0];
    assert_eq!(selected.crossings, 0);
    assert!(selected.score.unwrap().detour > 0);
    assert_eq!(selected.attempts.retries, 1);
    c.add_wire(p(60, -500), p(60, 500));
    let capped = BatchConfig {
        max_crossings: Some(0),
        ..config
    };
    assert!(route_batch(&c, &[job], &capped).is_err());
    assert_eq!(c.wires.len(), 1);
}

#[test]
fn history_cannot_buy_a_second_crossing_or_hide_the_shorter_route() {
    let p = Point::new;
    let mut c = Circuit::default();
    let job = request(vec![
        pin(&mut c, 0, 0, Facing::East),
        pin(&mut c, 240, 0, Facing::West),
    ]);
    c.add_wire(p(100, -40), p(100, 40));
    let solve = |c: &Circuit, quality, cap| {
        route_batch(
            c,
            std::slice::from_ref(&job),
            &BatchConfig {
                quality,
                max_crossings: cap,
                ..Default::default()
            },
        )
        .unwrap()
        .nets
        .remove(0)
    };
    let legacy = solve(&c, RouteQuality::Legacy, None);
    assert_eq!(legacy.crossings, 0);
    let tidy = solve(&c, RouteQuality::Tidy, None);
    assert_eq!(tidy.crossings, 1);
    assert_eq!(tidy.route.wires, [(p(0, 0), p(240, 0))]);
    assert_eq!(tidy.score.unwrap().total, 248);
    let capped = solve(&c, RouteQuality::Tidy, Some(0));
    assert_eq!(capped.crossings, 0);
    assert!(capped.score.unwrap().total > 248);
    c.add_wire(p(140, -40), p(140, 40));
    let two = solve(&c, RouteQuality::Tidy, None);
    assert!(two.crossings <= 1);
    assert!(
        two.attempts
            .failed_constraints
            .contains("crossing_allowance")
    );
    assert_eq!(two, solve(&c, RouteQuality::Tidy, None));
}
