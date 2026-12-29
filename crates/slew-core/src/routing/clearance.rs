//! Geometry shared by the grid search, direct guides and interactive elbows.
use super::*;

pub(super) fn hugs_body(a: Point, b: Point, body: Rect) -> bool {
    if body.min.x >= body.max.x || body.min.y >= body.max.y {
        return false;
    }
    if a.y == b.y && a.x != b.x {
        (a.y == body.min.y || a.y == body.max.y)
            && a.x.min(b.x) < body.max.x
            && a.x.max(b.x) > body.min.x
    } else {
        a.x == b.x
            && a.y != b.y
            && (a.x == body.min.x || a.x == body.max.x)
            && a.y.min(b.y) < body.max.y
            && a.y.max(b.y) > body.min.y
    }
}

pub(super) fn blocks_body(a: Point, b: Point, body: Rect, owns: impl Fn(Point) -> bool) -> bool {
    let edge = Rect::new(a, b);
    if edge.max.x <= body.min.x
        || edge.min.x >= body.max.x
        || edge.max.y <= body.min.y
        || edge.min.y >= body.max.y
    {
        return false;
    }
    // Allow exits through padding around a component's own terminal (e.g. a splitter).
    match (body.inside(a), body.inside(b)) {
        (true, false) => !owns(a),
        (false, true) => !owns(b),
        _ => true,
    }
}

fn outward(side: Facing, p: Point, q: Point) -> bool {
    let delta = q - p;
    Point::new(delta.x.signum(), delta.y.signum()) == side.transform(Point::new(1, 0))
}

impl Layout<'_> {
    pub(super) fn non_normal(&self, p: Point, q: Point) -> bool {
        self.normals
            .get(&p)
            .is_some_and(|&side| !outward(side, p, q))
    }

    pub(super) fn hugging_bodies(&self, a: Point, b: Point) -> impl Iterator<Item = usize> {
        self.body_candidates(Rect::new(a, b))
            .filter(move |&i| hugs_body(a, b, self.bodies[i].1))
    }

    pub(super) fn hugs_any_body(&self, a: Point, b: Point) -> bool {
        self.hugging_bodies(a, b).next().is_some()
    }

    pub(super) fn preferred_horizontal(&self, a: Point, b: Point) -> bool {
        let score = |horizontal| {
            let [_, e, _] = Circuit::route(a, b, horizontal);
            (
                self.hugs_any_body(a, e) || self.hugs_any_body(e, b),
                self.non_normal(a, e),
                self.non_normal(b, e),
            )
        };
        score(true) <= score(false)
    }
}

impl Circuit {
    /// Pick the clearer of the two interactive elbows without building a netlist.
    /// Interior obstructions take precedence over outlines, then port directions.
    pub fn preferred_route_horizontal(&self, a: Point, b: Point) -> bool {
        if a.x == b.x || a.y == b.y {
            return true;
        }
        let mut scores = [(0, 0, false, false); 2];
        let area = Rect::new(a, b);
        for c in &self.components {
            let body = Rect::body(c);
            if !body.touches(area) {
                continue;
            }
            let ports = std::cell::LazyCell::new(|| c.ports());
            let side = |p| {
                if !body.contains(p) {
                    return None;
                }
                c.port_side(ports.iter().position(|&q| p == q)?)
            };
            let (start, end) = (side(a), side(b));
            for (score, horizontal) in scores.iter_mut().zip([true, false]) {
                let [_, e, _] = Self::route(a, b, horizontal);
                for (u, v) in [(a, e), (e, b)] {
                    score.0 += i32::from(blocks_body(u, v, body, |p| ports.contains(&p)));
                    score.1 += i32::from(hugs_body(u, v, body));
                }
                score.2 |= start.is_some_and(|s| !outward(s, a, e));
                score.3 |= end.is_some_and(|s| !outward(s, b, e));
            }
        }
        scores[0] <= scores[1]
    }
}

/// Keep the first two outward cells of an unfinished dense bank free,
/// including during shortcut simplification and tunnel stub placement.
pub(super) struct Escape {
    pub job: usize,
    pub net: usize,
    component: Id,
    area: Rect,
}

impl Escape {
    pub fn dense(job: usize, t: &Terminal<'_>) -> Option<Self> {
        let c = t.component;
        let side = c.port_side(t.index)?;
        let step = side.transform(Point::new(GRID, 0));
        if !c.ports().iter().enumerate().any(|(i, &p)| {
            i != t.index
                && p != t.point
                && ((step.x == 0 && p.y == t.point.y) || (step.y == 0 && p.x == t.point.x))
                && metrics::length(p, t.point) <= 20
                && c.port_side(i) == Some(side)
        }) {
            return None;
        }
        let start = t.point + step;
        Some(Self {
            job,
            net: t.net,
            component: c.id,
            area: Rect::new(start, start + step),
        })
    }

    pub fn reserve(&self, layout: &mut Layout<'_>, terminals: &[&Terminal<'_>]) {
        if !terminals.iter().any(|t| self.area.contains(t.point)) {
            layout
                .keepout_index
                .insert(layout.keepouts.len(), self.area);
            layout
                .keepouts
                .push((self.area, "port_escape", Some(self.component)));
        }
    }
}
