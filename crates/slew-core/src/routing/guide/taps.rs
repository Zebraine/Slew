//! Check attachment to the assembled route, including the actual corridor detours.
use super::*;
use crate::Wire;

impl RouteError {
    pub(super) fn at_tap(self, index: usize, port: (Id, usize), at: Point) -> Self {
        Self::AtTap {
            index,
            port,
            at,
            error: Box::new(self),
        }
    }
}

impl search::Leg<'_> {
    pub(super) fn check_attachments(
        &self,
        terminals: &[&Terminal<'_>],
        taps: &[((Id, usize), Point)],
        plan: &[(Point, Point)],
        spine_len: usize,
    ) -> Result<(), RouteError> {
        // Use the same contacts as wire normalization. A plain perpendicular
        // crossing is insulated. A port, segment end or explicit stop joins
        // every wire there. Include existing geometry on the requested nets.
        let wires: Vec<_> = plan
            .iter()
            .map(|&(a, b)| Wire { id: 0, a, b })
            .chain(
                self.layout
                    .circuit
                    .wires
                    .iter()
                    .zip(&self.layout.nets.wire_nets)
                    .filter_map(|(&w, net)| self.connected.contains(net).then_some(w)),
            )
            .collect();
        let index = WireIndex::new(&wires);
        let mut contacts: BTreeSet<_> = wires.iter().flat_map(|w| [w.a, w.b]).collect();
        let mut spine: BTreeSet<_> = taps.iter().map(|t| t.1).collect();
        spine.insert(terminals[0].point);
        contacts.extend(&spine);
        let mut graph = BTreeMap::<Point, BTreeSet<Point>>::new();
        let mut join = |a, b| {
            graph.entry(a).or_default().insert(b);
            graph.entry(b).or_default().insert(a);
        };
        let mut tunnels = BTreeMap::new();
        for t in &self.layout.nets.terminals {
            if !self.connected.contains(&t.net) {
                continue;
            }
            contacts.insert(t.point);
            if t.component.kind == Kind::Tunnel
                && !t.component.label.is_empty()
                && let Some(other) = tunnels.insert(&t.component.label, t.point)
            {
                join(other, t.point);
            }
        }
        // Lexicographic order visits contacts monotonically along either axis.
        // Keep only the previous point on each wire, never expand grid cells.
        let mut previous = vec![None; wires.len()];
        for point in contacts {
            index.visit(point, |i, _| {
                if i < spine_len {
                    spine.insert(point);
                }
                if let Some(prior) = previous[i].replace(point) {
                    join(prior, point);
                }
            });
        }

        // Stop at the first spine contact on every path. Reaching any other
        // junction proves a bypass, even through an unpinned branch. Shared
        // paths to the same requested junction remain legal.
        for (i, &(port, at)) in taps.iter().enumerate() {
            let start = terminals
                .iter()
                .find(|t| (t.component.id, t.index) == port)
                .ok_or(RouteError::InvalidEndpoint)?
                .point;
            let mut stack = vec![start];
            let mut visited = BTreeSet::new();
            let mut reached = false;
            while let Some(p) = stack.pop() {
                if !visited.insert(p) {
                    continue;
                }
                if p == at {
                    reached = true;
                } else if spine.contains(&p) {
                    return Err(RouteError::InvalidGuide {
                        off_grid: false,
                        reason: "The branch reaches a different contact before its requested tap.",
                        point: Some(p),
                        waypoint: None,
                    }
                    .at_tap(i, port, at));
                } else if let Some(neighbors) = graph.get(&p) {
                    stack.extend(neighbors);
                }
            }
            if !reached {
                return Err(RouteError::InvalidEndpoint.at_tap(i, port, at));
            }
        }
        Ok(())
    }
}
