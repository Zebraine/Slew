use super::*;
use crate::Wire;

type Edge = (Point, Point);

impl Layout<'_> {
    /// Only edit the new leg before any later branches can tap its interior.
    /// Never remove an attachment to an older wire, terminal or branch.
    pub(super) fn simplify(&self, path: &mut Vec<Edge>, trunk: &[Edge]) {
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
                path.splice(i..i + 3, edges);
            }
            i = i.saturating_sub(2);
        }
    }
}
