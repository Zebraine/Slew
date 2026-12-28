//! Exact geometry. No leg may be replaced by a detour.
use super::*;

pub const MAX_SEGMENTS: usize = 256;

#[derive(Debug)]
pub struct GeometryError {
    pub index: usize,
    pub reason: &'static str,
}

/// Expand only explicitly requested elbows. Even raw edits require real,
/// bounded segments and valid grid coordinates.
pub fn polyline(
    points: &[Point],
    corner: RouteCorner,
    raw: bool,
) -> Result<Vec<(Point, Point)>, GeometryError> {
    if !(2..=MAX_SEGMENTS + 1).contains(&points.len()) {
        return Err(GeometryError {
            index: points.len().min(MAX_SEGMENTS + 1),
            reason: "point_count",
        });
    }
    let mut segments: Vec<(Point, Point)> = vec![];
    for (index, &p) in points.iter().enumerate() {
        let invalid = |reason| GeometryError { index, reason };
        if !routable(p) {
            return Err(invalid("off_grid"));
        }
        if index == 0 {
            continue;
        }
        let prev = points[index - 1];
        if p == prev {
            return Err(invalid("zero_length"));
        }
        if prev.x != p.x && prev.y != p.y && corner == RouteCorner::Auto {
            return Err(invalid("missing_corner"));
        }
        let [_, elbow, _] = Circuit::route(prev, p, corner == RouteCorner::Hv);
        for (a, b) in [(prev, elbow), (elbow, p)] {
            if a == b {
                continue;
            }
            if segments.len() >= MAX_SEGMENTS {
                return Err(invalid("segment_limit"));
            }
            if !raw {
                for (i, &(u, v)) in segments.iter().enumerate() {
                    if i + 1 == segments.len() {
                        if Rect::new(a, b).contains(u) || Rect::new(u, v).contains(b) {
                            return Err(invalid("reversal"));
                        }
                    } else if Rect::new(u, v).touches(Rect::new(a, b)) {
                        return Err(invalid("self_contact"));
                    }
                }
            }
            segments.push((a, b));
        }
    }
    Ok(segments)
}

/// Authorizations are point-local and refer to the supplied topology.
/// Scan sparse segment intersections so cost does not scale with wire length.
pub fn check_polyline(
    c: &Circuit,
    nets: &Connectivity<'_>,
    segments: &[(Point, Point)],
    allowed: &BTreeSet<(Point, usize)>,
    stops: &BTreeSet<Point>,
) -> Result<(), (usize, Box<Blocker>)> {
    let layout = Layout::new(c, nets);
    let connected = BTreeSet::new();
    let leg = search::Leg {
        layout: &layout,
        source: usize::MAX,
        connected: &connected,
        goals: vec![],
    };
    for (index, &(a, b)) in segments.iter().enumerate() {
        let edge = Rect::new(a, b);
        let blocked = |at| (index, Box::new(leg.blocker(a, b, at, true)));
        // A port inside its own padding may clear that padding in one grid
        // step. Check both exits as the router does, even on a long segment.
        let step = Point::new((b.x - a.x).signum() * GRID, (b.y - a.y).signum() * GRID);
        if let Some(i) = [(a, a + step), (b, b - step), (a, b)]
            .into_iter()
            .find_map(|(u, v)| layout.blocking_bodies(u, v).next())
        {
            let (id, body) = layout.bodies[i];
            let mut e = blocked(body.nearest(a));
            e.1.component = Some(id);
            e.1.wire = None;
            e.1.foreign_net = None;
            e.1.reason = "body";
            e.1.bounds = Some((body.min, body.max));
            return Err(e);
        }
        for t in &nets.terminals {
            if edge.contains(t.point) && !allowed.contains(&(t.point, t.net)) {
                return Err(blocked(t.point));
            }
        }
        for (w, &net) in c.wires.iter().zip(&nets.wire_nets) {
            let other = Rect::new(w.a, w.b);
            if !edge.touches(other) {
                continue;
            }
            let at = edge.nearest(other.min);
            let overlap = at != edge.nearest(other.max);
            let contact = at == a
                || at == b
                || at == w.a
                || at == w.b
                || stops.contains(&at)
                || layout.pins.contains_key(&at)
                || allowed.iter().any(|&(p, _)| p == at);
            if overlap || (contact && !allowed.contains(&(at, net))) {
                let mut e = blocked(at);
                e.1.wire = Some(w.id);
                e.1.bounds = Some((w.a, w.b));
                e.1.foreign_net = Some(net);
                e.1.component = None;
                if overlap {
                    e.1.reason = "overlap";
                }
                return Err(e);
            }
        }
    }
    Ok(())
}
