use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub(super) const MAX_POPS: usize = 40_000;
const TURN: u64 = 15;
const CROSSING: u64 = 8;
#[derive(Clone, Copy)]
pub(super) struct Costs<'a> {
    pub crossing: u64,
    pub turn: u64,
    pub history: Option<&'a BTreeMap<Point, u64>>,
    pub pops: usize,
}

impl Default for Costs<'_> {
    fn default() -> Self {
        Self {
            crossing: CROSSING,
            turn: TURN,
            history: None,
            pops: MAX_POPS,
        }
    }
}

const PIN_TURN: u64 = 50;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Dir {
    Horizontal,
    Vertical,
}

type State = (Point, Dir);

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
        while !remaining.is_empty() {
            let mut goals = Vec::new();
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
            let mut path = leg
                .path(&leg.starts(), window, RouteCorner::Auto, None)
                .ok_or(RouteError::Blocked)?;
            self.simplify(&mut path, &plan.wires);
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
        self.cost(p, Dir::Horizontal) == Some(0)
    }

    /// Shared by direct segments and A*. Also check unsnapped contacts between
    /// grid points, where no turn or attachment is possible.
    fn step(&self, p: Point, q: Point, axis: Dir) -> Result<u64, Point> {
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

    pub(super) fn check_segment(&self, mut p: Point, end: Point) -> Result<(), Point> {
        let delta = end - p;
        let step = Point::new(delta.x.signum() * GRID, delta.y.signum() * GRID);
        let axis = if step.y == 0 {
            Dir::Horizontal
        } else {
            Dir::Vertical
        };
        while p != end {
            let next = p + step;
            self.step(p, next, axis)?;
            p = next;
        }
        if !self.can_stop(end) {
            return Err(end);
        }
        Ok(())
    }

    pub(super) fn path(
        &self,
        starts: &BTreeSet<Point>,
        window: Rect,
        corner: RouteCorner,
        preferred: Option<Rect>,
    ) -> Option<Vec<(Point, Point)>> {
        let mut budget = self.layout.costs.pops;
        // Prefer the projected span on the first pass. Reserve half the budget
        // for the full corridor if all nearby junctions are blocked.
        let first = preferred.map(|goal| Self {
            goals: vec![goal],
            ..*self
        });
        let reserve = if first.is_some() { budget / 2 } else { 0 };
        budget -= reserve;
        [
            (first.as_ref().unwrap_or(self), 120, 0),
            (self, 240, reserve),
        ]
        .into_iter()
        .find_map(|(leg, padding, extra)| {
            budget += extra;
            let delta = Point::new(padding, padding);
            leg.search(
                starts,
                Rect::new(window.min - delta, window.max + delta),
                &mut budget,
                corner,
            )
        })
    }

    fn distance(&self, p: Point) -> u64 {
        self.goals
            .iter()
            .map(|g| g.distance(p))
            .min()
            .expect("nonempty tree")
    }

    fn search(
        &self,
        starts: &BTreeSet<Point>,
        window: Rect,
        budget: &mut usize,
        corner: RouteCorner,
    ) -> Option<Vec<(Point, Point)>> {
        // On long legs a broad front of nearly equal-cost paths can
        // exhaust the pop budget before reaching even a simple obstacle.
        // Weight progress outside the final local routing neighborhood.
        let estimate = |d: u64| d + d.saturating_sub(1_000) / 2;
        // The full ordering, including point and axis, breaks ties independently
        // of hashing, allocation order and the platform's heap implementation.
        let mut queue = BinaryHeap::new();
        let mut best = BTreeMap::new();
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
                    let state = (start, dir);
                    let bias = u64::from(matches!(
                        (corner, dir),
                        (RouteCorner::Hv, Dir::Vertical) | (RouteCorner::Vh, Dir::Horizontal)
                    ));
                    queue.push(Reverse((estimate(distance) + bias, distance, state)));
                    best.insert(state, (bias, None));
                }
            }
        }
        while let Some(Reverse((total, distance, state @ (p, dir)))) = queue.pop() {
            *budget = budget.checked_sub(1)?;
            let cost = total - estimate(distance);
            if cost != best[&state].0 {
                continue;
            }
            let crossing = self.cost(p, dir)? != 0;
            if distance == 0 && !crossing {
                return Some(segments(state, &best));
            }
            for facing in Facing::ALL {
                let delta = facing.transform(Point::new(1, 0));
                let axis = if delta.y == 0 {
                    Dir::Horizontal
                } else {
                    Dir::Vertical
                };
                let q = p + facing.transform(Point::new(GRID, 0));
                if (crossing && axis != dir) || !window.contains(q) || !routable(q) {
                    continue;
                }
                let Ok(mut penalty) = self.step(p, q, axis) else {
                    continue;
                };
                // A turn beside a foreign pin can seal its only exit.
                // A straight crossing here leaves the exit usable.
                if axis != dir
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
                let next = (q, axis);
                penalty += self
                    .layout
                    .costs
                    .history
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
                if best.get(&next).is_some_and(|&(old, _)| old <= next_cost) {
                    continue;
                }
                best.insert(next, (next_cost, Some(state)));
                let remaining = self.distance(q);
                queue.push(Reverse((next_cost + estimate(remaining), remaining, next)));
            }
        }
        None
    }
}

fn segments(mut state: State, best: &BTreeMap<State, (u64, Option<State>)>) -> Vec<(Point, Point)> {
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
