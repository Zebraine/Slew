use super::*;

impl RouteTrunk {
    pub(super) fn validate(&self) -> Result<(), RouteError> {
        let invalid = |reason, waypoint| RouteError::InvalidGuide {
            off_grid: false,
            reason,
            waypoint,
            point: None,
        };
        let off_grid = |waypoint, point| RouteError::InvalidGuide {
            off_grid: true,
            reason: "Trunk coordinates must be multiples of 10 within ±1000000.",
            waypoint,
            point,
        };
        match self {
            Self::X(v) | Self::Y(v) => {
                if !routable(Point::new(*v, 0)) {
                    return Err(off_grid(None, None));
                }
            }
            Self::Polyline(points) => {
                if !(2..=32).contains(&points.len()) {
                    return Err(invalid(
                        "A trunk polyline requires 2 to 32 points.",
                        (points.len() > 32).then_some(32),
                    ));
                }
                for (i, &point) in points.iter().enumerate() {
                    if !routable(point) {
                        return Err(off_grid(Some(i), Some(point)));
                    }
                }
                if points.iter().all(|&p| p == points[0]) {
                    return Err(invalid(
                        "A trunk polyline requires at least two distinct points.",
                        None,
                    ));
                }
            }
        }
        Ok(())
    }
}

impl search::Leg<'_> {
    pub(super) fn trunk(
        &mut self,
        terminals: &[&Terminal<'_>],
        trunk: &RouteTrunk,
        guide: &RouteGuide,
        exact: Option<&RouteConstraints>,
    ) -> Result<Route, RouteError> {
        // A polyline fixes its own extent. For a corridor, route taps to the
        // line first so a detour can move either outer junction in or out.
        let mut spine = Route::default();
        self.goals = match trunk {
            RouteTrunk::X(x) => vec![Rect::new(
                Point::new(*x, -1_000_000),
                Point::new(*x, 1_000_000),
            )],
            RouteTrunk::Y(y) => vec![Rect::new(
                Point::new(-1_000_000, *y),
                Point::new(1_000_000, *y),
            )],
            RouteTrunk::Polyline(points) => {
                let anchors: Vec<_> = points
                    .iter()
                    .enumerate()
                    .map(|(i, &point)| Anchor {
                        point,
                        waypoint: Some(i),
                    })
                    .collect();
                self.check_stops(anchors.iter())?;
                spine = self.follow(&anchors, guide)?;
                spine.wires.iter().map(|&(a, b)| Rect::new(a, b)).collect()
            }
        };

        let corridor = !matches!(trunk, RouteTrunk::Polyline(_));
        let preferred = if corridor {
            let line = self.goals[0];
            let first = line.nearest(terminals[0].point);
            let mut span = Rect::new(first, first);
            for t in terminals {
                span.extend(line.nearest(t.point));
            }
            (span.min != span.max).then_some(span)
        } else {
            None
        };
        let mut junctions = BTreeSet::new();
        let mut taps = Vec::new();
        let mut branches = vec![];
        let fixed = exact.map_or(&[][..], |c| c.taps.as_slice());
        for (i, terminal) in terminals.iter().enumerate() {
            self.source = terminal.net;
            let port = (terminal.component.id, terminal.index);
            let path = if let Some(constraints) = exact.filter(|c| !c.approach.is_empty() && i == 0)
            {
                let approach = RouteGuide {
                    waypoints: constraints.approach.clone(),
                    trunk: None,
                    ..guide.clone()
                };
                approach.validate(2, None)?;
                let anchors =
                    approach.anchors(terminal.point, self.goals[0].nearest(terminal.point))?;
                self.check_stops(anchors.iter().skip(1))?;
                let goals = std::mem::take(&mut self.goals);
                let path = self.follow(&anchors, &approach)?;
                self.goals = goals;
                path.wires
            } else if let Some(index) = fixed.iter().position(|(p, _)| *p == port) {
                let at = fixed[index].1;
                let failure = |e: RouteError| e.at_tap(index, port, at);
                if !self.goals.iter().any(|g| g.contains(at)) {
                    return Err(failure(RouteError::InvalidGuide {
                        off_grid: false,
                        reason: "Tap must be on the resolved trunk.",
                        waypoint: None,
                        point: Some(at),
                    }));
                }
                let end = Anchor {
                    point: at,
                    waypoint: None,
                };
                self.check_stops([&end].into_iter()).map_err(failure)?;
                self.pinned(terminal.point, at, guide, &mut taps, &mut branches)
                    .map_err(failure)?;
                junctions.insert(at);
                continue;
            } else {
                self.tap(
                    terminal.point,
                    guide,
                    &spine.wires,
                    preferred,
                    exact.is_some(),
                )?
            };
            junctions.insert(path.last().map_or(terminal.point, |edge| edge.1));
            taps.extend(path);
        }
        if corridor && junctions.len() > 1 {
            spine.wires = self.corridor(&junctions, guide)?;
        }
        let detoured = corridor && spine.wires.len() > 1;
        if !fixed.is_empty() {
            spine.spine = spine.wires.clone();
        }
        spine.wires.extend(taps);
        if !fixed.is_empty() {
            self.finish_taps(terminals, exact.unwrap(), guide, &mut spine, branches)?;
        }
        if detoured && fixed.is_empty() {
            for point in junctions {
                if !exact.is_some_and(|c| c.taps.iter().any(|t| t.1 == point)) {
                    self.trim_return(&mut spine.wires, point);
                }
            }
        }
        Ok(spine)
    }

    // An elbow along the trunk would join at the elbow instead of at the
    // selected point. Try both legal elbows before invoking bounded search.
    pub(super) fn exact_branch(
        &mut self,
        start: Point,
        at: Point,
        guide: &RouteGuide,
    ) -> Result<Vec<(Point, Point)>, RouteError> {
        let valid = |path: &[(Point, Point)], goals: &[Rect]| {
            path.iter().all(|&(a, b)| {
                let leg = Rect::new(a, b);
                goals.iter().all(|g| {
                    // An interior-to-interior crossing has no electrical contact.
                    // Existing contacts and other branches are checked on the full plan.
                    !(g.contains(a) || g.contains(b) || leg.contains(g.min) || leg.contains(g.max))
                        || (leg.min.x.max(g.min.x) == at.x
                            && leg.max.x.min(g.max.x) == at.x
                            && leg.min.y.max(g.min.y) == at.y
                            && leg.max.y.min(g.max.y) == at.y)
                })
            })
        };
        let mut corners = [RouteCorner::Hv, RouteCorner::Vh];
        if guide.corner == RouteCorner::Auto && !self.layout.preferred_horizontal(start, at) {
            corners.reverse();
        }
        for corner in corners {
            if guide.mode == RouteMode::Direct
                && !matches!(guide.corner, RouteCorner::Auto)
                && guide.corner != corner
            {
                continue;
            }
            if let Ok(path) = self.direct(start, at, corner)
                && valid(&path, &self.goals)
            {
                return Ok(path);
            }
        }
        let goals = std::mem::take(&mut self.goals);
        let anchors = [start, at].map(|point| Anchor {
            point,
            waypoint: None,
        });
        // Let the assembled graph identify any alternate contact. The
        // requested tap is not a witness for a bypass elsewhere on the spine.
        let branch = self.follow(&anchors, guide);
        self.goals = goals;
        branch.map(|plan| plan.wires)
    }

    fn tap(
        &self,
        start: Point,
        guide: &RouteGuide,
        spine: &[(Point, Point)],
        preferred: Option<Rect>,
        exact: bool,
    ) -> Result<Vec<(Point, Point)>, RouteError> {
        let target = self
            .goals
            .iter()
            .map(|goal| goal.nearest(start))
            .min_by_key(|&p| (metrics::length(p, start), p))
            .expect("nonempty trunk");
        match self.direct(start, target, guide.corner) {
            Ok(path)
                if guide.mode == RouteMode::Direct
                    || self.connected.len() == 1
                    || !path.iter().any(|&(a, b)| self.layout.hugs_any_body(a, b)) =>
            {
                return Ok(path);
            }
            Err(point) if guide.mode == RouteMode::Direct => {
                return Err(RouteError::BlockedAt {
                    blocker: Box::new(point),
                    waypoint: None,
                });
            }
            _ => {}
        }
        let starts = if exact {
            BTreeSet::from([start])
        } else {
            self.starts()
        };
        let mut window = Rect::new(start, target);
        for &p in &starts {
            window.extend(p);
        }
        self.guided_path(&starts, window, guide.corner, spine, preferred)
            .map_err(|mut f| {
                f.start = Some(start);
                RouteError::SearchFailed(f)
            })
    }

    fn corridor(
        &mut self,
        junctions: &BTreeSet<Point>,
        guide: &RouteGuide,
    ) -> Result<Vec<(Point, Point)>, RouteError> {
        let a = *junctions.first().unwrap();
        let b = *junctions.last().unwrap();
        match self.check_segment(a, b) {
            Ok(()) if guide.mode == RouteMode::Direct || !self.layout.hugs_any_body(a, b) => {
                return Ok(vec![(a, b)]);
            }
            Ok(()) => {}
            Err(point) if guide.mode == RouteMode::Direct => {
                return Err(RouteError::BlockedAt {
                    blocker: Box::new(point),
                    waypoint: None,
                });
            }
            Err(_) => {}
        }

        // Keep every clear interval straight even when crossing penalties
        // would otherwise encourage a longer detour.
        let mut spine = Vec::new();
        let mut previous = a;
        for &next in junctions.iter().skip(1) {
            if self.check_segment(previous, next).is_err()
                || self.layout.hugs_any_body(previous, next)
            {
                self.goals = vec![Rect::new(next, next)];
                let path = self
                    .guided_path(
                        &BTreeSet::from([previous]),
                        Rect::new(previous, next),
                        guide.corner,
                        &spine,
                        None,
                    )
                    .map_err(|mut f| {
                        f.start = Some(previous);
                        f.destination = Some(next);
                        RouteError::SearchFailed(f)
                    })?;
                spine.extend(path);
            } else {
                spine.push((previous, next));
            }
            previous = next;
        }
        Ok(spine)
    }

    // A detour can leave a junction by doubling back along its tap. If the
    // junction has only one incident direction, stop at the first actual turn
    // instead of leaving a spur after collinear wires are normalized.
    fn trim_return(&self, wires: &mut Vec<(Point, Point)>, point: Point) {
        let mut fixed = self.layout.pins.contains_key(&point);
        self.layout.wires.visit(point, |_, _| fixed = true);
        if fixed {
            return;
        }
        let Some(turn) = wires
            .iter()
            .filter(|&&(a, b)| a == point || b == point)
            .map(|&(a, b)| if a == point { b } else { a })
            .min_by_key(|&p| metrics::length(p, point))
        else {
            return;
        };
        if wires.iter().any(|&(a, b)| {
            let segment = Rect::new(a, b);
            segment.contains(point) && ((point != a && point != b) || !segment.contains(turn))
        }) {
            return;
        }
        wires.retain_mut(|(a, b)| {
            if *a == point {
                *a = turn;
            }
            if *b == point {
                *b = turn;
            }
            a != b
        });
    }
}
