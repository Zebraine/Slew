//! Ordered columns use intervals of feasible anchors. Reserve space backwards
//! from locked rows and columns, then jump past occupied rectangles forwards.
use super::*;

type Limit = Option<(i32, Id)>;

fn floor(v: i32) -> i32 {
    v.div_euclid(GRID) * GRID
}

fn local(p: &Component) -> Bounds {
    let (a, b) = p.grid_bounds();
    (a - p.position, b - p.position)
}

fn earlier(a: Limit, b: Limit) -> Limit {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        _ => a.or(b),
    }
}

#[derive(Clone, Copy, Default)]
struct Trial {
    obstacle: Option<Id>,
    fallback: Option<&'static str>,
    target: Option<Port>,
    offset: Option<i32>,
}

pub(super) struct Solver<'a> {
    cfg: &'a LayoutConfig,
    parts: &'a Parts<'a>,
    rules: &'a Rules,
    pub placements: BTreeMap<Id, Placement>,
    pub probes: usize,
}

impl<'a> Solver<'a> {
    pub fn new(cfg: &'a LayoutConfig, parts: &'a Parts, rules: &'a Rules) -> Self {
        Self {
            cfg,
            parts,
            rules,
            placements: BTreeMap::new(),
            probes: 0,
        }
    }

    fn conflict(
        &self,
        id: Id,
        other: Option<Id>,
        bounds: Bounds,
        axis: &'static str,
        path: &str,
        message: &'static str,
    ) -> Box<LayoutError> {
        let mut e = self.rules.error(path, message, &[id]);
        e.axes = if axis == "both" {
            vec!["x", "y"]
        } else {
            vec![axis]
        };
        e.bounds.push(bounds);
        if let Some(other) = other.filter(|&other| other != id) {
            e.component_ids.push(other);
            e.selector_paths
                .extend(self.rules.0[&other].paths.iter().cloned());
            e.bounds.push(
                self.placements
                    .get(&other)
                    .map_or_else(|| self.parts[&other].grid_bounds(), |p| p.bounds),
            );
        }
        e.probes = self.probes;
        e
    }

    fn collision(&mut self, id: Id, bounds: Bounds) -> Result<Option<(Id, Bounds)>> {
        for (&other, p) in &self.placements {
            if self.probes == SEARCH_LIMIT {
                return Err(self.conflict(
                    id,
                    Some(other),
                    bounds,
                    "both",
                    self.rules.0[&id].path("x"),
                    "Layout obstacle search limit reached.",
                ));
            }
            self.probes += 1;
            if overlaps(p.bounds, bounds) {
                return Ok(Some((other, p.bounds)));
            }
        }
        Ok(None)
    }

    // All callers have checked collisions. No document mutation until solve succeeds.
    fn reserve(
        &mut self,
        id: Id,
        position: Point,
        facing: Facing,
        bounds: Bounds,
        reason: &'static str,
        trial: Trial,
    ) -> Result<()> {
        let r = &self.rules.0[&id];
        let fixed = r.pinned || r.keep;
        let lock_x = fixed || r.x.is_some();
        let lock_y = fixed || r.y.is_some();
        let original = self.parts[&id];
        for (axis, locked, at, old, min, max) in [
            (
                "x",
                lock_x,
                position.x,
                original.position.x,
                bounds.0.x,
                bounds.1.x,
            ),
            (
                "y",
                lock_y,
                position.y,
                original.position.y,
                bounds.0.y,
                bounds.1.y,
            ),
        ] {
            if (locked && old != at)
                || (!r.keep && at % GRID != 0)
                || !(-COORD_LIMIT..=COORD_LIMIT).contains(&at)
                || min < -COORD_LIMIT
                || max > COORD_LIMIT
            {
                return Err(self.conflict(
                    id,
                    trial.obstacle,
                    bounds,
                    axis,
                    r.path(axis),
                    "No grid anchor within layout limits.",
                ));
            }
        }
        self.placements.insert(
            id,
            Placement {
                position,
                facing,
                bounds,
                reason,
                pinned: r.pinned,
                lock_x,
                lock_y,
                keep_facing: fixed || r.facing,
                selector_paths: r.paths.clone(),
                obstacle: trial.obstacle,
                fallback_reason: trial.fallback,
                nearby_offset: trial.offset,
                nearby_target: trial.target,
            },
        );
        Ok(())
    }

    /// Reserve a full row for each intervening body before the next fixed Y.
    fn rows(&self, column: &[Id]) -> (Limit, Vec<Limit>) {
        let mut limits = vec![None; column.len()];
        let mut next: Limit = None;
        for (i, &id) in column.iter().enumerate().rev() {
            let p = self.parts[&id];
            let (a, b) = local(p);
            limits[i] = next;
            if self.rules.0[&id].y.is_some() {
                next = Some((p.position.y + a.y, id));
            } else if let Some((top, owner)) = next {
                next = Some((floor(top) - self.cfg.row_gap - ceil(b.y) + a.y, owner));
            }
            if next.is_some_and(|(n, _)| n < -COORD_LIMIT) {
                break;
            }
        }
        (next, limits)
    }

    /// Empty logical levels have no width. The auxiliary lane for nearby
    /// sources keeps room for deterministic fallback after consumer placement.
    fn bands(&self, columns: &[Vec<Id>], lane: i32) -> (Limit, Vec<Limit>) {
        let mut limits = vec![None; columns.len()];
        let mut next: Limit = None;
        for (i, col) in columns.iter().enumerate().rev() {
            limits[i] = next;
            let mut width = if i == 1 { lane } else { 0 };
            if col.is_empty() && width == 0 {
                continue;
            }
            let mut locked = None;
            for &id in col {
                let p = self.parts[&id];
                if self.rules.0[&id].x.is_some() {
                    locked = earlier(locked, Some((p.grid_bounds().0.x, id)));
                } else {
                    let (a, b) = local(p);
                    width = width.max(ceil(-a.x) + b.x);
                }
            }
            next = earlier(
                locked,
                next.map(|(x, id)| (floor(x) - self.cfg.column_gap - ceil(width), id)),
            );
            if next.is_some_and(|(n, _)| n < -COORD_LIMIT) {
                break;
            }
        }
        (next, limits)
    }

    fn place(
        &mut self,
        id: Id,
        start: Point,
        right: Limit,
        bottom: Limit,
        reason: &'static str,
        mut trial: Trial,
    ) -> Result<Point> {
        let p = self.parts[&id];
        let r = &self.rules.0[&id];
        let (a, b) = local(p);
        let mut anchor = Point::new(ceil(start.x - a.x), ceil(start.y - a.y));
        if r.x.is_some() {
            anchor.x = p.position.x
        }
        if r.y.is_some() {
            anchor.y = p.position.y
        }
        let first_y = anchor.y;
        // In a narrow row a vertical jump may pass the next locked row.
        // Try the next free X interval instead, respecting the next band.
        let mut next_x: Option<i32> = None;
        loop {
            let bounds = (anchor + a, anchor + b);
            for (axis, min, lower, max, limit, gap) in [
                (
                    "x",
                    bounds.0.x,
                    start.x,
                    bounds.1.x,
                    right,
                    self.cfg.column_gap,
                ),
                (
                    "y",
                    bounds.0.y,
                    start.y,
                    bounds.1.y,
                    bottom,
                    self.cfg.row_gap,
                ),
            ] {
                if min < lower || limit.is_some_and(|(v, _)| max + gap > v) {
                    let other = if min < lower {
                        self.placements.iter().find_map(|(&k, p)| {
                            let edge = if axis == "x" {
                                p.bounds.1.x
                            } else {
                                p.bounds.1.y
                            };
                            (ceil(edge + gap) == lower).then_some(k)
                        })
                    } else {
                        limit.map(|(_, id)| id)
                    };
                    let path = if let Some(other) = other
                        && !self.placements.contains_key(&other)
                    {
                        self.rules.0[&other].path(axis)
                    } else {
                        r.path(axis)
                    };
                    return Err(self.conflict(
                        id,
                        other,
                        bounds,
                        axis,
                        path,
                        "Locked anchor conflicts with reserved column or row order.",
                    ));
                }
            }
            let Some((other, block)) = self.collision(id, bounds)? else {
                self.reserve(id, anchor, p.facing, bounds, reason, trial)?;
                return Ok(bounds.1);
            };
            trial.obstacle = Some(other);
            let y = ceil(block.1.y + self.cfg.row_gap - a.y);
            let x = ceil(block.1.x + self.cfg.column_gap - a.x);
            next_x = Some(next_x.map_or(x, |prev| prev.min(x)));
            if r.y.is_none()
                && y + b.y <= COORD_LIMIT
                && bottom.is_none_or(|(v, _)| y + b.y + self.cfg.row_gap <= v)
            {
                anchor.y = y;
            } else if r.x.is_none()
                && next_x.is_some_and(|x| {
                    x + b.x <= COORD_LIMIT
                        && right.is_none_or(|(v, _)| x + b.x + self.cfg.column_gap <= v)
                })
            {
                anchor.x = next_x.take().unwrap();
                anchor.y = first_y;
            } else {
                let axis = if r.x.is_some() && r.y.is_some() {
                    "both"
                } else if r.y.is_some() {
                    "y"
                } else {
                    "x"
                };
                return Err(self.conflict(
                    id,
                    Some(other),
                    bounds,
                    axis,
                    r.path(axis),
                    "No free interval for this component.",
                ));
            }
        }
    }

    fn nearby(
        &mut self,
        id: Id,
        target: Port,
        header_bottom: Option<i32>,
    ) -> Result<Option<Trial>> {
        let source = self.parts[&id];
        let r = &self.rules.0[&id];
        let policy = &self.cfg.single_fanout;
        let consumer = self.parts[&target.0];
        let (a, b) = consumer.grid_bounds();
        let pin = consumer.ports()[target.1];
        let anchor = self.placements[&target.0].position + (pin - consumer.position);
        let (_, direction) = [
            (pin.x - a.x, Facing::East),
            (b.x - pin.x, Facing::West),
            (pin.y - a.y, Facing::South),
            (b.y - pin.y, Facing::North),
        ]
        .into_iter()
        .min_by_key(|&(distance, _)| distance)
        .unwrap();
        let mut part = source.clone();
        if policy.rotate && !r.facing {
            part.facing = if source.kind == Kind::Constant {
                direction
            } else {
                direction.next().next()
            };
        }
        let mut trial = Trial {
            target: Some(target),
            ..Default::default()
        };
        let mut axis = "both";
        for &offset in &policy.offsets {
            part.position = anchor + direction.transform(Point::new(-policy.distance, offset));
            let bounds = part.grid_bounds();
            let pos = part.position;
            axis = "both";
            if r.x.is_some() && pos.x != source.position.x {
                axis = "x";
                trial.fallback = Some("lock_x");
            } else if r.y.is_some() && pos.y != source.position.y {
                axis = "y";
                trial.fallback = Some("lock_y");
            } else if pos.x % GRID != 0 || pos.y % GRID != 0 {
                trial.fallback = Some("off_grid");
            } else if !supported(pos) || !supported(bounds.0) || !supported(bounds.1) {
                trial.fallback = Some("coordinate_limit");
            } else if header_bottom.is_some_and(|bottom| bounds.0.y < bottom) {
                trial.fallback = Some("header");
            } else if let Some((other, _)) = self.collision(id, bounds)? {
                trial.obstacle = Some(other);
                trial.fallback = Some("collision");
            } else {
                trial.offset = Some(offset);
                trial.fallback = None;
                self.reserve(id, pos, part.facing, bounds, "nearby", trial)?;
                return Ok(None);
            }
        }
        if policy.mode == FanoutMode::Nearby {
            if trial.fallback != Some("collision") {
                trial.obstacle = None;
            }
            let path = if axis == "both" {
                "single_fanout"
            } else {
                r.path(axis)
            };
            return Err(self.conflict(
                id,
                trial.obstacle.or(Some(target.0)),
                part.grid_bounds(),
                axis,
                path,
                "No permitted nearby placement.",
            ));
        }
        Ok(Some(trial))
    }

    pub fn solve(&mut self, columns: &mut [Vec<Id>], ties: &BTreeMap<Id, Port>) -> Result<()> {
        let cfg = self.cfg;
        for &id in cfg.pinned.iter().chain(
            self.rules
                .0
                .iter()
                .filter_map(|(id, r)| r.keep.then_some(id)),
        ) {
            let p = self.parts[&id];
            let r = &self.rules.0[&id];
            let bounds = p.grid_bounds();
            if let Some((other, _)) = self.collision(id, bounds)? {
                return Err(self.conflict(
                    id,
                    Some(other),
                    bounds,
                    "both",
                    r.path("x"),
                    "Fixed component bounds overlap.",
                ));
            }
            self.reserve(
                id,
                p.position,
                p.facing,
                bounds,
                if r.keep { "keep" } else { "pinned" },
                Trial::default(),
            )?;
        }
        let headers: Vec<_> = self
            .rules
            .0
            .iter()
            .filter_map(|(&id, r)| r.header.then_some(vec![id]))
            .collect();
        let (first, limits) = self.bands(&headers, 0);
        let mut x = first.map_or(cfg.origin.x, |(n, _)| cfg.origin.x.min(floor(n)));
        let mut top = cfg.origin.y;
        for (i, col) in headers.iter().enumerate() {
            let id = col[0];
            let (row, _) = self.rows(col);
            let y = row.map_or(cfg.origin.y, |(n, _)| cfg.origin.y.min(floor(n)));
            let end = self.place(
                id,
                Point::new(x, y),
                limits[i],
                None,
                "header",
                Trial::default(),
            )?;
            x = ceil(end.x + cfg.column_gap);
            top = top.max(ceil(end.y + cfg.row_gap));
        }
        let header = (!headers.is_empty()).then_some(top);
        let mut nearby = BTreeMap::new();
        let mut lane = 0;
        if cfg.single_fanout.mode != FanoutMode::Flow {
            for (&id, &target) in ties {
                let r = &self.rules.0[&id];
                if let Some(field) = &r.column {
                    if cfg.single_fanout.mode == FanoutMode::Nearby {
                        return Err(self.rules.error(
                            field,
                            "A required nearby source cannot also have an assigned row.",
                            &[id, target.0],
                        ));
                    }
                    continue;
                }
                let (a, b) = local(self.parts[&id]);
                if cfg.single_fanout.mode == FanoutMode::NearbyOrFlow {
                    lane = lane.max(ceil(b.x - a.x) + GRID);
                }
                nearby.insert(id, target);
            }
        }
        // Locked fallback sources must participate in the row and band
        // reservations. Each retry returns at least one to normal flow.
        // The collision budget covers the entire solve, including retries.
        let mut forced = BTreeMap::new();
        loop {
            let mut active = columns.to_vec();
            for col in &mut active {
                col.retain(|id| !nearby.contains_key(id))
            }
            let mut fallback = self.flow(&active, header, lane, &forced, ties)?;
            let mut remaining = Vec::new();
            let mut retry = false;
            for (&id, &target) in &nearby {
                if let Some(trial) = self.nearby(id, target, header)? {
                    let r = &self.rules.0[&id];
                    if r.x.is_some() || r.y.is_some() {
                        forced.insert(id, trial);
                        retry = true;
                    } else {
                        remaining.push((id, trial))
                    }
                }
            }
            if retry {
                nearby.retain(|id, _| !forced.contains_key(id));
                self.placements.retain(|id, _| {
                    let rule = &self.rules.0[id];
                    rule.pinned || rule.keep || rule.header
                });
                continue;
            }
            let next_band = active
                .iter()
                .skip(2)
                .flatten()
                .map(|&id| (self.placements[&id].bounds.0.x, id))
                .min();
            for (id, trial) in remaining {
                let end = self.place(id, fallback, next_band, None, "fallback", trial)?;
                fallback.y = ceil(end.y + cfg.row_gap);
                active[1].push(id);
            }
            columns.swap_with_slice(&mut active);
            return Ok(());
        }
    }

    fn flow(
        &mut self,
        columns: &[Vec<Id>],
        header: Option<i32>,
        lane: i32,
        forced: &BTreeMap<Id, Trial>,
        ties: &BTreeMap<Id, Port>,
    ) -> Result<Point> {
        let cfg = self.cfg;
        let top = header.unwrap_or(cfg.origin.y);
        let (first, limits) = self.bands(columns, lane);
        let mut x = first.map_or(cfg.origin.x, |(n, _)| cfg.origin.x.min(floor(n)));
        let mut fallback = cfg.origin;
        for (level, col) in columns.iter().enumerate() {
            let (first_row, rows) = self.rows(col);
            let mut y = if header.is_some() {
                top
            } else {
                first_row.map_or(top, |(n, _)| top.min(floor(n)))
            };
            let mut right = x;
            for (i, &id) in col.iter().enumerate() {
                let explicit = self.rules.0[&id].column.is_some();
                let reason = if explicit {
                    "explicit"
                } else if forced.contains_key(&id) {
                    "fallback"
                } else {
                    "flow"
                };
                let mut trial = forced.get(&id).copied().unwrap_or_default();
                if explicit
                    && cfg.single_fanout.mode == FanoutMode::NearbyOrFlow
                    && ties.contains_key(&id)
                {
                    trial.target = Some(ties[&id]);
                    trial.fallback = Some("assigned_row");
                }
                let end =
                    self.place(id, Point::new(x, y), limits[level], rows[i], reason, trial)?;
                right = right.max(end.x);
                y = ceil(end.y + cfg.row_gap);
            }
            if level == 1 {
                fallback = Point::new(x, y);
                right = right.max(x + lane);
            }
            if !col.is_empty() || level == 1 && lane != 0 {
                x = ceil(right + cfg.column_gap);
            }
        }
        Ok(fallback)
    }
}
