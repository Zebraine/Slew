use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub(super) const MAX_POPS: usize = 40_000;
const TURN: u64 = 15;
const CROSSING: u64 = 8;
#[derive(Clone, Copy)]
pub(super) struct Costs<'a> {
    pub allow_boundary_hug: bool,
    pub crossing: u64,
    pub turn: u64,
    pub history: Option<&'a BTreeMap<Point, u64>>,
    pub pops: usize,
}

impl Default for Costs<'_> {
    fn default() -> Self {
        Self {
            allow_boundary_hug: false,
            crossing: CROSSING,
            turn: TURN,
            history: None,
            pops: MAX_POPS,
        }
    }
}

const PIN_TURN: u64 = 50;
pub(super) const BOUNDARY_HUG: u64 = 4_000;
// Only used after a failed search or a plan exceeding the sheet item limit.
// Favor a short outline run over a route that adds two extra bends per port.
const COMPACT_BOUNDARY_HUG: u64 = 8;
const PORT_NON_NORMAL: u64 = 250;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Dir {
    Horizontal,
    Vertical,
}

// Phase 1..=3 counts signed departure runs until crossing the port plane.
// Legacy and ineligible legs always use phase zero.
type State = (Point, Dir, u8);
type Visited = BTreeMap<State, (u64, Option<State>, u64)>;

impl Rect {
    pub(super) fn nearest(self, p: Point) -> Point {
        Point::new(
            p.x.clamp(self.min.x, self.max.x),
            p.y.clamp(self.min.y, self.max.y),
        )
    }

    pub(super) fn distance(self, p: Point) -> u64 {
        let q = self.nearest(p);
        u64::from(p.x.abs_diff(q.x)) + u64::from(p.y.abs_diff(q.y))
    }

    pub(super) fn extend(&mut self, p: Point) {
        self.min.x = self.min.x.min(p.x);
        self.min.y = self.min.y.min(p.y);
        self.max.x = self.max.x.max(p.x);
        self.max.y = self.max.y.max(p.y);
    }
}

impl Layout<'_> {
    pub(super) fn tree(&self, terminals: &[&Terminal<'_>]) -> Result<Route, RouteError> {
        self.tree_from(terminals, false)
    }

    pub(super) fn tree_from(
        &self,
        terminals: &[&Terminal<'_>],
        exact: bool,
    ) -> Result<Route, RouteError> {
        let first = terminals[0];
        let mut window = Rect::new(first.point, first.point);
        let requested: BTreeSet<_> = terminals.iter().map(|t| t.net).collect();
        for t in &self.nets.terminals {
            if requested.contains(&t.net) {
                window.extend(t.point);
            }
        }
        for (wire, net) in self.circuit.wires.iter().zip(&self.nets.wire_nets) {
            if requested.contains(net) {
                window.extend(wire.a);
                window.extend(wire.b);
            }
        }

        let mut plan = Route::default();
        let mut connected = BTreeSet::from([first.net]);
        let mut remaining = terminals[1..].to_vec();
        // The crossing allowance belongs to the whole tree, not to each sink.
        let mut extra_crossing = true;
        while !remaining.is_empty() {
            let mut goals = Vec::new();
            if exact {
                goals.push(Rect::new(first.point, first.point));
            } else {
                for t in &self.nets.terminals {
                    if connected.contains(&t.net) {
                        goals.push(Rect::new(t.point, t.point));
                    }
                }
                for (w, net) in self.circuit.wires.iter().zip(&self.nets.wire_nets) {
                    if connected.contains(net) {
                        goals.push(Rect::new(w.a, w.b));
                    }
                }
            }
            goals.extend(plan.wires.iter().map(|&(a, b)| Rect::new(a, b)));

            // Preserve the first endpoint as the root. Grow toward the closest
            // remaining terminal, allowing taps anywhere on the current tree.
            let (index, _) = remaining
                .iter()
                .enumerate()
                .min_by_key(|(_, t)| {
                    let distance = goals
                        .iter()
                        .map(|g| g.distance(t.point))
                        .min()
                        .expect("nonempty tree");
                    (distance, t.point, t.net)
                })
                .expect("remaining terminal");
            let terminal = remaining.swap_remove(index);
            let leg = Leg {
                layout: self,
                source: terminal.net,
                connected: &connected,
                goals,
            };
            let starts = if exact {
                BTreeSet::from([terminal.point])
            } else {
                leg.starts()
            };
            let before = self.attempts.borrow().pops;
            let mut path =
                leg.path(&starts, window, RouteCorner::Auto, None)
                    .map_err(|mut failure| {
                        failure.start = Some(terminal.point);
                        RouteError::SearchFailed(failure)
                    })?;
            if self.objective.is_some() {
                let budget = self
                    .costs
                    .pops
                    .saturating_sub(self.attempts.borrow().pops - before);
                path = leg.refine(
                    path,
                    &plan.wires,
                    &starts,
                    window,
                    budget,
                    &mut extra_crossing,
                );
            } else {
                self.simplify(&mut path, &plan.wires);
            }
            plan.wires.extend(path);
            connected.insert(terminal.net);
        }
        Ok(plan)
    }
}

pub(super) struct Leg<'a> {
    pub layout: &'a Layout<'a>,
    pub source: usize,
    pub connected: &'a BTreeSet<usize>,
    // Degenerate rectangles represent both single terminals and full wire
    // interiors, without rasterizing long wires or inserting phantom junctions.
    pub goals: Vec<Rect>,
}

impl Leg<'_> {
    /// Compare complete leg geometries, including both unsimplified searches.
    /// A failed second search cannot invalidate the first one.
    fn refine(
        &self,
        path: Vec<(Point, Point)>,
        trunk: &[(Point, Point)],
        starts: &BTreeSet<Point>,
        window: Rect,
        budget: usize,
        extra_crossing: &mut bool,
    ) -> Vec<(Point, Point)> {
        let objective = self.layout.objective.unwrap();
        let crossing = objective.preset.prices().0;
        let mut candidates = Vec::with_capacity(4);
        let mut consider = |path: Vec<(Point, Point)>| {
            let score = self.layout.price_leg(&path);
            let mut clean = path.clone();
            self.layout.simplify(&mut clean, trunk);
            if clean != path {
                candidates.push((self.layout.price_leg(&clean), clean));
            }
            candidates.push((score, path));
            score.flagged()
        };
        if consider(path) && budget > 0 {
            self.layout.attempts.borrow_mut().retries += 1;
            if let Ok(alt) = self.path_windows(
                starts,
                window,
                RouteCorner::Auto,
                None,
                budget,
                &BTreeSet::new(),
                true,
            ) {
                consider(alt);
            }
        }
        let floor = candidates
            .iter()
            .filter(|(s, _)| objective.legal(*s))
            .map(|(s, _)| s.crossings)
            .min();
        let cap = floor.map(|x| x + crossing * u64::from(*extra_crossing));
        // Ties at the same cost never buy an additional crossing.
        candidates.sort_by(|(a, x), (b, y)| {
            let rank = |s: &RouteScore| {
                (
                    !objective.legal(*s),
                    cap.is_some_and(|max| s.crossings > max),
                    s.total,
                    s.crossings,
                )
            };
            rank(a).cmp(&rank(b)).then_with(|| x.cmp(y))
        });
        let (score, selected) = candidates.remove(0);
        if floor.is_some_and(|x| score.crossings > x) {
            *extra_crossing = false;
        }
        let mut trace = self.layout.attempts.borrow_mut();
        for (loser, _) in candidates {
            if !objective.legal(loser) {
                trace.failed_constraints.insert("hard_limits");
            }
            if cap.is_some_and(|max| loser.crossings > max) {
                trace.failed_constraints.insert("crossing_allowance");
            }
            if loser != score {
                trace.losing_score = Some(loser);
            }
        }
        selected
    }

    pub(super) fn starts(&self) -> BTreeSet<Point> {
        let mut starts = BTreeSet::new();
        let mut source_wires = Vec::new();
        for t in &self.layout.nets.terminals {
            if t.net == self.source {
                starts.insert(t.point);
            }
        }
        for (w, &net) in self
            .layout
            .circuit
            .wires
            .iter()
            .zip(&self.layout.nets.wire_nets)
        {
            if net == self.source {
                starts.extend([w.a, w.b]);
                source_wires.push(Rect::new(w.a, w.b));
            }
        }
        // A source wire can extend far beyond the search budget in both
        // directions. Seed near the tree too, without walking its length.
        // Adjacent taps allow a branch beside a crossing, never on it.
        for wire in source_wires {
            let (_, tap) = self
                .goals
                .iter()
                .map(|goal| {
                    let p = wire.nearest(goal.min);
                    (goal.distance(p), p)
                })
                .min()
                .expect("nonempty tree");
            starts.insert(tap);
            for dir in Facing::ALL {
                let p = tap + dir.transform(Point::new(GRID, 0));
                if wire.contains(p) {
                    starts.insert(p);
                }
            }
        }
        starts
    }

    fn foreign(&self, net: usize) -> bool {
        net != self.source && !self.connected.contains(&net)
    }

    /// None forbids this point. A positive cost allows only a straight crossing.
    fn cost(&self, p: Point, dir: Dir) -> Option<u64> {
        if self
            .layout
            .pins
            .get(&p)
            .is_some_and(|&net| self.foreign(net))
        {
            return None;
        }
        let mut cost = Some(0);
        self.layout.wires.visit(p, |i, wire| {
            if self.foreign(self.layout.nets.wire_nets[i]) {
                if wire.a == p || wire.b == p || wire.horizontal() == (dir == Dir::Horizontal) {
                    cost = None;
                } else if cost.is_some() {
                    cost = Some(self.layout.costs.crossing);
                }
            }
        });
        cost
    }

    pub(super) fn can_stop(&self, p: Point) -> bool {
        // Either axis reports a nonzero cost or a prohibition on any foreign wire.
        self.cost(p, Dir::Horizontal) == Some(0) && self.layout.obstruction(p, p).is_none()
    }

    /// Shared by direct segments and A*. Also check unsnapped contacts between
    /// grid points, where no turn or attachment is possible.
    fn step(&self, p: Point, q: Point, axis: Dir) -> Result<u64, Point> {
        if let Some(b) = self.layout.obstruction(p, q) {
            return Err(b.point);
        }
        let mut penalty = 0;
        if self.layout.off_grid {
            let delta = q - p;
            for i in 1..GRID {
                let at = p + Point::new(delta.x.signum() * i, delta.y.signum() * i);
                penalty += self.cost(at, axis).ok_or(at)?;
            }
        }
        penalty += self.cost(q, axis).ok_or(q)?;
        if !self.layout.clears_bodies(p, q) {
            return Err(q);
        }
        Ok(penalty)
    }

    pub(super) fn blocker(&self, a: Point, b: Point, at: Point, stop: bool) -> Blocker {
        if let Some(blocker) = self.layout.obstruction(a, b) {
            return blocker;
        }
        let mut result = Blocker {
            reason: "foreign_contact",
            point: at,
            segment: (a, b),
            component: None,
            wire: None,
            foreign_net: None,
            bounds: None,
        };
        if let Some(&net) = self.layout.pins.get(&at).filter(|&&n| self.foreign(n)) {
            result.foreign_net = Some(net);
            result.component = self
                .layout
                .nets
                .terminals
                .iter()
                .find(|t| t.point == at)
                .map(|t| t.component.id);
            return result;
        }
        self.layout.wires.visit(at, |i, w| {
            let net = self.layout.nets.wire_nets[i];
            let interior = at != w.a && at != w.b;
            if self.foreign(net) && (stop || !interior || w.horizontal() == (a.y == b.y)) {
                result.reason = if stop && interior {
                    "turn_on_wire"
                } else {
                    "foreign_contact"
                };
                result.wire = Some(w.id);
                result.bounds = Some((w.a, w.b));
                result.foreign_net = Some(net);
            }
        });
        if result.wire.is_none()
            && let Some((reason, i)) = self
                .layout
                .blocking_bodies(a, b)
                .next()
                .map(|i| ("body", i))
                .or_else(|| {
                    self.layout
                        .hugging_bodies(a, b)
                        .next()
                        .map(|i| ("body_boundary", i))
                })
        {
            let (id, body) = self.layout.bodies[i];
            result.reason = reason;
            result.component = Some(id);
            result.bounds = Some((body.min, body.max));
            // The step end may be outside a narrow body. Report a point
            // within its intersection with the attempted segment.
            result.point = body.nearest(at);
        }
        result
    }

    pub(super) fn check_segment(&self, p: Point, end: Point) -> Result<(), Blocker> {
        let result = self.segment(p, end);
        let mut attempts = self.layout.attempts.borrow_mut();
        attempts.record(
            "direct",
            (p, end),
            0,
            result.as_ref().err().map(|b| b.reason),
        );
        if let Err(b) = &result {
            attempts.reject(b);
        }
        result
    }

    fn segment(&self, mut p: Point, end: Point) -> Result<(), Blocker> {
        let start = p;
        let delta = end - p;
        let step = Point::new(delta.x.signum() * GRID, delta.y.signum() * GRID);
        let axis = if step.y == 0 {
            Dir::Horizontal
        } else {
            Dir::Vertical
        };
        while p != end {
            let next = p + step;
            self.step(p, next, axis).map_err(|at| Blocker {
                segment: (start, end),
                ..self.blocker(p, next, at, false)
            })?;
            p = next;
        }
        if !self.can_stop(end) {
            return Err(self.blocker(start, end, end, true));
        }
        Ok(())
    }

    pub(super) fn path(
        &self,
        starts: &BTreeSet<Point>,
        window: Rect,
        corner: RouteCorner,
        preferred: Option<Rect>,
    ) -> Result<Vec<(Point, Point)>, Box<SearchFailure>> {
        self.path_with_budget(
            starts,
            window,
            corner,
            preferred,
            self.layout.costs.pops,
            &BTreeSet::new(),
        )
    }

    pub(super) fn path_with_budget(
        &self,
        starts: &BTreeSet<Point>,
        window: Rect,
        corner: RouteCorner,
        preferred: Option<Rect>,
        limit: usize,
        avoid: &BTreeSet<Point>,
    ) -> Result<Vec<(Point, Point)>, Box<SearchFailure>> {
        self.path_windows(starts, window, corner, preferred, limit, avoid, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn path_windows(
        &self,
        starts: &BTreeSet<Point>,
        window: Rect,
        corner: RouteCorner,
        preferred: Option<Rect>,
        limit: usize,
        avoid: &BTreeSet<Point>,
        discounted: bool,
    ) -> Result<Vec<(Point, Point)>, Box<SearchFailure>> {
        let mut budget = limit;
        // Prefer the projected span on the first pass. Reserve half the budget
        // for the full corridor if all nearby junctions are blocked.
        let first = preferred.map(|goal| Self {
            goals: vec![goal],
            ..*self
        });
        // Keep enough of the original leg budget for tight channels with no clear exit.
        let reserve = if first.is_some() || !self.layout.costs.allow_boundary_hug {
            budget / 2
        } else {
            0
        };
        budget -= reserve;
        let mut evidence = SearchFailure {
            reason: "window_exhausted",
            window: (window.min, window.max),
            pops_used: 0,
            pop_limit: limit,
            blocker_count: 0,
            contact_proof: Vec::new(),
            blockers: Vec::new(),
            start: None,
            destination: None,
            waypoint: None,
        };
        for (leg, padding, extra, penalize_boundary) in [
            (first.as_ref().unwrap_or(self), 120, 0, false),
            (self, 240, reserve, true),
        ] {
            budget += extra;
            if budget == 0 {
                break;
            }
            let delta = Point::new(padding, padding);
            let area = Rect::new(window.min - delta, window.max + delta);
            evidence.window = (area.min, area.max);
            let before = budget;
            let result = leg.search(
                starts,
                area,
                &mut budget,
                corner,
                &mut evidence,
                avoid,
                penalize_boundary,
                discounted,
            );
            self.layout.attempts.borrow_mut().record(
                "search",
                evidence.window,
                before - budget,
                result.is_none().then_some(if budget == 0 {
                    "budget_exhausted"
                } else {
                    "window_exhausted"
                }),
            );
            if let Some(path) = result {
                return Ok(path);
            }
        }
        evidence.pops_used = evidence.pop_limit - budget;
        evidence.reason = if starts.iter().all(|&p| !routable(p))
            || self
                .goals
                .iter()
                .all(|g| g.min == g.max && !routable(g.min))
        {
            "off_grid"
        } else if budget == 0
            || starts
                .iter()
                .all(|&p| self.distance(p) > evidence.pop_limit as u64 * GRID as u64)
        {
            "budget_exhausted"
        } else {
            "window_exhausted"
        };
        if self.layout.objective.is_some() {
            self.layout
                .attempts
                .borrow_mut()
                .failed_constraints
                .insert(evidence.reason);
        }
        Err(Box::new(evidence))
    }

    fn distance(&self, p: Point) -> u64 {
        self.goals
            .iter()
            .map(|g| g.distance(p))
            .min()
            .expect("nonempty tree")
    }

    #[allow(clippy::too_many_arguments)]
    fn search(
        &self,
        starts: &BTreeSet<Point>,
        window: Rect,
        budget: &mut usize,
        corner: RouteCorner,
        evidence: &mut SearchFailure,
        avoid: &BTreeSet<Point>,
        penalize_boundary: bool,
        discounted: bool,
    ) -> Option<Vec<(Point, Point)>> {
        // On long legs a broad front of nearly equal-cost paths can
        // exhaust the pop budget before reaching even a simple obstacle.
        // Weight progress outside the final local routing neighborhood.
        let estimate = |d: u64| d + d.saturating_sub(1_000) / 2;
        // The full ordering, including point and axis, breaks ties independently
        // of hashing, allocation order and the platform's heap implementation.
        let mut queue = BinaryHeap::new();
        let mut best = Visited::new();
        let objective = self.layout.objective;
        let departure = starts
            .first()
            .copied()
            .filter(|_| starts.len() == 1)
            .and_then(|p| Some((p, self.layout.forward_normal(p)?)));
        for &start in starts {
            if !routable(start) {
                continue;
            }
            let distance = self.distance(start);
            // Two wire interiors may already cross. Joining them requires a
            // real segment ending there, never a zero-length path.
            if distance == 0 || distance > *budget as u64 * GRID as u64 {
                continue;
            }
            for dir in [Dir::Horizontal, Dir::Vertical] {
                if self.cost(start, dir) == Some(0) {
                    let state = (start, dir, 0);
                    let bias = u64::from(matches!(
                        (corner, dir),
                        (RouteCorner::Hv, Dir::Vertical) | (RouteCorner::Vh, Dir::Horizontal)
                    ));
                    queue.push(Reverse((estimate(distance) + bias, distance, state)));
                    best.insert(state, (bias, None, 0));
                }
            }
        }
        while let Some(Reverse((total, distance, state @ (p, dir, phase)))) = queue.pop() {
            *budget = budget.checked_sub(1)?;
            let cost = total - estimate(distance);
            let (known, previous, length) = best[&state];
            if cost != known {
                continue;
            }
            let crossing = self.cost(p, dir)? != 0;
            if distance == 0 && !crossing {
                return Some(segments(state, &best));
            }
            if crossing {
                // Both turns are forbidden on this wire. Record its owner
                // even when the straight continuation hits another blocker.
                let blocker = self.blocker(p, p, p, true);
                evidence.blocker_count += 1;
                self.layout.attempts.borrow_mut().reject(&blocker);
                attempts::sample(&mut evidence.blockers, &blocker);
            }
            for facing in Facing::ALL {
                let delta = facing.transform(Point::new(1, 0));
                let axis = if delta.y == 0 {
                    Dir::Horizontal
                } else {
                    Dir::Vertical
                };
                let q = p + facing.transform(Point::new(GRID, 0));
                if (objective.is_some() && previous.is_some_and(|s| s.0 == q))
                    || avoid.contains(&q)
                    || (crossing && axis != dir)
                    || !window.contains(q)
                    || !routable(q)
                {
                    continue;
                }
                let step = self.step(p, q, axis).and_then(|cost| {
                    let cost = if discounted && cost > 0 {
                        // Never change the actual crossing predicate.
                        cost / self.layout.costs.crossing
                    } else {
                        cost
                    };
                    let mut hugs = false;
                    for i in self.layout.hugging_bodies(p, q) {
                        // An explicit bend may request a sideways port exit. It
                        // should not waive clearance past unrelated bodies.
                        if corner != RouteCorner::Auto
                            && self.layout.circuit.components[i]
                                .ports()
                                .into_iter()
                                .any(|port| {
                                    ((p.x == q.x && port.x == p.x) || (p.y == q.y && port.y == p.y))
                                        && (starts.contains(&port) || self.distance(port) == 0)
                                })
                        {
                            continue;
                        }
                        if self.layout.circuit.components[i].kind == Kind::Text {
                            return Err(q);
                        }
                        hugs = true;
                    }
                    if !hugs {
                        Ok(cost)
                    } else if self.layout.costs.allow_boundary_hug {
                        Ok(cost + COMPACT_BOUNDARY_HUG)
                    } else if penalize_boundary {
                        Ok(cost + BOUNDARY_HUG)
                    } else {
                        Err(q)
                    }
                });
                let mut penalty = match step {
                    Ok(cost) => cost,
                    Err(at) => {
                        evidence.blocker_count += 1;
                        let blocker = self.blocker(p, q, at, false);
                        self.layout.attempts.borrow_mut().reject(&blocker);
                        attempts::sample(&mut evidence.blockers, &blocker);
                        continue;
                    }
                };
                // A tree search grows from the next sink back to the root.
                if objective.is_none()
                    && corner == RouteCorner::Auto
                    && !self.layout.costs.allow_boundary_hug
                {
                    if previous.is_none() && self.layout.non_normal(p, q) {
                        penalty += PORT_NON_NORMAL;
                    }
                    // Leave space for a corridor to continue through a movable tap.
                    if self.goals.len() == 1
                        && self.goals[0].min != self.goals[0].max
                        && self.goals[0].contains(q)
                        && self
                            .layout
                            .body_candidates(Rect::new(q, q))
                            .any(|i| self.layout.bodies[i].1.contains(q))
                    {
                        penalty += PIN_TURN;
                    }
                    if self.layout.non_normal(q, p) && self.distance(q) == 0 {
                        penalty += PORT_NON_NORMAL;
                    }
                }
                // A turn beside a foreign pin can seal its only exit.
                // A straight crossing here leaves the exit usable.
                if objective.is_none()
                    && axis != dir
                    && Facing::ALL.iter().any(|f| {
                        let adjacent = p + f.transform(Point::new(GRID, 0));
                        self.layout
                            .pins
                            .get(&adjacent)
                            .is_some_and(|&net| self.foreign(net))
                    })
                {
                    penalty += PIN_TURN;
                }
                penalty += self
                    .layout
                    .text
                    .step(previous.map(|s| s.0), p, q, || segments(state, &best));
                let mut next_phase = phase;
                let next_length = length + GRID as u64;
                if let Some(objective) = objective {
                    let span = objective.span();
                    penalty +=
                        objective::detour(next_length, span) - objective::detour(length, span);
                    if let Some((origin, normal)) = departure {
                        if previous.is_none() {
                            next_phase = u8::from(metrics::direction(origin, q, normal).is_gt());
                        } else if phase > 0 && axis != dir {
                            next_phase = (phase + 1) % 4;
                        }
                        if next_phase == 3 && metrics::direction(origin, q, normal).is_lt() {
                            next_phase = 0;
                            penalty += 2 * self.layout.costs.turn;
                        }
                    }
                    // The opposite port sees the last three runs in reverse.
                    if self.layout.forward_normal(q).is_some() && self.distance(q) == 0 {
                        let mut end = state;
                        let mut run = 1;
                        let mut last_axis = axis;
                        while let Some(prior) = best[&end].1 {
                            if last_axis != end.1 {
                                run += 1;
                            }
                            if run > 3 {
                                break;
                            }
                            last_axis = end.1;
                            end = prior;
                        }
                        if run == 3 && self.layout.backtrack(q, p, end.0) {
                            penalty += 2 * self.layout.costs.turn;
                        }
                    }
                }
                let next = (q, axis, next_phase);
                penalty += self
                    .layout
                    .costs
                    .history
                    .filter(|_| !discounted)
                    .and_then(|h| h.get(&q))
                    .copied()
                    .unwrap_or(0);
                let next_cost = cost
                    + GRID as u64
                    + penalty
                    + if dir != axis {
                        self.layout.costs.turn
                    } else {
                        0
                    };
                if best.get(&next).is_some_and(|&(old, ..)| old <= next_cost) {
                    continue;
                }
                best.insert(next, (next_cost, Some(state), next_length));
                let remaining = self.distance(q);
                queue.push(Reverse((next_cost + estimate(remaining), remaining, next)));
            }
        }
        None
    }
}

fn segments(mut state: State, best: &Visited) -> Vec<(Point, Point)> {
    let mut wires = Vec::new();
    let mut end = state.0;
    while let Some(previous) = best[&state].1 {
        if previous.1 != state.1 {
            wires.push((end, previous.0));
            end = previous.0;
        }
        state = previous;
    }
    if state.0 != end {
        wires.push((end, state.0));
    }
    wires
}
