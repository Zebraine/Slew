use super::*;
use crate::Wire;

type Edge = (Point, Point);

impl Layout<'_> {
    /// Only edit the new leg before any later branches can tap its interior.
    /// Never remove an attachment to an older wire, terminal or branch.
    pub(super) fn simplify(&self, path: &mut Vec<Edge>, trunk: &[Edge]) {
        if let Some(objective) = self.objective {
            self.tidy_elbows(path, trunk, objective);
            return;
        }
        let mut i = 0;
        while i + 1 < path.len() {
            let (a, b) = path[i];
            let (start, c) = path[i + 1];
            if b != start || a == c {
                i += 1;
                continue;
            }
            let straight = a.x == c.x || a.y == c.y;
            let count = if straight { 2 } else { 3 };
            if i + count > path.len() {
                break;
            }
            let end = path[i + count - 1].1;
            if end == a || (!straight && c != path[i + 2].0) {
                i += 1;
                continue;
            }
            let free = |p| {
                !self.pins.contains_key(&p)
                    && !self.circuit.wires.iter().any(|w| w.contains(p))
                    && !trunk.iter().any(|&(x, y)| Rect::new(x, y).contains(p))
            };
            if !free(b) || (!straight && !free(c)) {
                i += 1;
                continue;
            }
            if straight {
                path.splice(i..i + 2, [(a, c)]);
            } else {
                // Moving a bend must leave every old tap intact. A shortcut
                // cannot introduce even a straight crossing of a foreign wire.
                let old = &path[i..i + 3];
                let untouched = |&(x, y): &Edge| {
                    let wire = Wire { id: 0, a: x, b: y };
                    let interior = |p| p != a && p != end && wire.contains(p);
                    self.clears_bodies(x, y)
                        && !self.hugs_any_body(x, y)
                        && self.obstruction(x, y).is_none()
                        && !self.pins.keys().copied().any(interior)
                        && !self.circuit.wires.iter().any(|w| {
                            (wire.horizontal() == w.horizontal() && w.contains(x) && w.contains(y))
                                || interior(w.a)
                                || interior(w.b)
                                || (x != a && w.contains(x))
                                || (y != end && w.contains(y))
                                || metrics::intersection(x, y, *w).is_some()
                        })
                        && !trunk.iter().any(|&(u, v)| {
                            interior(u)
                                || interior(v)
                                || (x != a && Rect::new(u, v).contains(x))
                                || (y != end && Rect::new(u, v).contains(y))
                        })
                };
                let protected =
                    |p| p != a && p != end && old.iter().any(|&(x, y)| Rect::new(x, y).contains(p));
                if self.pins.keys().copied().any(protected)
                    || self
                        .circuit
                        .wires
                        .iter()
                        .any(|w| protected(w.a) || protected(w.b))
                    || trunk.iter().any(|&(u, v)| protected(u) || protected(v))
                {
                    i += 1;
                    continue;
                }
                let mut replacement = None;
                for horizontal in [true, false] {
                    let [_, elbow, _] = Circuit::route(a, end, horizontal);
                    let edges: Vec<_> = [(a, elbow), (elbow, end)]
                        .into_iter()
                        .filter(|(x, y)| x != y)
                        .collect();
                    if edges.iter().all(untouched)
                        && (self.non_normal(a, b) || !self.non_normal(a, edges[0].1))
                        && (self.non_normal(end, c)
                            || !self.non_normal(end, edges.last().unwrap().0))
                    {
                        replacement = Some(edges);
                        break;
                    }
                }
                let Some(edges) = replacement else {
                    i += 1;
                    continue;
                };
                if self.text.enabled() {
                    let mut trial = path.clone();
                    trial.splice(i..i + 3, edges.iter().copied());
                    if self.text.assess(&trial, |_| {}) > self.text.assess(path, |_| {}) {
                        i += 1;
                        continue;
                    }
                }
                path.splice(i..i + 3, edges);
            }
            i = i.saturating_sub(2);
        }
    }
}

impl Layout<'_> {
    fn tidy_elbows(&self, path: &mut Vec<Edge>, trunk: &[Edge], objective: Objective) {
        if path.len() < 3 || path.len() > 128 {
            return;
        }
        let mut score = self.price_leg(path);
        let mut floor = score.crossings;
        let allowance = objective.preset.prices().0;
        let mut i = 0;
        // Each accepted edit removes at least one run. Bound unsuccessful probes too.
        for _ in 0..128 {
            if i + 3 > path.len() {
                break;
            }
            let mut winner = None;
            let mut best = score;
            for count in [5, 4, 3] {
                let Some(old) = path.get(i..i + count) else {
                    continue;
                };
                let a = old[0].0;
                let end = old[count - 1].1;
                if a == end || old.windows(2).any(|w| w[0].1 != w[1].0) {
                    continue;
                }
                let outside = &path[..i];
                let tail = &path[i + count..];
                let safe = |&(p, q): &Edge| {
                    let area = Rect::new(p, q);
                    let internal = |x| x != a && x != end && area.contains(x);
                    let protected = |x, y| {
                        let other = Rect::new(x, y);
                        if !area.touches(other) {
                            return false;
                        }
                        // Permit only a single shared endpoint with the untouched tree.
                        let min =
                            Point::new(area.min.x.max(other.min.x), area.min.y.max(other.min.y));
                        let max =
                            Point::new(area.max.x.min(other.max.x), area.max.y.min(other.max.y));
                        min != max || internal(min)
                    };
                    self.clears_bodies(p, q)
                        && !self.hugs_any_body(p, q)
                        && self.obstruction(p, q).is_none()
                        && !self.pins.keys().copied().any(internal)
                        && !trunk
                            .iter()
                            .chain(outside)
                            .chain(tail)
                            .any(|&(x, y)| protected(x, y))
                        && !self.circuit.wires.iter().enumerate().any(|(j, w)| {
                            protected(w.a, w.b)
                                && (self.requested.contains(&self.nets.wire_nets[j])
                                    || metrics::intersection(p, q, *w).is_none())
                        })
                };
                if !old.iter().all(safe) {
                    continue;
                }
                for horizontal in [true, false] {
                    let [_, elbow, _] = Circuit::route(a, end, horizontal);
                    let edges: Vec<_> = [(a, elbow), (elbow, end)]
                        .into_iter()
                        .filter(|(x, y)| x != y)
                        .collect();
                    if !edges.iter().all(safe)
                        || (!self.non_normal(a, old[0].1) && self.non_normal(a, edges[0].1))
                        || (!self.non_normal(end, old[count - 1].0)
                            && self.non_normal(end, edges.last().unwrap().0))
                    {
                        continue;
                    }
                    let mut trial = Vec::<Edge>::new();
                    for &(x, y) in outside.iter().chain(&edges).chain(tail) {
                        if let Some((p, q)) = trial.last_mut()
                            && *q == x
                            && (p.x == x.x) == (x.x == y.x)
                            && !self.pins.contains_key(&x)
                            && !self.circuit.wires.iter().any(|w| w.contains(x))
                            && !trunk.iter().any(|&(t, u)| Rect::new(t, u).contains(x))
                        {
                            *q = y;
                        } else {
                            trial.push((x, y));
                        }
                    }
                    let next = self.price_leg(&trial);
                    if objective.legal(next)
                        && next.total < best.total
                        && next.crossings <= floor + allowance
                    {
                        best = next;
                        winner = Some(trial);
                    }
                }
            }
            if let Some(next) = winner {
                *path = next;
                score = best;
                floor = floor.min(best.crossings);
                i = i.saturating_sub(2);
            } else {
                i += 1;
            }
        }
    }
}
