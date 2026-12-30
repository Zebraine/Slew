//! Physical wire runs between contacts, bends and branches. Interior crossings
//! are absent unless a wire endpoint or terminal actually joins the wires.
use super::*;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Eq)]
pub struct Ratio(u64, u64);

impl Ord for Ratio {
    fn cmp(&self, other: &Self) -> Ordering {
        (u128::from(self.0) * u128::from(other.1)).cmp(&(u128::from(other.0) * u128::from(self.1)))
    }
}
impl PartialOrd for Ratio {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Ratio {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Serialize for Ratio {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0 as f64 / self.1 as f64)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct QualityCounts {
    pub bends: usize,
    pub backtracks: usize,
    pub forward_backtracks: usize,
    pub non_normal_departures: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NetQuality {
    #[serde(flatten)]
    pub counts: QualityCounts,
    pub endpoint_span: Option<u64>,
    pub detour_ratio: Option<Ratio>,
    pub detour_ineligible_reason: Option<&'static str>,
    pub length_over_span: Option<Ratio>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct QualitySummary {
    #[serde(flatten)]
    pub counts: QualityCounts,
    pub eligible_pairs: usize,
    pub high_detour_pairs: usize,
    pub max_detour_ratio: Option<Ratio>,
    pub max_length_over_span: Option<Ratio>,
}

impl QualitySummary {
    pub fn include(&mut self, other: &Self) {
        self.counts.bends += other.counts.bends;
        self.counts.backtracks += other.counts.backtracks;
        self.counts.forward_backtracks += other.counts.forward_backtracks;
        self.counts.non_normal_departures += other.counts.non_normal_departures;
        self.eligible_pairs += other.eligible_pairs;
        self.high_detour_pairs += other.high_detour_pairs;
        self.max_detour_ratio = self.max_detour_ratio.max(other.max_detour_ratio);
        self.max_length_over_span = self.max_length_over_span.max(other.max_length_over_span);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QualitySample {
    pub net_id: usize,
    pub component_id: Option<Id>,
    pub port_index: Option<usize>,
    pub kind: &'static str,
    pub relation: &'static str,
    pub wire_ids: Vec<Id>,
    pub points: Vec<[i32; 2]>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CircuitQuality {
    #[serde(flatten)]
    pub summary: QualitySummary,
    pub quality_samples: Vec<QualitySample>,
}

const SAMPLE_LIMIT: usize = 16;
const WIRE_LIMIT: usize = 32;

#[derive(Clone, Copy)]
struct Edge {
    to: Point,
    wire: usize,
}

struct Run {
    end: Point,
    ids: Vec<Id>,
}

fn pair(terminals: &[&Terminal<'_>], net: &NetMetrics) -> Result<u64, &'static str> {
    if terminals.len() != net.fanout {
        return Err("tunnel_island");
    }
    if net.wire_length == 0 {
        return Err("unwired");
    }
    let [a, b] = terminals else {
        return Err("fanout");
    };
    let distance = length(a.point, b.point);
    (distance > 0)
        .then_some(distance)
        .ok_or("coincident_endpoints")
}

fn xy(p: Point) -> [i32; 2] {
    [p.x, p.y]
}

pub(in crate::routing) fn direction(from: Point, to: Point, normal: Facing) -> Ordering {
    match normal {
        Facing::East => to.x.cmp(&from.x),
        Facing::West => from.x.cmp(&to.x),
        Facing::South => to.y.cmp(&from.y),
        Facing::North => from.y.cmp(&to.y),
    }
}

impl Layout<'_> {
    fn straight_runs(
        &self,
        quality: &mut [NetQuality],
        samples: &mut Vec<QualitySample>,
        junctions: &mut usize,
    ) -> BTreeMap<Point, Vec<Run>> {
        let wires = &self.circuit.wires;
        let mut cuts = vec![Vec::new(); wires.len()];
        let positions: BTreeSet<_> = wires
            .iter()
            .flat_map(|w| [w.a, w.b])
            .chain(self.pins.keys().copied())
            .collect();
        // Deal with unsplit T joints and ports on a wire interior too.
        for p in positions {
            let mut degree = usize::from(self.pins.contains_key(&p));
            self.wires.visit(p, |i, w| {
                cuts[i].push(p);
                degree += if p == w.a || p == w.b { 1 } else { 2 };
            });
            *junctions += usize::from(degree >= 3);
        }
        let mut edges = BTreeMap::<Point, Vec<Edge>>::new();
        for (wire, points) in cuts.iter().enumerate() {
            for pair in points.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                edges.entry(a).or_default().push(Edge { to: b, wire });
                edges.entry(b).or_default().push(Edge { to: a, wire });
            }
        }
        let mut runs = BTreeMap::new();
        for (&p, incident) in &edges {
            if let [a, b] = incident.as_slice()
                && !self.pins.contains_key(&p)
            {
                if wires[a.wire].horizontal() == wires[b.wire].horizontal() {
                    if (a.to < p) != (b.to < p) {
                        continue;
                    }
                    // Overlapping or retraced edges are not a through run.
                    runs.insert(p, Vec::new());
                    continue;
                }
                let net_id = self.nets.wire_nets[a.wire];
                quality[net_id].counts.bends += 1;
                if samples.len() < SAMPLE_LIMIT {
                    samples.push(QualitySample {
                        net_id,
                        component_id: None,
                        port_index: None,
                        kind: "bend",
                        relation: "right_angle",
                        wire_ids: vec![wires[a.wire].id, wires[b.wire].id],
                        points: vec![xy(a.to), xy(p), xy(b.to)],
                    });
                }
            }
            runs.insert(p, Vec::new());
        }
        // Cache each directed straight run once, even for coincident ports.
        for (&start, incident) in &edges {
            if !runs.contains_key(&start) {
                continue;
            }
            for &first in incident {
                let mut edge = first;
                let mut ids = vec![wires[edge.wire].id];
                while !runs.contains_key(&edge.to) {
                    let next = &edges[&edge.to];
                    edge = next[usize::from(next[0].wire == edge.wire)];
                    if ids.len() < WIRE_LIMIT {
                        ids.push(wires[edge.wire].id);
                    }
                }
                runs.get_mut(&start)
                    .unwrap()
                    .push(Run { end: edge.to, ids });
            }
            runs.get_mut(&start).unwrap().sort_by_key(|r| r.end);
        }
        runs
    }

    pub(super) fn measure_quality(
        &self,
        nets: &mut [NetMetrics],
        junctions: &mut usize,
    ) -> CircuitQuality {
        let mut report = CircuitQuality::default();
        let mut quality = vec![NetQuality::default(); nets.len()];
        let runs = self.straight_runs(&mut quality, &mut report.quality_samples, junctions);
        let mut contacts = vec![Vec::new(); nets.len()];
        for t in &self.nets.terminals {
            contacts[t.net].push(t);
        }
        let mut sampled = [0; 3];
        for ((net, mut q), terminals) in nets.iter_mut().zip(quality).zip(contacts) {
            match pair(&terminals, net) {
                Ok(d) => {
                    q.endpoint_span = Some(d);
                    q.detour_ratio = Some(Ratio(net.wire_length, d));
                }
                Err(reason) => q.detour_ineligible_reason = Some(reason),
            }
            q.length_over_span = (net.span > 0).then_some(Ratio(net.wire_length, net.span));
            for (i, t) in terminals.iter().enumerate() {
                let Some(starts) = runs.get(&t.point) else {
                    continue;
                };
                let Some(normal) = t.component.port_side(t.index) else {
                    continue;
                };
                let forward = q.endpoint_span.is_some()
                    && direction(t.point, terminals[1 - i].point, normal).is_gt();
                for first in starts {
                    let mut path = vec![first];
                    let initial = direction(t.point, first.end, normal);
                    let (bucket, kind, relation) = if initial.is_gt() {
                        let mut previous = t.point;
                        while path.len() < 3 {
                            let current = path.last().unwrap().end;
                            if self.pins.contains_key(&current) {
                                break;
                            }
                            let [a, b] = runs[&current].as_slice() else {
                                break;
                            };
                            path.push(if a.end == previous { b } else { a });
                            previous = current;
                        }
                        if path.len() < 3 || !direction(t.point, path[2].end, normal).is_lt() {
                            continue;
                        }
                        q.counts.backtracks += 1;
                        q.counts.forward_backtracks += usize::from(forward);
                        if forward {
                            (1, "backtrack", "peer_ahead")
                        } else {
                            (0, "backtrack", "behind_plane")
                        }
                    } else {
                        q.counts.non_normal_departures += 1;
                        (
                            2,
                            "non_normal_departure",
                            if initial.is_eq() {
                                "tangential"
                            } else {
                                "backward"
                            },
                        )
                    };
                    if sampled[bucket] < SAMPLE_LIMIT {
                        sampled[bucket] += 1;
                        report.quality_samples.push(QualitySample {
                            net_id: net.id,
                            component_id: Some(t.component.id),
                            port_index: Some(t.index),
                            kind,
                            relation,
                            wire_ids: path
                                .iter()
                                .flat_map(|r| r.ids.iter().copied())
                                .take(WIRE_LIMIT)
                                .collect(),
                            points: std::iter::once(xy(t.point))
                                .chain(path.iter().map(|r| xy(r.end)))
                                .collect(),
                        });
                    }
                }
            }
            report.summary.include(&QualitySummary {
                counts: q.counts.clone(),
                eligible_pairs: usize::from(q.endpoint_span.is_some()),
                high_detour_pairs: usize::from(q.detour_ratio >= Some(Ratio(2, 1))),
                max_detour_ratio: q.detour_ratio,
                max_length_over_span: q.length_over_span,
            });
            net.quality = Some(q);
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(c: &mut Circuit, p: Point, facing: Facing) {
        let mut pin = Component::new(Kind::Pin, p);
        pin.facing = facing;
        c.add_component(pin);
    }

    #[test]
    fn exact_ratios_distinguish_float_ties_and_equivalent_fractions() {
        assert_eq!(Ratio(2, 3), Ratio(4, 6));
        let n = u64::MAX;
        assert!(Ratio(n - 1, n - 2) > Ratio(n, n - 1));
    }

    #[test]
    fn merges_splits_ignores_crossings_and_stops_at_interior_taps() {
        let mut c = Circuit::default();
        let p = Point::new;
        pin(&mut c, p(0, 0), Facing::East);
        pin(&mut c, p(10, 40), Facing::West);
        for pair in [
            p(0, 0),
            p(10, 0),
            p(20, 0),
            p(20, 20),
            p(-20, 20),
            p(-20, 40),
            p(10, 40),
        ]
        .windows(2)
        {
            c.add_wire(pair[0], pair[1]);
        }
        c.add_wire(p(10, 10), p(10, 30));
        let m = c.route_measurements();
        let q = m.top_longest_nets[0].quality.as_ref().unwrap();
        assert_eq!(
            q.counts,
            QualityCounts {
                bends: 4,
                backtracks: 2,
                forward_backtracks: 2,
                non_normal_departures: 0
            }
        );
        assert_eq!(q.endpoint_span, Some(50));
        assert_eq!(q.detour_ratio, Some(Ratio(130, 50)));
        assert_eq!(q.length_over_span, Some(Ratio(130, 80)));
        assert_eq!(m.quality.unwrap().summary.high_detour_pairs, 1);
        assert_eq!(m.wire_crossings, 1);
        c.add_wire(p(20, 10), p(30, 10));
        let result = c.quality_metrics(true);
        assert_eq!(result.junctions, 1);
        assert_eq!(result.junctions, c.junctions().len());
        let stats = result.quality.unwrap();
        assert_eq!(stats.summary.counts.bends, 4);
        assert_eq!(stats.summary.counts.backtracks, 1);
        pin(&mut c, p(-20, 20), Facing::East);
        let stats = c.quality_metrics(true).quality.unwrap();
        assert_eq!(stats.summary.counts.bends, 3);
        assert_eq!(stats.summary.counts.backtracks, 0);
        assert_eq!(stats.summary.counts.non_normal_departures, 1);
    }

    #[test]
    fn strict_plane_and_backward_departures() {
        let mut c = Circuit::default();
        let p = Point::new;
        pin(&mut c, p(0, 0), Facing::East);
        pin(&mut c, p(0, 10), Facing::West);
        for pair in [p(0, 0), p(10, 0), p(10, 10), p(0, 10)].windows(2) {
            c.add_wire(pair[0], pair[1]);
        }
        let report = c.route_measurements().quality.unwrap();
        assert_eq!(report.summary.counts.backtracks, 0);
        assert_eq!(report.summary.counts.non_normal_departures, 1);
        assert_eq!(report.quality_samples.last().unwrap().relation, "backward");
    }

    #[test]
    fn detour_exclusions() {
        let mut c = Circuit::default();
        let p = Point::new;
        let reason = |c: &Circuit| {
            let metrics = c.route_measurements();
            let q = metrics.top_longest_nets[0].quality.as_ref().unwrap();
            assert_eq!((q.detour_ratio, q.endpoint_span), (None, None));
            q.detour_ineligible_reason.unwrap()
        };
        pin(&mut c, p(0, 0), Facing::East);
        assert_eq!(reason(&c), "unwired");
        c.add_wire(p(0, 0), p(10, 0));
        pin(&mut c, p(0, 0), Facing::West);
        assert_eq!(reason(&c), "coincident_endpoints");
        pin(&mut c, p(10, 0), Facing::West);
        assert_eq!(reason(&c), "fanout");
        for x in [10, 100] {
            let mut tunnel = Component::new(Kind::Tunnel, p(x, 0));
            tunnel.label = "Bus".into();
            c.add_component(tunnel);
        }
        assert_eq!(reason(&c), "tunnel_island");
    }
}
