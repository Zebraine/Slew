//! Geometry of one definition, before bit-level splitter aliases.
mod quality;
use super::*;
use crate::Wire;
pub(super) use quality::direction;
pub use quality::{
    CircuitQuality, NetQuality, QualityCounts, QualitySample, QualitySummary, Ratio,
};
use serde::Serialize;
use std::cmp::Reverse;
use std::ops::Bound::Excluded;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NetMetrics {
    pub id: usize,
    pub label: Option<String>,
    pub bits: Option<u8>,
    /// Terminal count, excluding tunnel anchors.
    pub fanout: usize,
    pub span: u64,
    pub wire_length: u64,
    pub crossings: usize,
    #[serde(flatten)]
    pub quality: Option<NetQuality>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CircuitMetrics {
    pub components: usize,
    pub non_tunnel_components: usize,
    pub tunnels: usize,
    pub wires: usize,
    pub junctions: usize,
    pub total_wire_length: u64,
    pub wire_crossings: usize,
    pub multi_endpoint_nets: usize,
    pub max_net_span: u64,
    pub bounds: Option<[[i32; 2]; 2]>,
    pub top_longest_nets: Vec<NetMetrics>,
    pub layout: LayoutDiagnostics,
    #[serde(flatten)]
    pub quality: Option<CircuitQuality>,
}

pub(super) fn length(a: Point, b: Point) -> u64 {
    u64::from(a.x.abs_diff(b.x)) + u64::from(a.y.abs_diff(b.y))
}

pub(super) fn span(points: impl IntoIterator<Item = Point>) -> u64 {
    let mut points = points.into_iter();
    let Some(p) = points.next() else { return 0 };
    let mut bounds = Rect::new(p, p);
    for q in points {
        bounds.extend(q);
    }
    length(bounds.min, bounds.max)
}

pub(super) fn intersection(a: Point, b: Point, w: Wire) -> Option<Point> {
    let horizontal = a.y == b.y;
    if horizontal == w.horizontal() {
        return None;
    }
    let p = if horizontal {
        Point::new(w.a.x, a.y)
    } else {
        Point::new(a.x, w.a.y)
    };
    (p != a && p != b && p != w.a && p != w.b && Rect::new(a, b).contains(p) && w.contains(p))
        .then_some(p)
}

/// Sweep open horizontal intervals. At the same x remove ends first and
/// insert starts last. Overlapping segments on a row count only once.
pub(super) fn crossings(
    c: &Circuit,
    nets: &Connectivity<'_>,
    mut visit: impl FnMut(usize, usize, Point),
) {
    let mut events = Vec::new();
    for (i, w) in c.wires.iter().enumerate() {
        if w.a == w.b {
            continue;
        }
        if w.horizontal() {
            events.push((w.a.x.max(w.b.x), 0, i));
            events.push((w.a.x.min(w.b.x), 2, i));
        } else {
            events.push((w.a.x, 1, i));
        }
    }
    events.sort_unstable();
    let mut active = BTreeMap::<i32, BTreeSet<usize>>::new();
    let mut last_x = None;
    let mut seen = BTreeSet::new();
    for (x, kind, i) in events {
        let w = c.wires[i];
        match kind {
            0 => {
                let row = active.get_mut(&w.a.y).unwrap();
                row.remove(&i);
                if row.is_empty() {
                    active.remove(&w.a.y);
                }
            }
            1 => {
                if last_x != Some(x) {
                    seen.clear();
                    last_x = Some(x);
                }
                for (&y, row) in
                    active.range((Excluded(w.a.y.min(w.b.y)), Excluded(w.a.y.max(w.b.y))))
                {
                    let j = *row.first().unwrap();
                    if nets.wire_nets[i] != nets.wire_nets[j] && seen.insert(y) {
                        visit(i, j, Point::new(x, y));
                    }
                }
            }
            _ => {
                active.entry(w.a.y).or_default().insert(i);
            }
        }
    }
}

impl Circuit {
    pub fn metrics(&self) -> CircuitMetrics {
        self.ranked_metrics(false, false)
    }

    /// Include even isolated contacts when requesting the complete net ranking.
    pub fn ranked_metrics(&self, all: bool, by_wire_length: bool) -> CircuitMetrics {
        self.measure(all, by_wire_length, false, false)
    }

    /// Complete net ranking and pre-pagination routing statistics.
    pub fn quality_metrics(&self, by_wire_length: bool) -> CircuitMetrics {
        self.measure(true, by_wire_length, false, true)
    }

    /// Compact physical measurements for post-route validation, indexed by local net.
    /// Exclude unrelated layout diagnostics and cap crossing witnesses per net.
    pub fn route_measurements(&self) -> CircuitMetrics {
        self.measure(true, false, true, true)
    }

    fn measure(
        &self,
        all: bool,
        by_wire_length: bool,
        compact: bool,
        quality: bool,
    ) -> CircuitMetrics {
        let topology = self.connectivity();
        let layout = Layout::new(self, &topology);
        let mut nets: Vec<_> = (0..topology.net_count)
            .map(|id| NetMetrics {
                id,
                ..Default::default()
            })
            .collect();
        let mut bounds = vec![None; nets.len()];
        let mut widths = vec![BTreeSet::new(); nets.len()];
        let mut sheet = None;
        let include = |r: &mut Option<Rect>, p| r.get_or_insert(Rect::new(p, p)).extend(p);
        let mut result = CircuitMetrics {
            components: self.components.len(),
            wires: self.wires.len(),
            ..Default::default()
        };
        for (c, (_, body)) in self.components.iter().zip(&layout.bodies) {
            include(&mut sheet, body.min);
            include(&mut sheet, body.max);
            result.tunnels += usize::from(c.kind == Kind::Tunnel);
        }
        result.non_tunnel_components = result.components - result.tunnels;
        for (w, &id) in self.wires.iter().zip(&topology.wire_nets) {
            for p in [w.a, w.b] {
                include(&mut sheet, p);
                include(&mut bounds[id], p);
            }
            let distance = length(w.a, w.b);
            nets[id].wire_length += distance;
            result.total_wire_length += distance;
        }
        for t in &topology.terminals {
            let net = &mut nets[t.net];
            include(&mut bounds[t.net], t.point);
            include(&mut sheet, t.point);
            net.fanout += usize::from(t.component.kind != Kind::Tunnel);
            if let Some(bits) = t.component.port_width(t.index) {
                widths[t.net].insert(bits);
            }
            if !t.component.label.is_empty()
                && (net.label.is_none() || t.component.kind == Kind::Tunnel)
            {
                net.label = Some(t.component.label.clone());
            }
        }
        if compact {
            crossings(self, &topology, |i, j, p| {
                let (a, b) = (topology.wire_nets[i], topology.wire_nets[j]);
                nets[a].crossings += 1;
                nets[b].crossings += 1;
                result.wire_crossings += 1;
                if nets[a].crossings <= 16 || nets[b].crossings <= 16 {
                    result.layout.crossing_points.push(CrossingPoint {
                        point: [p.x, p.y],
                        wires: [self.wires[i].id, self.wires[j].id],
                    });
                }
            });
        } else {
            result.layout = layout.diagnostics(|a, b| {
                nets[a].crossings += 1;
                nets[b].crossings += 1;
            });
            result.wire_crossings = result.layout.crossing_points.len();
        }
        for net in &mut nets {
            let r = bounds[net.id].unwrap();
            net.span = length(r.min, r.max);
            if widths[net.id].len() == 1 {
                net.bits = widths[net.id].first().copied();
            }
            result.max_net_span = result.max_net_span.max(net.span);
            result.multi_endpoint_nets += usize::from(net.fanout >= 2);
        }
        if quality {
            result.quality = Some(layout.measure_quality(&mut nets, &mut result.junctions));
        } else {
            result.junctions = self.junctions().len();
        }
        if compact {
            result.top_longest_nets = nets;
            return result;
        }
        if !all {
            nets.retain(|n| n.span > 0 || n.fanout >= 2);
        }
        nets.sort_by_key(|n| {
            let (primary, secondary) = if by_wire_length {
                (n.wire_length, n.span)
            } else {
                (n.span, n.wire_length)
            };
            (Reverse(primary), Reverse(secondary), n.id)
        });
        if !all {
            nets.truncate(10);
        }
        result.top_longest_nets = nets;
        result.bounds = sheet.map(|r| [[r.min.x, r.min.y], [r.max.x, r.max.y]]);
        result
    }
}
