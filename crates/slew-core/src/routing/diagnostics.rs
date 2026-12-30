//! Definition-local layout findings. Only crossings depend on logical net identity.
use super::*;
use crate::PortRole;
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LayoutDiagnostics {
    pub overlapping_components: Vec<ComponentOverlap>,
    pub boundary_hugging_wires: Vec<BoundaryHuggingWire>,
    pub wire_body_collisions: Vec<WireBodyCollision>,
    pub dangling_wire_ends: Vec<DanglingWireEnd>,
    pub unconnected_ports: Vec<UnconnectedPort>,
    pub crossing_points: Vec<CrossingPoint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComponentOverlap {
    pub a: Id,
    pub b: Id,
    pub bounds: [[i32; 2]; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WireBodyCollision {
    pub wire_id: Id,
    pub component_id: Id,
    pub from: [i32; 2],
    pub to: [i32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BoundaryHuggingWire {
    pub wire_id: Id,
    pub component_id: Id,
    pub from: [i32; 2],
    pub to: [i32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DanglingWireEnd {
    pub wire_id: Id,
    pub point: [i32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnconnectedPort {
    pub component_id: Id,
    pub port_index: usize,
    pub port_name: String,
    pub role: PortRole,
    pub side: Facing,
    pub position: [i32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CrossingPoint {
    pub point: [i32; 2],
    pub wires: [Id; 2],
}

impl Circuit {
    /// Inspect physical contacts and routing without editing or normalizing the circuit.
    pub fn layout_diagnostics(&self) -> LayoutDiagnostics {
        Layout::new(self, &self.connectivity()).diagnostics(|_, _| {})
    }
}

impl Layout<'_> {
    pub(super) fn diagnostics(
        &self,
        mut count_crossing: impl FnMut(usize, usize),
    ) -> LayoutDiagnostics {
        let mut result = LayoutDiagnostics::default();
        for (i, &(a, body)) in self.bodies.iter().enumerate() {
            if self.circuit.components[i].kind.is_annotation() {
                continue;
            }
            for j in self.body_candidates(body) {
                let (b, other) = self.bodies[j];
                if a >= b || self.circuit.components[j].kind.is_annotation() {
                    continue;
                }
                let min = [body.min.x.max(other.min.x), body.min.y.max(other.min.y)];
                let max = [body.max.x.min(other.max.x), body.max.y.min(other.max.y)];
                if min[0] < max[0] && min[1] < max[1] {
                    result.overlapping_components.push(ComponentOverlap {
                        a,
                        b,
                        bounds: [min, max],
                    });
                }
            }
        }

        let touches_wire = |p, except| {
            let mut found = false;
            self.wires.visit(p, |i, _| found |= Some(i) != except);
            found
        };
        for (i, w) in self.circuit.wires.iter().enumerate() {
            for j in self.blocking_bodies(w.a, w.b) {
                // An existing segment can approach its own port from inside the body.
                // Only unrelated components count as collisions.
                let c = &self.circuit.components[j];
                if !c.kind.is_annotation() && !self.owns_port(j, w.a) && !self.owns_port(j, w.b) {
                    result.wire_body_collisions.push(WireBodyCollision {
                        wire_id: w.id,
                        component_id: c.id,
                        from: [w.a.x, w.a.y],
                        to: [w.b.x, w.b.y],
                    });
                }
            }
            for j in self.hugging_bodies(w.a, w.b) {
                let c = &self.circuit.components[j];
                if !c.kind.is_annotation() {
                    result.boundary_hugging_wires.push(BoundaryHuggingWire {
                        wire_id: w.id,
                        component_id: c.id,
                        from: [w.a.x, w.a.y],
                        to: [w.b.x, w.b.y],
                    });
                }
            }
            for p in [w.a, w.b] {
                if !self.pins.contains_key(&p) && !touches_wire(p, Some(i)) {
                    result.dangling_wire_ends.push(DanglingWireEnd {
                        wire_id: w.id,
                        point: [p.x, p.y],
                    });
                }
            }
        }

        // A second terminal at the same point connects both even without a wire.
        let mut solitary = BTreeMap::new();
        for t in &self.nets.terminals {
            solitary
                .entry(t.point)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(t));
        }
        for t in solitary.into_values().flatten() {
            if !touches_wire(t.point, None) {
                let c = t.component;
                result.unconnected_ports.push(UnconnectedPort {
                    component_id: c.id,
                    port_index: t.index,
                    port_name: c.port_name(t.index).expect("known terminal"),
                    role: c.port_role(t.index).expect("known terminal"),
                    side: c.port_side(t.index).expect("known terminal"),
                    position: [t.point.x, t.point.y],
                });
            }
        }

        metrics::crossings(self.circuit, self.nets, |i, j, p| {
            count_crossing(self.nets.wire_nets[i], self.nets.wire_nets[j]);
            let a = self.circuit.wires[i].id;
            let b = self.circuit.wires[j].id;
            result.crossing_points.push(CrossingPoint {
                point: [p.x, p.y],
                wires: [a.min(b), a.max(b)],
            });
        });
        result
            .overlapping_components
            .sort_unstable_by_key(|o| (o.a, o.b));
        result
            .wire_body_collisions
            .sort_unstable_by_key(|w| (w.wire_id, w.component_id));
        result
            .boundary_hugging_wires
            .sort_unstable_by_key(|w| (w.wire_id, w.component_id));
        result
            .dangling_wire_ends
            .sort_unstable_by_key(|w| (w.wire_id, w.point));
        result
            .unconnected_ports
            .sort_unstable_by_key(|p| (p.component_id, p.port_index));
        result
            .crossing_points
            .sort_unstable_by_key(|c| (c.point, c.wires));
        result
    }
}

#[derive(Debug, Serialize)]
pub struct BlockingComponent {
    component_id: Id,
    kind: &'static str,
    bounds: [[i32; 2]; 2],
    hits: usize,
}

#[derive(Debug, Serialize)]
pub struct BlockerSummary<'a> {
    reason: &'a str,
    top_components: Vec<BlockingComponent>,
    blocked_port_directions: Vec<Facing>,
    affected_neighbor_nets: &'a BTreeSet<usize>,
    suggestion: &'static str,
}

impl Attempts {
    /// Rank all rejected steps before taking the top eight, independently
    /// of the bounded sample of raw witnesses.
    pub fn blocker_summary<'a>(
        &'a self,
        c: &Circuit,
        ports: &[(Id, usize)],
        reason: &'a str,
        stub: bool,
    ) -> BlockerSummary<'a> {
        let mut top_components = c
            .components
            .iter()
            .filter_map(|p| {
                let &hits = self.component_hits.get(&p.id)?;
                let (a, b) = p.grid_bounds();
                Some(BlockingComponent {
                    component_id: p.id,
                    kind: p.kind.name(),
                    bounds: [[a.x, a.y], [b.x, b.y]],
                    hits,
                })
            })
            .collect::<Vec<_>>();
        top_components.sort_by_key(|p| (std::cmp::Reverse(p.hits), p.component_id));
        top_components.truncate(8);
        let mut blocked_port_directions = Vec::new();
        for &(id, index) in ports {
            if let Some(side) = c.component(id).and_then(|p| p.port_side(index))
                && !blocked_port_directions.contains(&side)
            {
                blocked_port_directions.push(side);
            }
        }
        let suggestion = match reason {
            "off_grid" => "Snap the terminal to the routing grid.",
            _ if stub => "Leave a clear outward stub and space for its tunnel label.",
            "budget_exhausted" => "Shorten the span or provide an intermediate waypoint.",
            "label_keepout" => "Move the label away from the requested path.",
            _ => "Open a channel along the port normal or move nearby nets.",
        };
        BlockerSummary {
            reason,
            top_components,
            blocked_port_directions,
            affected_neighbor_nets: &self.neighbors,
            suggestion,
        }
    }
}
