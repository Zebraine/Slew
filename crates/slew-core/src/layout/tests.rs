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
    let config = LayoutConfig::default();
    layout_circuit(&mut c, &config, &nets).unwrap();
    check(&c);
    let pos = |id| c.component(id).unwrap().position;
    assert_eq!(pos(a).x, pos(b).x);
    assert!(pos(x).x < pos(a).x && pos(a).x < pos(y).x && pos(y).x < pos(z).x);
    assert!(pos(t).y < pos(x).y);
    let before = c.clone();
    assert_eq!(layout_circuit(&mut c, &config, &nets).unwrap(), 0);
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
        &[vec![(a, 0), (y, 0)], vec![(b, 0), (x, 0)]],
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
    let mut pinned = BTreeSet::from([target]);
    let source = add(&mut c, Kind::Constant);
    let nets = [vec![(source, 0), (target, 1)]];
    let mut cfg = LayoutConfig {
        keep_pinned: pinned.clone(),
        ..Default::default()
    };
    layout_circuit(&mut c, &cfg, &nets).unwrap();
    check(&c);
    assert_eq!(c.component(target).unwrap().position, part.position);
    assert_eq!(
        c.component(source).unwrap().position,
        pin - Point::new(30, 0)
    );
    for dy in [-40, 0, 40] {
        part.position = pin + Point::new(-30, dy);
        pinned.insert(c.add_component(Component::new(Kind::Constant, part.position)));
    }
    cfg.keep_pinned = pinned;
    layout_circuit(&mut c, &cfg, &nets).unwrap();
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
        clear_wires: true,
        ..Default::default()
    };
    for gap in [10, 25, 1010] {
        cfg.column_gap = gap;
        assert!(layout_circuit(&mut c, &cfg, &[]).is_err());
    }
    cfg.column_gap = 100;
    assert!(layout_circuit(&mut c, &cfg, &[vec![(start, 5), (end, 1)]]).is_err());
    assert_eq!(c, old);
    layout_circuit(&mut c, &cfg, &[]).unwrap();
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
        keep_facing: BTreeSet::from([a]),
        ..Default::default()
    };
    let old = c.component(a).unwrap().facing;
    let report = layout_with_report(&mut c, &cfg, &[vec![(a, 0), (d, 1)]]).unwrap();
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
        assert!(layout_circuit(&mut c, &cfg, &[]).is_err());
        assert_eq!(c, before);
    }
}
