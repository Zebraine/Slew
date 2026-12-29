//! Draw the output trees first. Repeated products/sums become leaves driven by
//! the preceding column. A rail connects exactly one source to its consumers.
use super::super::{Sharing, work::Work};
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Terms<'a> {
    uses: BTreeMap<&'a Node, usize>,
    ids: BTreeMap<&'a Node, usize>,
    // Primary signals and complements have depth zero.
    signals: Vec<(usize, Node)>,
}

impl<'a> Terms<'a> {
    fn count(&mut self, node: &'a Node) {
        match node {
            Node::Binary(op, a, b) => {
                if *op != Op::Xor {
                    let count = self.uses.entry(node).or_default();
                    *count += 1;
                    // A shared parent consumes each child only once.
                    if *count > 1 {
                        return;
                    }
                }
                self.count(a);
                self.count(b);
            }
            Node::Not(a) => self.count(a),
            _ => {}
        }
    }

    fn lower(&mut self, node: &'a Node) -> (usize, Node) {
        if let Some(&id) = self.ids.get(node) {
            return (self.signals[id].0, Node::Input(id));
        }
        match node {
            Node::Binary(op, a, b) => {
                let (da, a) = self.lower(a);
                let (db, b) = self.lower(b);
                let level = da.max(db);
                let expr = Node::binary(*op, a, b);
                if self.uses.get(node).copied().unwrap_or_default() < 2 {
                    return (level, expr);
                }
                let id = self.signals.len();
                self.ids.insert(node, id);
                self.signals.push((level + 1, expr));
                (level + 1, Node::Input(id))
            }
            Node::Not(a) => {
                let (level, a) = self.lower(a);
                (level, a.not())
            }
            _ => (0, node.clone()),
        }
    }
}

// Give runs of literals a canonical order. Split at the same input
// boundary even when minimization has dropped individual variables.
fn grouped(node: &Node, inputs: usize) -> Node {
    let Node::Binary(op, _, _) = node else {
        return match node {
            Node::Not(child) => grouped(child, inputs).not(),
            _ => node.clone(),
        };
    };
    let terms = node.operands(*op);
    let literal = |n: &Node| match n {
        Node::Input(i) => Some(*i),
        Node::Not(a) => match **a {
            Node::Input(i) => Some(i),
            _ => None,
        },
        _ => None,
    };
    if *op != Op::Xor && terms.iter().all(|n| literal(n).is_some()) {
        let (mut a, mut b): (Vec<_>, Vec<_>) = terms
            .into_iter()
            .cloned()
            .partition(|n| literal(n).unwrap() < inputs / 2);
        let build = |v: &mut Vec<Node>| {
            v.sort_by_key(|n| (literal(n), matches!(n, Node::Not(_))));
            Node::combine(std::mem::take(v), *op, false)
        };
        return match (a.is_empty(), b.is_empty()) {
            (true, _) => build(&mut b),
            (_, true) => build(&mut a),
            _ => Node::binary(*op, build(&mut a), build(&mut b)),
        };
    }
    Node::combine(
        terms.into_iter().map(|n| grouped(n, inputs)).collect(),
        *op,
        false,
    )
}

impl Layout {
    pub(super) fn shared_columns(
        &mut self,
        analysis: &Analysis,
        work: &mut Work<'_>,
    ) -> Result<(Vec<Point>, Sharing)> {
        let expressions: Vec<_> = analysis
            .outputs
            .iter()
            .map(|o| grouped(&o.expression.as_ref().unwrap().0, self.primary))
            .collect();
        let mut terms = Terms {
            signals: (0..2 * self.primary).map(|i| (0, Node::Input(i))).collect(),
            ..Default::default()
        };
        if expressions.len() > 1 {
            for expr in &expressions {
                terms.count(expr);
            }
        }
        let outputs: Vec<_> = expressions.iter().map(|n| terms.lower(n).1).collect();
        self.taps.resize_with(terms.signals.len(), Vec::new);
        let mut roots = outputs
            .iter()
            .map(|n| self.node(n))
            .collect::<Result<Vec<_>>>()?;
        let mut sharing = Sharing {
            shared_terms: terms.ids.len(),
            shared_inverters: 0,
        };
        // A pass-through row carries signals used in more than one column.
        // Order the rows by the mean y of their consumers (stable by ID).
        let depth = terms.signals.iter().map(|s| s.0).max().unwrap_or_default();
        // Stage new gates beyond the output column so add_wire cannot
        // coalesce temporarily coincident segments with an existing column.
        let staging = roots.iter().map(|p| p.x).max().unwrap_or(0) + 200;
        let mut left = 0;
        let mut negative_uses = vec![0; self.primary];
        for level in (0..=depth).rev() {
            work.spend(self.taps.len())?;
            let taps = std::mem::replace(&mut self.taps, vec![vec![]; terms.signals.len()]);
            let mut active: Vec<_> = (0..taps.len()).filter(|&id| !taps[id].is_empty()).collect();
            let occupied: BTreeSet<_> = taps.iter().flatten().map(|p| p.y).collect();
            let mut sources = vec![Point::ZERO; taps.len()];
            self.leaf_x = staging;
            self.next_y = 80;
            let start = self.mark();
            if level == 0 {
                for (i, name) in analysis.inputs.iter().enumerate() {
                    let neg = i + self.primary;
                    negative_uses[i] += taps[neg].len();
                    let mut y = self.next_y + 10;
                    while occupied.contains(&y) || occupied.contains(&(y + 40)) {
                        y += 10;
                    }
                    let mut pin = Component::new(Kind::Pin, Point::new(staging, y));
                    pin.label = name.clone();
                    sources[i] = pin.position;
                    self.circuit.add_component(pin);
                    self.next_y = y + 70;
                    if !taps[neg].is_empty() {
                        let split = Point::new(staging + 30, y);
                        let input = Point::new(staging + 30, y + 40);
                        self.circuit.add_wire(sources[i], split);
                        self.circuit.add_wire(split, input);
                        sources[i] = split;
                        sources[neg] = if self.options.basis == GateBasis::Nand {
                            self.invert(input)
                        } else {
                            let p = input + Point::new(80, 0);
                            let gate = Component::new(Kind::Gate(Gate::Not), p);
                            self.circuit.add_wire(input, gate.ports()[1]);
                            self.circuit.add_component(gate);
                            p
                        };
                    }
                }
                sharing.shared_inverters = negative_uses.iter().filter(|&&n| n > 1).count();
            } else {
                active.sort_by_key(|&i| {
                    taps[i].iter().map(|p| i64::from(p.y)).sum::<i64>() / taps[i].len() as i64
                });
                for &id in &active {
                    let mark = self.mark();
                    let (d, node) = &terms.signals[id];
                    let mut p = if *d == level {
                        self.node(node)?
                    } else {
                        if (self.primary..2 * self.primary).contains(&id) {
                            negative_uses[id - self.primary] += taps[id].len() - 1;
                        }
                        self.input(id)
                    };
                    // No source lead can coincide with a different signal's tap.
                    let mut dy = 0;
                    while occupied.contains(&(p.y + dy)) {
                        dy += 10;
                    }
                    if dy > 0 {
                        self.shift(mark, Point::new(0, dy));
                        self.next_y += dy;
                        p.y += dy;
                    }
                    sources[id] = p;
                }
            }
            // Minimize crossings at this boundary without reordering pins.
            order_tracks(&mut active, &sources, &taps, work)?;
            let width = sources
                .iter()
                .map(|p| p.x)
                .max()
                .unwrap_or(staging)
                .max(staging)
                - staging;
            left -= width + 80 + active.len() as i32 * 10;
            self.shift(start, Point::new(left - staging, 0));
            for (k, &id) in active.iter().enumerate() {
                let source = sources[id] + Point::new(left - staging, 0);
                let x = left + width + 40 + k as i32 * 10;
                let mut lo = source.y;
                let mut hi = source.y;
                self.circuit.add_wire(source, Point::new(x, source.y));
                for &tap in &taps[id] {
                    self.circuit.add_wire(Point::new(x, tap.y), tap);
                    lo = lo.min(tap.y);
                    hi = hi.max(tap.y);
                }
                self.circuit.add_wire(Point::new(x, lo), Point::new(x, hi));
                self.check()?;
            }
        }
        let offset = Point::new(80 - left, 0);
        self.shift((0, 0, 0), offset);
        for root in &mut roots {
            *root = *root + offset;
        }
        Ok((roots, sharing))
    }

    fn mark(&self) -> (usize, usize, i32) {
        (
            self.circuit.components.len(),
            self.circuit.wires.len(),
            self.next_y,
        )
    }
    fn shift(&mut self, (c, w, y): (usize, usize, i32), delta: Point) {
        for part in &mut self.circuit.components[c..] {
            part.position = part.position + delta;
        }
        for wire in &mut self.circuit.wires[w..] {
            wire.a = wire.a + delta;
            wire.b = wire.b + delta;
        }
        for tap in self.taps.iter_mut().flatten().filter(|p| p.y >= y) {
            *tap = *tap + delta;
        }
    }
}

// Inserting a track between two others only changes its own pair costs.
// Count source leads from the left and load leads from the right.
fn order_tracks(
    active: &mut [usize],
    sources: &[Point],
    taps: &[Vec<Point>],
    work: &mut Work<'_>,
) -> Result<()> {
    let span: Vec<_> = sources
        .iter()
        .zip(taps)
        .map(|(s, t)| {
            t.iter()
                .fold((s.y, s.y), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)))
        })
        .collect();
    let crosses = |i: usize, p: Point| i32::from(span[i].0 < p.y && p.y < span[i].1);
    let cost = |left: usize, right: usize| {
        crosses(left, sources[right]) + taps[left].iter().map(|&p| crosses(right, p)).sum::<i32>()
    };
    for k in 1..active.len() {
        let id = active[k];
        let (mut delta, mut best, mut at) = (0, 0, k);
        for i in (0..k).rev() {
            let other = active[i];
            work.spend(taps[id].len() + taps[other].len())?;
            delta += cost(id, other) - cost(other, id);
            if delta < best {
                best = delta;
                at = i;
            }
        }
        active[at..=k].rotate_right(1);
    }
    Ok(())
}
