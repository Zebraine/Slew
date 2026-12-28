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

/// Reuse the candidate checker on normalized geometry. The caller first proves
/// coverage of the original spine by surviving segments of the same lineage.
pub fn verify_taps(
    circuit: &Circuit,
    ports: &[(Id, usize)],
    taps: &[((Id, usize), Point)],
    spine: &[(Point, Point)],
) -> Result<(), RouteError> {
    let nets = circuit.connectivity();
    let terminals = ports
        .iter()
        .map(|&port| {
            nets.terminals
                .iter()
                .find(|t| (t.component.id, t.index) == port)
                .ok_or(RouteError::InvalidEndpoint)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let root = terminals.first().ok_or(RouteError::InvalidEndpoint)?;
    let connected = BTreeSet::from([root.net]);
    let layout = Layout::new(circuit, &nets);
    let leg = search::Leg {
        layout: &layout,
        source: root.net,
        connected: &connected,
        goals: vec![],
    };
    // Do not inject pre-normalization vertices. A removed stop at an
    // insulated crossing must not become a junction in the final graph.
    leg.check_attachments(&terminals, taps, &[], spine)
}

const MAX_RETRIES: usize = 8;
pub(super) struct Branch {
    range: std::ops::Range<usize>,
    start: Point,
    at: Point,
    remaining: usize,
    avoid: BTreeSet<Point>,
}

impl search::Leg<'_> {
    pub(super) fn pinned(
        &mut self,
        start: Point,
        at: Point,
        guide: &RouteGuide,
        plan: &mut Vec<(Point, Point)>,
        branches: &mut Vec<Branch>,
    ) -> Result<(), RouteError> {
        let before = self.layout.attempts.borrow().pops;
        let offset = plan.len();
        plan.extend(self.exact_branch(start, at, guide)?);
        let used = self.layout.attempts.borrow().pops - before;
        branches.push(Branch {
            range: offset..plan.len(),
            start,
            at,
            remaining: self.layout.costs.pops.saturating_sub(used),
            avoid: BTreeSet::new(),
        });
        Ok(())
    }

    pub(super) fn finish_taps(
        &mut self,
        terminals: &[&Terminal<'_>],
        constraints: &RouteConstraints,
        guide: &RouteGuide,
        plan: &mut Route,
        mut branches: Vec<Branch>,
    ) -> Result<(), RouteError> {
        let offset = plan.spine.len();
        for attempt in 0..=MAX_RETRIES {
            let Err(failure) =
                self.check_attachments(terminals, &constraints.taps, &plan.wires, &plan.spine)
            else {
                return Ok(());
            };
            let RouteError::AtTap {
                index,
                port,
                at,
                error,
            } = &failure
            else {
                return Err(failure);
            };
            let RouteError::Bypass { path } = error.as_ref() else {
                return Err(failure);
            };
            if constraints.tap_search == TapSearch::Reject || guide.mode == RouteMode::Direct {
                return Err(failure);
            }
            let exhausted =
                || RouteError::TapExhausted { path: path.clone() }.at_tap(*index, *port, *at);
            if attempt == MAX_RETRIES {
                return Err(exhausted());
            }
            // Walk the proof back from the alternate spine stop. The last
            // branch contact can be on another branch or on an existing wire.
            let (i, contact) = path
                .iter()
                .rev()
                .find_map(|&p| {
                    branches.iter().enumerate().find_map(|(i, b)| {
                        (p != b.start
                            && p != b.at
                            && !b.avoid.contains(&p)
                            && plan.wires[offset + b.range.start..offset + b.range.end]
                                .iter()
                                .any(|&(a, z)| Rect::new(a, z).contains(p)))
                        .then_some((i, p))
                    })
                })
                .ok_or_else(exhausted)?;
            let b = &mut branches[i];
            b.avoid.insert(contact);
            self.layout.attempts.borrow_mut().record(
                "tap",
                (contact, *path.last().unwrap()),
                0,
                Some("candidate_bypass"),
            );
            self.goals = vec![Rect::new(b.at, b.at)];
            let before = self.layout.attempts.borrow().pops;
            let mut replacement = self
                .path_with_budget(
                    &BTreeSet::from([b.start]),
                    Rect::new(b.start, b.at),
                    guide.corner,
                    None,
                    b.remaining,
                    &b.avoid,
                )
                .map_err(|mut f| {
                    f.contact_proof = path.clone();
                    f.start = Some(b.start);
                    f.destination = Some(b.at);
                    RouteError::SearchFailed(f).at_tap(*index, *port, *at)
                })?;
            b.remaining -= self.layout.attempts.borrow().pops - before;
            // Keep the constrained path verbatim. Simplification could restore
            // the very contact the retry excluded.
            replacement.reverse();
            for (a, z) in &mut replacement {
                std::mem::swap(a, z);
            }
            let old = b.range.clone();
            let end = old.start + replacement.len();
            plan.wires
                .splice(offset + old.start..offset + old.end, replacement);
            b.range.end = end;
            for later in &mut branches[i + 1..] {
                later.range =
                    (later.range.start - old.end + end)..(later.range.end - old.end + end);
            }
        }
        unreachable!()
    }

    pub(super) fn check_attachments(
        &self,
        terminals: &[&Terminal<'_>],
        taps: &[((Id, usize), Point)],
        plan: &[(Point, Point)],
        segments: &[(Point, Point)],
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
        let spine_wires: Vec<_> = segments
            .iter()
            .map(|&(a, b)| Wire { id: 0, a, b })
            .collect();
        let spine_index = WireIndex::new(&spine_wires);
        let mut previous = vec![None; wires.len()];
        for point in contacts {
            spine_index.visit(point, |_, _| {
                spine.insert(point);
            });
            index.visit(point, |i, _| {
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
            let mut stack = vec![(start, None)];
            let mut prior = BTreeMap::new();
            let mut visited = BTreeSet::new();
            let mut reached = false;
            while let Some((p, parent)) = stack.pop() {
                if !visited.insert(p) {
                    continue;
                }
                prior.insert(p, parent);
                if p == at {
                    reached = true;
                } else if spine.contains(&p) {
                    let mut path = vec![p];
                    while let Some(prev) = prior[path.last().unwrap()] {
                        path.push(prev);
                    }
                    path.reverse();
                    return Err(RouteError::Bypass { path }.at_tap(i, port, at));
                } else if let Some(neighbors) = graph.get(&p) {
                    stack.extend(neighbors.iter().map(|&next| (next, Some(p))));
                }
            }
            if !reached {
                return Err(RouteError::InvalidEndpoint.at_tap(i, port, at));
            }
        }
        Ok(())
    }
}
