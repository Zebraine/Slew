use super::*;
use crate::Wire;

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
    assert_eq!(plan.wires.len(), 3);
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
    assert_eq!(
        route(&c, &ports, RouteStyle::Wire, None).unwrap_err(),
        RouteError::Blocked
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
    assert_eq!(
        route(&c, &ports, RouteStyle::WireOrTunnel, None).unwrap_err(),
        RouteError::Blocked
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
    assert_eq!(plan.wires.len(), 2);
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
        assert_eq!(plan.wires.len(), 2);
        let elbow = plan.wires[0].1;
        assert!(elbow.x.abs_diff(x) + elbow.y.abs_diff(y) > GRID as u32);
    }
}
