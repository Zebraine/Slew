use super::*;
use crate::Gate;

fn add(c: &mut Circuit, kind: Kind) -> Id {
    c.add_component(Component::new(kind, Point::ZERO))
}

fn check(c: &Circuit) {
    for (i, p) in c.components.iter().enumerate() {
        assert_eq!(p.position.x % GRID, 0);
        assert_eq!(p.position.y % GRID, 0);
        for q in &c.components[..i] {
            assert!(
                !overlaps(p.grid_bounds(), q.grid_bounds()),
                "{} overlaps {}",
                p.id,
                q.id
            );
        }
    }
}

#[test]
fn explicit_flow_feedback_header_and_determinism() {
    let mut c = Circuit::default();
    let z = add(&mut c, Kind::Probe);
    let b = add(&mut c, Kind::Gate(Gate::And));
    let a = add(&mut c, Kind::Gate(Gate::And));
    let x = add(&mut c, Kind::Button);
    let y = add(&mut c, Kind::Gate(Gate::Not));
    let t = c.add_component(Component::new(Kind::Text, Point::new(23, 41)));
    let nets = [
        vec![(x, 0), (a, 1)],
        vec![(a, 0), (b, 1)],
        vec![(b, 0), (a, 2), (y, 1)],
        vec![(y, 0), (z, 0)],
    ];
    let config = LayoutConfig {
        text: TextPolicy::Header,
        ..Default::default()
    };
    layout_circuit(&mut c, &config, Some(&nets)).unwrap();
    check(&c);
    let pos = |id| c.component(id).unwrap().position;
    assert_eq!(pos(a).x, pos(b).x);
    assert!(pos(x).x < pos(a).x && pos(a).x < pos(y).x && pos(y).x < pos(z).x);
    assert!(pos(t).y < pos(x).y);
    let before = c.clone();
    assert_eq!(layout_circuit(&mut c, &config, Some(&nets)).unwrap(), 0);
    assert_eq!(c, before);
}

#[test]
fn barycenters_uncross_reversed_pairs() {
    let mut c = Circuit::default();
    let a = add(&mut c, Kind::Pin);
    let b = add(&mut c, Kind::Pin);
    let x = add(&mut c, Kind::Led);
    let y = add(&mut c, Kind::Led);
    layout_circuit(
        &mut c,
        &LayoutConfig::default(),
        Some(&[vec![(a, 0), (y, 0)], vec![(b, 0), (x, 0)]]),
    )
    .unwrap();
    let row = |id| c.component(id).unwrap().position.y;
    assert_eq!(row(a) < row(b), row(y) < row(x));
    check(&c);
}

#[test]
fn pin_obstacles_ties_and_fallback() {
    let mut c = Circuit::default();
    let mut part = Component::new(Kind::Gate(Gate::And), Point::new(260, 100));
    let pin = part.ports()[1];
    let target = c.add_component(part.clone());
    let mut pinned = vec![target];
    let source = add(&mut c, Kind::Constant);
    let nets = [vec![(source, 0), (target, 1)]];
    let mut cfg = LayoutConfig {
        pinned: pinned.clone(),
        single_fanout: SingleFanout {
            mode: FanoutMode::NearbyOrFlow,
            ..Default::default()
        },
        ..Default::default()
    };
    layout_circuit(&mut c, &cfg, Some(&nets)).unwrap();
    check(&c);
    assert_eq!(c.component(target).unwrap().position, part.position);
    assert_eq!(
        c.component(source).unwrap().position,
        pin - Point::new(30, 0)
    );
    for dy in [-40, 0, 40] {
        part.position = pin + Point::new(-30, dy);
        pinned.push(c.add_component(Component::new(Kind::Constant, part.position)));
    }
    cfg.pinned = pinned;
    layout_circuit(&mut c, &cfg, Some(&nets)).unwrap();
    check(&c);
    assert_eq!(c.component(source).unwrap().position.x, 80);
}

#[test]
fn infer_before_clearing_and_reject_invalid_layout_atomically() {
    let mut c = Circuit::default();
    let end = c.add_component(Component::new(Kind::Gate(Gate::Not), Point::new(400, 0)));
    let start = add(&mut c, Kind::Gate(Gate::Not));
    let mut tunnel = Component::new(Kind::Tunnel, Point::new(100, 0));
    tunnel.label = "signal".into();
    c.add_component(tunnel.clone());
    tunnel.position = Point::new(200, 0);
    c.add_component(tunnel);
    c.add_wire(Point::ZERO, Point::new(100, 0));
    c.add_wire(Point::new(200, 0), c.component(end).unwrap().ports()[1]);
    let old = c.clone();
    let mut cfg = LayoutConfig {
        wire_action: WireAction::Clear,
        ..Default::default()
    };
    for gap in [10, 25, 1010] {
        cfg.column_gap = gap;
        assert!(layout_circuit(&mut c, &cfg, None).is_err());
    }
    cfg.column_gap = 100;
    assert!(layout_circuit(&mut c, &cfg, Some(&[vec![(start, 5), (end, 1)]])).is_err());
    assert_eq!(c, old);
    layout_circuit(&mut c, &cfg, None).unwrap();
    assert!(c.wires.is_empty());
    assert!(c.component(start).unwrap().position.x < c.component(end).unwrap().position.x);
    check(&c);
}

#[test]
fn explicit_rows_and_facing_are_constraints() {
    let mut c = Circuit::default();
    let a = add(&mut c, Kind::Constant);
    let b = add(&mut c, Kind::Text);
    let d = add(&mut c, Kind::Gate(Gate::Not));
    let mut cfg = LayoutConfig {
        columns: Some(vec![vec![b, a], vec![d]]),
        keep_facing: vec![a],
        ..Default::default()
    };
    let old = c.component(a).unwrap().facing;
    let report = layout_with_report(&mut c, &cfg, Some(&[vec![(a, 0), (d, 1)]])).unwrap();
    assert_eq!(report.columns[0], [b, a]);
    assert!(c.component(b).unwrap().position.y < c.component(a).unwrap().position.y);
    assert_eq!(c.component(a).unwrap().facing, old);
    let before = c.clone();
    for cols in [
        vec![vec![b, a]],
        vec![vec![a, a, d]],
        vec![vec![], vec![a, b, d]],
    ] {
        cfg.columns = Some(cols);
        assert!(layout_circuit(&mut c, &cfg, None).is_err());
        assert_eq!(c, before);
    }
}

#[test]
fn w2_clear_uses_the_requested_pre_edit_graph() {
    let mut c = Circuit::default();
    let a = add(&mut c, Kind::Gate(Gate::Not));
    let b = c.add_component(Component::new(Kind::Gate(Gate::Not), Point::new(300, 0)));
    let input = c.component(b).unwrap().ports()[1];
    c.add_wire(Point::ZERO, input);
    let d = c.add_component(Component::new(
        Kind::Gate(Gate::Not),
        Point::new(600 - input.x, 0),
    ));
    let old = c.clone();
    let mut cfg = LayoutConfig::default();
    let e = layout_with_report(&mut c, &cfg, None).unwrap_err();
    assert_eq!(
        (e.field_path.as_str(), e.wire_count),
        ("wire_action", Some(1))
    );
    assert_eq!(old, c);
    cfg.wire_action = WireAction::Clear;
    for (source, nets, expected) in [
        (None, None, vec![vec![a], vec![b], vec![d]]),
        (
            Some(ConnectivitySource::ContactsOnly),
            None,
            vec![vec![a, b], vec![d]],
        ),
        (Some(ConnectivitySource::None), None, vec![vec![a, b, d]]),
        (None, Some(&[][..]), vec![vec![a, b, d]]),
    ] {
        cfg.connectivity = source;
        let mut edit = old.clone();
        let report = layout_with_report(&mut edit, &cfg, nets).unwrap();
        assert_eq!(&report.inferred_columns[1..=expected.len()], expected);
        assert!(edit.wires.is_empty());
        check(&edit);
    }
}

#[test]
fn w2_partial_order_overrides_feedback_and_leaves_holes() {
    let mut c = Circuit::default();
    let a = add(&mut c, Kind::Gate(Gate::Not));
    let b = add(&mut c, Kind::Gate(Gate::Not));
    let note = add(&mut c, Kind::Text);
    let nets = [vec![(a, 0), (b, 1)], vec![(b, 0), (a, 1)]];
    let cfg = LayoutConfig {
        partial_columns: Some(vec![
            PartialColumn {
                index: 1,
                members: vec![note],
            },
            PartialColumn {
                index: 4,
                members: vec![a],
            },
        ]),
        ..Default::default()
    };
    let report = layout_with_report(&mut c, &cfg, Some(&nets)).unwrap();
    assert_eq!(
        report.columns,
        [vec![], vec![note, b], vec![], vec![], vec![a]]
    );
    assert_eq!(report.displaced_edges, [(a, b), (b, a)]);
    check(&c);
    let before = c.clone();
    assert_eq!(layout_circuit(&mut c, &cfg, Some(&nets)).unwrap(), 0);
    assert_eq!(c, before);
}

#[test]
fn w2_reserved_axes_and_occupied_intervals() {
    let mut c = Circuit::default();
    let pin = c.add_component(Component::new(Kind::Pin, Point::new(80, 60)));
    let a = c.add_component(Component::new(Kind::Pin, Point::new(80, 500)));
    let b = c.add_component(Component::new(Kind::Pin, Point::new(80, 60)));
    let mut cfg = LayoutConfig {
        pinned: vec![pin],
        lock_x: vec![a],
        lock_y: vec![b],
        columns: Some(vec![vec![a], vec![b]]),
        ..Default::default()
    };
    let report = layout_with_report(&mut c, &cfg, None).unwrap();
    let first = &report.placements[&a];
    assert_eq!(first.obstacle, Some(pin));
    assert_eq!(first.position.x, 80);
    assert!(first.position.y > 60);
    assert_eq!(report.placements[&b].position.y, 60);
    check(&c);
    cfg.columns = Some(vec![vec![b], vec![a]]);
    cfg.lock_x.clear();
    let report = layout_with_report(&mut c, &cfg, None).unwrap();
    assert_eq!(report.placements[&b].obstacle, Some(pin));
    assert!(report.placements[&b].position.x > 80);
    check(&c);
    for (columns, x, y, axis) in [
        (vec![vec![a], vec![b]], vec![a, b], vec![], "x"),
        (vec![vec![a, b]], vec![], vec![a, b], "y"),
    ] {
        let before = c.clone();
        cfg.columns = Some(columns);
        cfg.lock_x = x;
        cfg.lock_y = y;
        let e = layout_with_report(&mut c, &cfg, None).unwrap_err();
        assert_eq!(e.axes, [axis]);
        assert_eq!(e.component_ids, [a, b]);
        assert_eq!(e.bounds.len(), 2);
        assert_eq!(e.field_path, format!("lock_{axis}[1]"));
        assert_eq!(before, c);
    }
}

#[test]
fn w2_text_and_locked_grid_limits_are_atomic() {
    let mut c = Circuit::default();
    let t = c.add_component(Component::new(Kind::Text, Point::new(250, 250)));
    let gate = add(&mut c, Kind::Gate(Gate::Not));
    for (text, reason) in [
        (TextPolicy::Keep, "keep"),
        (TextPolicy::Header, "header"),
        (TextPolicy::Flow, "flow"),
    ] {
        let mut edit = c.clone();
        let cfg = LayoutConfig {
            text,
            ..Default::default()
        };
        let r = layout_with_report(&mut edit, &cfg, None).unwrap();
        assert_eq!(r.placements[&t].reason, reason);
        assert_eq!(
            r.columns.iter().flatten().any(|&id| id == t),
            text == TextPolicy::Flow
        );
        if text == TextPolicy::Keep {
            assert_eq!(edit.component(t), c.component(t))
        }
        if text == TextPolicy::Header {
            assert!(r.placements[&t].bounds.1.y < r.placements[&gate].bounds.0.y)
        }
        check(&edit);
    }
    for (origin, field) in [
        (Point::new(-1_000_010, 0), "origin[0]"),
        (Point::new(0, 9), "origin[1]"),
        (Point::new(1_000_000, 0), "origin"),
    ] {
        let before = c.clone();
        let e = layout_with_report(
            &mut c,
            &LayoutConfig {
                origin,
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
        assert_eq!(e.field_path, field);
        assert_eq!(before, c);
    }
    for x in [1, -1_000_000] {
        c.components[1].position.x = x;
        let cfg = LayoutConfig {
            lock_x: vec![gate],
            ..Default::default()
        };
        assert_eq!(
            layout_with_report(&mut c, &cfg, None)
                .unwrap_err()
                .field_path,
            "lock_x[0]"
        );
    }
}

#[test]
fn w2_nearby_rotation_offsets_locks_and_fallback() {
    for kind in [Kind::Constant, Kind::Power, Kind::Ground] {
        let mut c = Circuit::default();
        let mut sink = Component::new(Kind::Gate(Gate::Not), Point::new(500, 500));
        sink.facing = Facing::South;
        let pin = sink.ports()[1];
        let target = c.add_component(sink);
        let id = add(&mut c, kind);
        let facing = c.component(id).unwrap().facing;
        let nets = [vec![(id, 0), (target, 1)]];
        let mut cfg = LayoutConfig {
            pinned: vec![target],
            ..Default::default()
        };
        let r = layout_with_report(&mut c, &cfg, Some(&nets)).unwrap();
        assert_eq!(r.placements[&id].reason, "flow");
        assert_eq!(c.component(id).unwrap().facing, facing);
        cfg.single_fanout = SingleFanout {
            mode: FanoutMode::Nearby,
            distance: 100,
            offsets: vec![20, 0],
            rotate: false,
        };
        let expected = pin + Point::new(-20, -100);
        for rotate in [false, true] {
            cfg.single_fanout.rotate = rotate;
            cfg.keep_facing = if rotate { vec![id] } else { vec![] };
            layout_circuit(&mut c, &cfg, Some(&nets)).unwrap();
            assert_eq!(c.component(id).unwrap().position, expected);
            assert_eq!(c.component(id).unwrap().facing, facing);
        }
        cfg.keep_facing.clear();
        layout_circuit(&mut c, &cfg, Some(&nets)).unwrap();
        assert_eq!(
            c.component(id).unwrap().facing,
            if kind == Kind::Constant {
                Facing::South
            } else {
                Facing::North
            }
        );
        cfg.lock_x = vec![id];
        cfg.single_fanout.offsets = vec![0];
        let old = c.clone();
        let err = layout_with_report(&mut c, &cfg, Some(&nets)).unwrap_err();
        assert_eq!(err.field_path, "lock_x[0]");
        assert_eq!(old, c);
        cfg.single_fanout.mode = FanoutMode::NearbyOrFlow;
        let r = layout_with_report(&mut c, &cfg, Some(&nets)).unwrap();
        assert_eq!(r.placements[&id].fallback_reason, Some("lock_x"));
        assert_eq!(r.placements[&id].position.x, expected.x);
        assert_eq!(r.columns[1], [id]);
        check(&c);
    }
}

#[test]
fn w2_locked_fallback_reserves_a_row_before_the_origin() {
    let mut c = Circuit::default();
    let source = c.add_component(Component::new(Kind::Constant, Point::new(0, -200)));
    let target = c.add_component(Component::new(Kind::Gate(Gate::Not), Point::new(300, 100)));
    let cfg = LayoutConfig {
        lock_y: vec![source],
        pinned: vec![target],
        single_fanout: SingleFanout {
            mode: FanoutMode::NearbyOrFlow,
            ..Default::default()
        },
        ..Default::default()
    };
    let r = layout_with_report(&mut c, &cfg, Some(&[vec![(source, 0), (target, 1)]])).unwrap();
    assert_eq!(r.placements[&source].position.y, -200);
    assert_eq!(r.placements[&source].fallback_reason, Some("lock_y"));
    assert_eq!(r.columns[1], [source]);
    check(&c);
}

#[test]
fn w2_header_reserves_vertical_space_and_respects_a_later_x_lock() {
    let mut c = Circuit::default();
    let left = add(&mut c, Kind::Text);
    let right = add(&mut c, Kind::Text);
    let body = add(&mut c, Kind::Pin);
    let mut cfg = LayoutConfig {
        lock_x: vec![right],
        text: TextPolicy::Header,
        ..Default::default()
    };
    cfg.lock_y.push(body);
    let before = c.clone();
    let error = layout_with_report(&mut c, &cfg, None).unwrap_err();
    assert_eq!(error.field_path, "lock_y[0]");
    assert_eq!(c, before);
    cfg.lock_y.clear();
    let r = layout_with_report(&mut c, &cfg, None).unwrap();
    assert_eq!(r.placements[&right].position.x, 0);
    assert!(r.placements[&left].bounds.1.x < r.placements[&right].bounds.0.x);
    check(&c);
}

#[test]
fn relative_blocks_honor_pins_edges_spacing_and_forbidden_zones() {
    for axis in [Axis::X, Axis::Y] {
        for edge in [
            AlignEdge::Anchor,
            AlignEdge::Min,
            AlignEdge::Center,
            AlignEdge::Max,
        ] {
            for mode in [DistributeMode::Gap, DistributeMode::Pitch] {
                let mut c = Circuit::default();
                let ids: Vec<_> = (0..4).map(|_| add(&mut c, Kind::Pin)).collect();
                let pos = Point::new(-100, 120);
                c.components[1].position = pos;
                let cfg = LayoutConfig {
                    pinned: vec![ids[1]],
                    align: vec![AlignConstraint {
                        axis,
                        edge,
                        members: ids.clone(),
                    }],
                    distribute: vec![DistributeConstraint {
                        axis: if axis == Axis::X { Axis::Y } else { Axis::X },
                        mode,
                        spacing: 80,
                        members: ids,
                    }],
                    ..Default::default()
                };
                layout_circuit(&mut c, &cfg, None).unwrap();
                check(&c);
                assert_eq!(c.components[1].position, pos);
                let along = |p: Point| if axis == Axis::X { p.x } else { p.y };
                let across = |p: Point| if axis == Axis::X { p.y } else { p.x };
                for pair in c.components.windows(2) {
                    let (a, b) = (&pair[0], &pair[1]);
                    assert_eq!(along(a.position), along(pos));
                    if mode == DistributeMode::Pitch {
                        assert_eq!(across(b.position) - across(a.position), 80);
                    } else {
                        assert!(across(b.grid_bounds().0) - across(a.grid_bounds().1) >= 80);
                    }
                }
            }
        }
    }
    let mut c = Circuit::default();
    let ids: Vec<_> = (0..3).map(|_| add(&mut c, Kind::Button)).collect();
    let mut cfg = LayoutConfig {
        align: vec![AlignConstraint {
            axis: Axis::X,
            edge: AlignEdge::Anchor,
            members: ids.clone(),
        }],
        distribute: vec![DistributeConstraint {
            axis: Axis::Y,
            mode: DistributeMode::Pitch,
            spacing: 100,
            members: ids.clone(),
        }],
        keepouts: vec![(Point::new(30, 210), Point::new(120, 300))],
        ..Default::default()
    };
    layout_circuit(&mut c, &cfg, None).unwrap();
    assert!(
        c.components
            .iter()
            .all(|p| !overlaps(p.grid_bounds(), cfg.keepouts[0]))
    );
    let before = c.clone();
    cfg.distribute.push(DistributeConstraint {
        axis: Axis::Y,
        mode: DistributeMode::Gap,
        spacing: 10,
        members: vec![ids[2], ids[0]],
    });
    let e = layout_circuit(&mut c, &cfg, None).unwrap_err();
    assert!(
        e.selector_paths
            .contains(&"distribute[1].members[0]".into())
    );
    assert_eq!(c, before);
    cfg.distribute.pop();
    cfg.pinned = vec![ids[0]];
    cfg.keepouts = vec![c.components[0].grid_bounds()];
    assert_eq!(
        layout_circuit(&mut c, &cfg, None).unwrap_err().field_path,
        "keepouts[0]"
    );
}

#[test]
fn relative_edges_use_local_shapes_and_large_rows_stay_bounded() {
    let mut c = Circuit::default();
    let a = add(&mut c, Kind::Clock);
    let b = add(&mut c, Kind::Register);
    c.components[0].position = Point::new(100, 100);
    let mut cfg = LayoutConfig {
        lock_x: vec![a],
        align: vec![AlignConstraint {
            axis: Axis::X,
            edge: AlignEdge::Min,
            members: vec![a, b],
        }],
        ..Default::default()
    };
    layout_circuit(&mut c, &cfg, None).unwrap();
    assert_eq!(c.components[1].position.x, 110);
    assert_eq!(
        c.components[0].grid_bounds().0.x,
        c.components[1].grid_bounds().0.x
    );
    cfg.align[0].edge = AlignEdge::Center;
    assert!(layout_circuit(&mut c, &cfg, None).is_err());
    cfg.align[0].edge = AlignEdge::Max;
    layout_circuit(&mut c, &cfg, None).unwrap();
    assert_eq!(c.components[1].position.x, 100);

    let mut c = Circuit::default();
    let row = (0..256).map(|_| add(&mut c, Kind::Clock)).collect();
    cfg = LayoutConfig {
        align: vec![AlignConstraint {
            axis: Axis::Y,
            edge: AlignEdge::Anchor,
            members: row,
        }],
        ..Default::default()
    };
    let report = layout_with_report(&mut c, &cfg, None).unwrap();
    assert!(report.probes < 100_000);
    check(&c);
    assert!(
        c.components
            .windows(2)
            .all(|p| p[0].position.y == p[1].position.y)
    );
}

#[test]
fn nearby_offset_uses_the_terminal_normal_at_a_splitter_corner() {
    let mut c = Circuit::default();
    let mut sink = Component::new(Kind::Splitter, Point::new(500, 500));
    sink.facing = Facing::North;
    let port = sink.ports()[4];
    let (min, _) = sink.grid_bounds();
    assert_eq!(port.x - min.x, port.y - min.y);
    assert_eq!(sink.port_side(4), Some(Facing::North));
    let target = c.add_component(sink);
    let id = add(&mut c, Kind::Constant);
    let cfg = LayoutConfig {
        pinned: vec![target],
        single_fanout: SingleFanout {
            mode: FanoutMode::Nearby,
            distance: 100,
            offsets: vec![20],
            rotate: true,
        },
        ..Default::default()
    };
    layout_circuit(&mut c, &cfg, Some(&[vec![(id, 0), (target, 4)]])).unwrap();
    let tie = c.component(id).unwrap();
    assert_eq!(tie.facing, Facing::South);
    assert_eq!(tie.position, port + Point::new(-20, -100));
}
