//! Guides are planning instructions. Only the resulting wires enter a circuit,
//! and the entire plan must succeed before any are applied.
mod taps;
pub use taps::verify_taps;
mod trunk;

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

/// A shared corridor trimmed to its taps, or an ordered, fixed-ended spine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "TrunkData", into = "TrunkData")]
pub enum RouteTrunk {
    X(i32),
    Y(i32),
    Polyline(Vec<Point>),
}

type WaypointData = GuideData<[i32; 2]>;
type TrunkData = GuideData<Vec<[i32; 2]>>;

// An externally tagged axis accepts exactly one named coordinate.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum GuideData<T> {
    Coordinates(T),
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
            WaypointData::Coordinates([x, y]) => Self::Point(Point::new(x, y)),
            WaypointData::Corridor(Axis::X(x)) => Self::X(x),
            WaypointData::Corridor(Axis::Y(y)) => Self::Y(y),
        }
    }
}

impl From<RouteWaypoint> for WaypointData {
    fn from(waypoint: RouteWaypoint) -> Self {
        match waypoint {
            RouteWaypoint::Point(p) => Self::Coordinates([p.x, p.y]),
            RouteWaypoint::X(x) => Self::Corridor(Axis::X(x)),
            RouteWaypoint::Y(y) => Self::Corridor(Axis::Y(y)),
        }
    }
}

impl From<TrunkData> for RouteTrunk {
    fn from(data: TrunkData) -> Self {
        match data {
            TrunkData::Coordinates(points) => {
                Self::Polyline(points.into_iter().map(|[x, y]| Point::new(x, y)).collect())
            }
            TrunkData::Corridor(Axis::X(x)) => Self::X(x),
            TrunkData::Corridor(Axis::Y(y)) => Self::Y(y),
        }
    }
}

impl From<RouteTrunk> for TrunkData {
    fn from(trunk: RouteTrunk) -> Self {
        match trunk {
            RouteTrunk::Polyline(points) => {
                Self::Coordinates(points.into_iter().map(|p| [p.x, p.y]).collect())
            }
            RouteTrunk::X(x) => Self::Corridor(Axis::X(x)),
            RouteTrunk::Y(y) => Self::Corridor(Axis::Y(y)),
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trunk: Option<RouteTrunk>,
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
    /// Check the guide without searching for a route or inspecting obstacles.
    pub fn check(&self, count: usize) -> Result<(), RouteError> {
        self.validate(count, None)?;
        self.anchors(Point::ZERO, Point::ZERO)?;
        Ok(())
    }

    pub(super) fn validate(
        &self,
        count: usize,
        style: Option<RouteStyle>,
    ) -> Result<(), RouteError> {
        let invalid = |reason, waypoint| RouteError::InvalidGuide {
            off_grid: false,
            reason,
            waypoint,
            point: None,
        };
        if self.trunk.is_none() && count != 2 {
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
        if let Some(trunk) = &self.trunk {
            if !self.waypoints.is_empty() {
                return Err(invalid("A trunk cannot be combined with waypoints.", None));
            }
            return trunk.validate();
        }
        if self.waypoints.len() > 32 {
            return Err(invalid("A route accepts at most 32 waypoints.", Some(32)));
        }
        Ok(())
    }

    fn anchors(&self, start: Point, end: Point) -> Result<Vec<Anchor>, RouteError> {
        use RouteWaypoint::{Point as At, X, Y};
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
                        off_grid: false,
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
                    off_grid: true,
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
    pub(super) fn constrained(
        &self,
        terminals: &[&Terminal<'_>],
        guide: Option<&RouteGuide>,
        constraints: &RouteConstraints,
    ) -> Result<Route, RouteError> {
        if !constraints.approach.is_empty()
            && !matches!(
                guide.and_then(|g| g.trunk.as_ref()),
                Some(RouteTrunk::X(_) | RouteTrunk::Y(_))
            )
        {
            return Err(RouteError::InvalidGuide {
                off_grid: false,
                reason: "A root approach needs an axis corridor.",
                waypoint: None,
                point: None,
            });
        }
        if constraints.taps.is_empty() && guide.is_none() {
            return self.tree_from(terminals, true);
        }
        if terminals.len() < 2 {
            return Err(RouteError::InvalidEndpoint);
        }
        let default = RouteGuide::default();
        self.guided_with(terminals, guide.unwrap_or(&default), Some(constraints))
    }
    pub(super) fn guided(
        &self,
        terminals: &[&Terminal<'_>],
        guide: &RouteGuide,
    ) -> Result<Route, RouteError> {
        self.guided_with(terminals, guide, None)
    }

    fn guided_with(
        &self,
        terminals: &[&Terminal<'_>],
        guide: &RouteGuide,
        exact: Option<&RouteConstraints>,
    ) -> Result<Route, RouteError> {
        if let Some(t) = terminals.iter().find(|t| !routable(t.point)) {
            return Err(RouteError::OffGrid {
                port: (t.component.id, t.index),
                point: t.point,
            });
        }
        let requested = terminals.iter().map(|t| t.net).collect();
        let mut leg = search::Leg {
            layout: self,
            source: terminals[0].net,
            connected: &requested,
            goals: Vec::new(),
        };
        let taps = exact.map_or(&[][..], |c| c.taps.as_slice());
        if taps.len() >= terminals.len()
            || taps.iter().any(|(port, at)| {
                !routable(*at)
                    || !terminals[1..]
                        .iter()
                        .any(|t| (t.component.id, t.index) == *port)
            })
        {
            return Err(RouteError::InvalidEndpoint);
        }
        let mut plan = if let Some(trunk) = &guide.trunk {
            leg.trunk(terminals, trunk, guide, exact)?
        } else if !taps.is_empty() {
            if !guide.waypoints.is_empty() {
                return Err(RouteError::InvalidGuide {
                    off_grid: false,
                    reason: "Select taps or waypoints.",
                    waypoint: None,
                    point: None,
                });
            }
            // Reach the chosen junctions in caller order, then attach each specified branch
            // from its exact terminal. The remaining terminals can join the built spine.
            let mut anchors = vec![Anchor {
                point: terminals[0].point,
                waypoint: None,
            }];
            anchors.extend(taps.iter().map(|&(_, point)| Anchor {
                point,
                waypoint: None,
            }));
            for (i, stop) in anchors.iter().skip(1).enumerate() {
                let (port, at) = taps[i];
                leg.check_stops(std::iter::once(stop))
                    .map_err(|e| e.at_tap(i, port, at))?;
            }
            let mut spine = leg.follow(&anchors, guide)?;
            spine.spine = spine.wires.clone();
            let mut branches = vec![];
            let mut paths = vec![];
            for t in &terminals[1..] {
                leg.source = t.net;
                let port = (t.component.id, t.index);
                if let Some(index) = taps.iter().position(|(p, _)| *p == port) {
                    let at = taps[index].1;
                    leg.goals = spine.spine.iter().map(|&(a, b)| Rect::new(a, b)).collect();
                    leg.pinned(t.point, at, guide, &mut paths, &mut branches)
                        .map_err(|e| e.at_tap(index, port, at))?;
                } else {
                    let mut window = Rect::new(t.point, terminals[0].point);
                    leg.goals = vec![Rect::new(terminals[0].point, terminals[0].point)];
                    for &(a, b) in spine.wires.iter().chain(&paths) {
                        window.extend(a);
                        window.extend(b);
                        leg.goals.push(Rect::new(a, b));
                    }
                    let branch = leg
                        .guided_path(
                            &BTreeSet::from([t.point]),
                            window,
                            guide.corner,
                            &spine.wires,
                            None,
                        )
                        .map_err(|mut f| {
                            f.start = Some(t.point);
                            RouteError::SearchFailed(f)
                        })?;
                    paths.extend(branch);
                }
            }
            spine.wires.extend(paths);
            leg.finish_taps(terminals, exact.unwrap(), guide, &mut spine, branches)?;
            spine
        } else {
            let anchors = guide.anchors(terminals[0].point, terminals[1].point)?;
            leg.check_stops(anchors.iter().skip(1).take(anchors.len().saturating_sub(2)))?;
            leg.follow(&anchors, guide)?
        };
        // Repeating a guide should not claim existing segments as new batch
        // wires, even if their orientation is reversed.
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
    fn check_stops<'a>(&self, stops: impl Iterator<Item = &'a Anchor>) -> Result<(), RouteError> {
        for &Anchor { point, waypoint } in stops {
            if !self.can_stop(point)
                || self
                    .layout
                    .body_candidates(Rect::new(point, point))
                    .any(|i| self.layout.bodies[i].1.inside(point))
            {
                let blocker = Box::new(self.blocker(point, point, point, true));
                let mut attempts = self.layout.attempts.borrow_mut();
                attempts.record("stop", (point, point), 0, Some(blocker.reason));
                attempts.reject(&blocker);
                return Err(RouteError::BlockedAt { blocker, waypoint });
            }
        }
        Ok(())
    }

    fn follow(&mut self, anchors: &[Anchor], guide: &RouteGuide) -> Result<Route, RouteError> {
        let mut plan = Route::default();
        for pair in anchors.windows(2) {
            let (a, b) = (pair[0].point, pair[1].point);
            if a == b {
                continue;
            }
            let waypoint = pair[1].waypoint.or(pair[0].waypoint);
            // A parallel run to an existing connection or an aligned pinned spine
            // must reach its exact anchors. A dogleg can double back onto the next
            // leg or attach a branch before its selected tap.
            let fixed = self.connected.len() == 1
                || (guide.trunk.is_none() && guide.waypoints.is_empty() && anchors.len() > 2);
            if fixed
                && guide.mode == RouteMode::Guided
                && (a.x == b.x || a.y == b.y)
                && self.check_segment(a, b).is_ok()
            {
                plan.wires.push((a, b));
                continue;
            }
            let mut path = match guide.mode {
                RouteMode::Guided => {
                    self.goals = vec![Rect::new(b, b)];
                    self.guided_path(
                        &BTreeSet::from([a]),
                        Rect::new(a, b),
                        guide.corner,
                        &plan.wires,
                        None,
                    )
                    .map_err(|mut f| {
                        f.start = Some(a);
                        f.destination = Some(b);
                        f.waypoint = waypoint;
                        RouteError::SearchFailed(f)
                    })?
                }
                RouteMode::Direct => {
                    self.direct(a, b, guide.corner)
                        .map_err(|blocker| RouteError::BlockedAt {
                            blocker: Box::new(blocker),
                            waypoint,
                        })?
                }
            };
            plan.wires.append(&mut path);
        }
        Ok(plan)
    }

    fn guided_path(
        &self,
        starts: &BTreeSet<Point>,
        window: Rect,
        corner: RouteCorner,
        protected: &[(Point, Point)],
        preferred: Option<Rect>,
    ) -> Result<Vec<(Point, Point)>, Box<SearchFailure>> {
        // Search reconstructs goal-to-start. Simplify only this leg so every
        // resolved waypoint remains a fixed endpoint.
        let mut path = self.path(starts, window, corner, preferred)?;
        path.reverse();
        for edge in &mut path {
            *edge = (edge.1, edge.0);
        }
        if self.layout.objective.is_none() {
            self.layout.simplify(&mut path, protected);
        }
        Ok(path)
    }

    fn direct(
        &self,
        a: Point,
        b: Point,
        corner: RouteCorner,
    ) -> Result<Vec<(Point, Point)>, Blocker> {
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
        let horizontal = match corner {
            RouteCorner::Hv => true,
            RouteCorner::Vh => false,
            RouteCorner::Auto => self.layout.preferred_horizontal(a, b),
        };
        let result = attempt(horizontal);
        if corner == RouteCorner::Auto && a.x != b.x && a.y != b.y && result.is_err() {
            attempt(!horizontal).or(result)
        } else {
            result
        }
    }
}
