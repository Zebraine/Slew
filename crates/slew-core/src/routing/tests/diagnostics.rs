use super::*;
use crate::PortRole;

#[test]
fn overlaps_require_area_and_ignore_annotations_and_shared_edges() {
    let mut c = Circuit::default();
    let p = Point::new;
    let (a, _) = pin(&mut c, 0, 0, Facing::East);
    let (b, _) = pin(&mut c, 10, 10, Facing::East);
    pin(&mut c, 42, 10, Facing::East);
    pin(&mut c, 0, 42, Facing::East);
    c.add_component(Component::new(Kind::Text, p(-20, 0)));
    c.components.reverse();
    assert_eq!(
        c.layout_diagnostics().overlapping_components,
        [ComponentOverlap {
            a,
            b,
            bounds: [[-22, -6], [0, 16]]
        }]
    );
}

#[test]
fn only_unrelated_interiors_block_wires_and_padded_ports_allow_exits() {
    let p = Point::new;
    let mut c = Circuit::default();
    let rom = Component::new(Kind::Rom, p(200, 0));
    let top = rom.grid_bounds().0.y;
    let component_id = c.add_component(rom);
    c.add_component(Component::new(Kind::Text, p(10, 0)));
    c.add_wire(p(0, top), p(240, top));
    let wire_id = c.add_wire(p(240, 5), p(0, 5)).unwrap();
    let splitter = Component::new(Kind::Splitter, p(-50, 0));
    let branch = splitter.ports()[1];
    c.add_component(splitter);
    c.add_wire(p(-60, 0), p(-50, 0));
    c.add_wire(branch, branch + p(GRID, 0));
    assert_eq!(
        c.layout_diagnostics().wire_body_collisions,
        [WireBodyCollision {
            wire_id,
            component_id,
            from: [240, 5],
            to: [0, 5]
        }]
    );
}

#[test]
fn physical_contacts_include_interiors_junctions_and_colocated_ports() {
    let p = Point::new;
    let mut c = Circuit::default();
    pin(&mut c, 0, 0, Facing::East);
    pin(&mut c, 60, 0, Facing::South);
    pin(&mut c, 120, 0, Facing::East);
    pin(&mut c, 120, 0, Facing::West);
    let (component_id, _) = pin(&mut c, 200, 0, Facing::North);
    let main = c.add_wire(p(80, 0), p(0, 0)).unwrap();
    c.add_wire(p(30, 0), p(30, 50));
    let branch = c.add_wire(p(30, 50), p(50, 50)).unwrap();
    let loose = c.add_wire(p(70, 70), p(70, 50)).unwrap();
    c.wires.reverse();
    let layout = c.layout_diagnostics();
    assert_eq!(
        layout.dangling_wire_ends,
        [
            DanglingWireEnd {
                wire_id: main,
                point: [80, 0]
            },
            DanglingWireEnd {
                wire_id: branch,
                point: [50, 50]
            },
            DanglingWireEnd {
                wire_id: loose,
                point: [70, 50]
            },
            DanglingWireEnd {
                wire_id: loose,
                point: [70, 70]
            },
        ]
    );
    assert_eq!(
        layout.unconnected_ports,
        [UnconnectedPort {
            component_id,
            port_index: 0,
            port_name: "io".into(),
            role: PortRole::Output,
            side: Facing::North,
            position: [200, 0],
        }]
    );
    assert!(layout.crossing_points.is_empty());
}

#[test]
fn crossing_points_share_the_metrics_sweep_and_exclude_same_net_crossings() {
    let p = Point::new;
    let mut c = Circuit::default();
    let right = c.add_wire(p(80, -30), p(80, 30)).unwrap();
    let row = c.add_wire(p(0, 0), p(100, 0)).unwrap();
    let left = c.add_wire(p(20, 30), p(20, -30)).unwrap();
    c.add_wire(p(50, -30), p(50, 30));
    for position in [p(0, 0), p(50, -30)] {
        c.add_component(Component::new(Kind::Tunnel, position));
    }
    c.wires.reverse();
    let metrics = c.metrics();
    assert_eq!(metrics.layout, c.layout_diagnostics());
    assert_eq!(metrics.wire_crossings, metrics.layout.crossing_points.len());
    assert_eq!(
        metrics.layout.crossing_points,
        [
            CrossingPoint {
                point: [20, 0],
                wires: [row, left]
            },
            CrossingPoint {
                point: [80, 0],
                wires: [right, row]
            },
        ]
    );
}
