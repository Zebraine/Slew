//! Point-to-point guides are planning instructions. Only the resulting wires
//! enter a circuit, and the entire path must succeed before any are applied.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "WaypointData", into = "WaypointData")]
pub enum RouteWaypoint {
    Point(Point),
    /// Vertical corridor at this x coordinate.
    X(i32),
    /// Horizontal corridor at this y coordinate.
    Y(i32),
}

// Keep the public model independent of the compact [x,y], {"x":x}, {"y":y}
// encoding. An externally tagged axis accepts exactly one named coordinate.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum WaypointData {
    Point([i32; 2]),
    Corridor(Axis),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Axis {
    X(i32),
    Y(i32),
}

impl From<WaypointData> for RouteWaypoint {
    fn from(data: WaypointData) -> Self {
        match data {
            WaypointData::Point([x, y]) => Self::Point(Point::new(x, y)),
            WaypointData::Corridor(Axis::X(x)) => Self::X(x),
            WaypointData::Corridor(Axis::Y(y)) => Self::Y(y),
        }
    }
}

impl From<RouteWaypoint> for WaypointData {
    fn from(waypoint: RouteWaypoint) -> Self {
        match waypoint {
            RouteWaypoint::Point(p) => Self::Point([p.x, p.y]),
            RouteWaypoint::X(x) => Self::Corridor(Axis::X(x)),
            RouteWaypoint::Y(y) => Self::Corridor(Axis::Y(y)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RouteMode {
    #[default]
    Guided,
    Direct,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RouteCorner {
    #[default]
    Auto,
    Hv,
    Vh,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RouteGuide {
    pub waypoints: Vec<RouteWaypoint>,
    #[serde(rename = "route_mode")]
    pub mode: RouteMode,
    /// Preferred initial axis per A* leg, or mandatory elbow order in direct mode.
    pub corner: RouteCorner,
}

#[derive(Clone, Copy)]
struct Anchor {
    point: Point,
    waypoint: Option<usize>,
}

impl RouteGuide {
    pub(super) fn validate(
        &self,
        count: usize,
        style: Option<RouteStyle>,
    ) -> Result<(), RouteError> {
        let invalid = |reason, waypoint| RouteError::InvalidGuide {
            reason,
            waypoint,
            point: None,
        };
        if count != 2 {
            return Err(invalid(
                "A route guide requires exactly two endpoints.",
                None,
            ));
        }
        if style == Some(RouteStyle::Tunnel) {
            return Err(invalid(
                "A route guide cannot be used with tunnel style.",
                None,
            ));
        }
        if self.waypoints.len() > 32 {
            return Err(invalid("A route accepts at most 32 waypoints.", Some(32)));
        }
        Ok(())
    }

    fn anchors(&self, start: Point, end: Point) -> Result<Vec<Anchor>, RouteError> {
        use RouteWaypoint::{Point as At, X, Y};
        if !routable(start) || !routable(end) {
            return Err(RouteError::InvalidEndpoint);
        }
        let mut anchors = vec![Anchor {
            point: start,
            waypoint: None,
        }];
        for (i, &waypoint) in self.waypoints.iter().enumerate() {
            let a = anchors.last().unwrap().point;
            let next = self.waypoints.get(i + 1).copied().unwrap_or(At(end));
            let (entry, exit) = match (waypoint, next) {
                (At(p), _) => (p, p),
                (X(x), At(Point { y, .. }) | Y(y)) => (Point::new(x, a.y), Point::new(x, y)),
                (Y(y), At(Point { x, .. }) | X(x)) => (Point::new(a.x, y), Point::new(x, y)),
                (X(_), X(_)) | (Y(_), Y(_)) => {
                    return Err(RouteError::InvalidGuide {
                        reason: "Separate parallel corridors with a point or perpendicular corridor.",
                        waypoint: Some(i + 1),
                        point: None,
                    });
                }
            };
            // Each entry checks the coordinate(s) supplied at this index. The
            // other coordinate of an exit belongs to the next entry or end.
            if !routable(entry) {
                return Err(RouteError::InvalidGuide {
                    reason: "Waypoint coordinates must be multiples of 10 within ±1000000.",
                    waypoint: Some(i),
                    point: Some(entry),
                });
            }
            for point in [entry, exit] {
                if anchors.last().unwrap().point != point {
                    anchors.push(Anchor {
                        point,
                        waypoint: Some(i),
                    });
                }
            }
        }
        if anchors.last().unwrap().point != end {
            anchors.push(Anchor {
                point: end,
                waypoint: None,
            });
        }
        Ok(anchors)
    }
}

impl Layout<'_> {
    pub(super) fn guided(
        &self,
        terminals: &[&Terminal<'_>],
        guide: &RouteGuide,
    ) -> Result<Route, RouteError> {
        let (from, to) = (terminals[0], terminals[1]);
        let anchors = guide.anchors(from.point, to.point)?;
        // Earlier legs are implicitly friendly. They never become search goals.
        let mut leg = search::Leg {
            layout: self,
            source: from.net,
            connected: &BTreeSet::from([to.net]),
            goals: Vec::new(),
        };
        for &Anchor { point, waypoint } in
            anchors.iter().skip(1).take(anchors.len().saturating_sub(2))
        {
            if !leg.can_stop(point) || self.bodies.iter().any(|(_, body)| body.inside(point)) {
                return Err(RouteError::BlockedAt { point, waypoint });
            }
        }

        let mut plan = Route::default();
        for pair in anchors.windows(2) {
            let (a, b) = (pair[0].point, pair[1].point);
            let waypoint = pair[1].waypoint.or(pair[0].waypoint);
            let mut path = match guide.mode {
                RouteMode::Guided => {
                    leg.goals = vec![Rect::new(b, b)];
                    let mut path = leg
                        .path(&BTreeSet::from([a]), Rect::new(a, b), guide.corner)
                        .ok_or(RouteError::BlockedAt { point: b, waypoint })?;
                    // Search reconstructs goal-to-start. Simplify *only* this
                    // leg, so every resolved waypoint remains a fixed endpoint.
                    path.reverse();
                    for edge in &mut path {
                        *edge = (edge.1, edge.0);
                    }
                    self.simplify(&mut path, &plan.wires);
                    path
                }
                RouteMode::Direct => leg
                    .direct(a, b, guide.corner)
                    .map_err(|point| RouteError::BlockedAt { point, waypoint })?,
            };
            plan.wires.append(&mut path);
        }
        // Repeating a guide on a connected pair should not claim existing
        // segments as new batch wires, even if their orientation is reversed.
        let mut seen = BTreeSet::new();
        plan.wires.retain(|&(a, b)| {
            let mut exists = false;
            self.wires.visit(a, |_, wire| {
                exists |= (wire.a == a && wire.b == b) || (wire.a == b && wire.b == a);
            });
            !exists && seen.insert((a.min(b), a.max(b)))
        });
        Ok(plan)
    }
}

impl search::Leg<'_> {
    fn direct(
        &self,
        a: Point,
        b: Point,
        corner: RouteCorner,
    ) -> Result<Vec<(Point, Point)>, Point> {
        let attempt = |horizontal| {
            let [_, elbow, _] = Circuit::route(a, b, horizontal);
            let mut path = Vec::new();
            for (u, v) in [(a, elbow), (elbow, b)] {
                if u != v {
                    self.check_segment(u, v)?;
                    path.push((u, v));
                }
            }
            Ok(path)
        };
        let result = attempt(corner != RouteCorner::Vh);
        if corner == RouteCorner::Auto && a.x != b.x && a.y != b.y && result.is_err() {
            attempt(false).or(result)
        } else {
            result
        }
    }
}
