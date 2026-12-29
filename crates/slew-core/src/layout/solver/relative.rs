//! Relative groups use grid difference constraints. Each edge requires
//! pos[to] >= pos[from] + delta. An opposite pair fixes an exact offset.
use super::*;
use std::collections::BTreeSet;

impl Axis {
    fn get(self, p: Point) -> i32 {
        match self {
            Self::X => p.x,
            Self::Y => p.y,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
        }
    }
}

struct Scale {
    axis: Axis,
    edges: Vec<(usize, usize, i32)>,
    min: Vec<i32>,
    max: Vec<i32>,
    preferred: Vec<i32>,
    at: Vec<i32>,
}

impl Scale {
    // Propagate upper limits from locked members backwards, then move
    // forwards from the requested origin. A positive cycle never settles.
    fn solve(&mut self, probes: &mut usize) -> std::result::Result<(), usize> {
        let mut at = self.max.clone();
        for reverse in [true, false] {
            if !reverse {
                for (i, v) in at.iter_mut().enumerate() {
                    if *v < self.min[i] {
                        return Err(i);
                    }
                    *v = self.preferred[i].clamp(self.min[i], *v);
                }
            }
            for pass in 0..at.len() {
                let mut changed = false;
                for j in 0..self.edges.len() {
                    let (a, b, d) = self.edges[if reverse { self.edges.len() - 1 - j } else { j }];
                    if *probes >= SEARCH_LIMIT {
                        return Err(a);
                    }
                    *probes += 1;
                    if at[b] >= at[a] + d {
                        continue;
                    }
                    if pass + 1 == at.len() {
                        return Err(a);
                    }
                    if reverse {
                        at[a] = at[b] - d;
                        if at[a] < self.min[a] {
                            return Err(a);
                        }
                    } else {
                        at[b] = at[a] + d;
                    }
                    changed = true;
                }
                if !changed {
                    break;
                }
            }
        }
        self.at = at;
        Ok(())
    }

    fn separate(&mut self, edge: (usize, usize, i32), probes: &mut usize) -> bool {
        self.edges.push(edge);
        if self.solve(probes).is_ok() {
            return true;
        }
        self.edges.pop();
        false
    }

    fn conflict(&self, plan: &Solver<'_>, ids: &[Id], i: usize) -> Box<LayoutError> {
        let mut linked = vec![vec![]; ids.len()];
        for &(a, b, _) in &self.edges {
            if a < ids.len() && b < ids.len() {
                linked[a].push(b);
                linked[b].push(a);
            }
        }
        let mut group = BTreeSet::new();
        let mut pending = vec![i];
        while let Some(k) = pending.pop() {
            if group.insert(ids[k]) {
                pending.extend(&linked[k]);
            }
        }
        let rule = &plan.rules.0[&ids[i]];
        let mut error = plan.rules.error(
            rule.paths.last().unwrap(),
            if plan.probes >= SEARCH_LIMIT {
                "Layout search limit reached."
            } else {
                "Incompatible relative positions or locked anchors."
            },
            &group.into_iter().collect::<Vec<_>>(),
        );
        error.axes.push(self.axis.name());
        error.probes = plan.probes;
        error
    }
}

impl Solver<'_> {
    fn scale(
        &mut self,
        axis: Axis,
        ids: &[Id],
        index: &BTreeMap<Id, usize>,
        local: &[Bounds],
        top: Option<i32>,
        columns: &[Vec<Id>],
    ) -> Result<Scale> {
        let mut scale = Scale {
            axis,
            edges: vec![],
            min: vec![],
            max: vec![],
            preferred: vec![],
            at: vec![],
        };
        for (i, &id) in ids.iter().enumerate() {
            let r = &self.rules.0[&id];
            let p = self.parts[&id];
            let lower = if axis == Axis::Y {
                top.unwrap_or(-COORD_LIMIT)
            } else {
                -COORD_LIMIT
            };
            let (a, b) = local[i];
            let mut min = ceil(lower - axis.get(a)).max(-COORD_LIMIT);
            let mut max = floor(COORD_LIMIT - axis.get(b)).min(COORD_LIMIT);
            if let Some(fixed) = self.placements.get(&id) {
                min = axis.get(fixed.position);
                max = min;
            } else if match axis {
                Axis::X => r.x.is_some(),
                Axis::Y => r.y.is_some(),
            } {
                min = min.max(axis.get(p.position));
                max = max.min(axis.get(p.position));
            }
            scale.min.push(min);
            scale.max.push(max);
            scale
                .preferred
                .push(ceil(axis.get(self.cfg.origin) - axis.get(a)));
        }
        // A fixed zero node represents the absolute edges of keepouts.
        scale.min.push(0);
        scale.max.push(0);
        scale.preferred.push(0);
        for align in self.cfg.align.iter().filter(|a| a.axis == axis) {
            let offset = |i: usize| {
                let (a, b) = local[i];
                match align.edge {
                    AlignEdge::Anchor => 0,
                    AlignEdge::Min => axis.get(a) * 2,
                    AlignEdge::Max => axis.get(b) * 2,
                    AlignEdge::Center => axis.get(a) + axis.get(b),
                }
            };
            for pair in align.members.windows(2) {
                let (a, b) = (index[&pair[0]], index[&pair[1]]);
                let delta = offset(a) - offset(b);
                if delta % (2 * GRID) != 0 {
                    let mut e = self.rules.error(
                        self.rules.0[&pair[1]].paths.last().unwrap(),
                        "The selected edges cannot coincide on the anchor grid.",
                        pair,
                    );
                    e.axes.push(axis.name());
                    return Err(e);
                }
                scale.edges.extend([(a, b, delta / 2), (b, a, -delta / 2)]);
            }
        }
        let gap =
            |a: usize, b: usize, n| (a, b, ceil(axis.get(local[a].1) + n - axis.get(local[b].0)));
        for d in self.cfg.distribute.iter().filter(|d| d.axis == axis) {
            for pair in d.members.windows(2) {
                let (a, b) = (index[&pair[0]], index[&pair[1]]);
                match d.mode {
                    DistributeMode::Pitch => {
                        scale.edges.extend([(a, b, d.spacing), (b, a, -d.spacing)])
                    }
                    DistributeMode::Gap => scale.edges.push(gap(a, b, d.spacing)),
                }
            }
        }
        // For long rows or columns start free members in adjacent slots.
        // These are preferences only. A lock or another relation takes priority.
        let constrained: BTreeSet<_> = scale.edges.iter().flat_map(|&(a, b, _)| [a, b]).collect();
        for row in self.cfg.align.iter().filter(|a| a.axis != axis) {
            let space = if axis == Axis::X {
                self.cfg.column_gap
            } else {
                self.cfg.row_gap
            };
            let mut cursor = axis.get(self.cfg.origin);
            for id in &row.members {
                let i = index[id];
                if constrained.contains(&i) {
                    continue;
                }
                let (a, b) = local[i];
                if scale.min[i] != scale.max[i] {
                    scale.preferred[i] = ceil(cursor - axis.get(a));
                }
                cursor = ceil(scale.preferred[i] + axis.get(b) + space).min(COORD_LIMIT);
            }
        }
        // Explicit rows and levels remain ordered even if relative constraints
        // span multiple columns. Graph-inferred levels remain hints.
        let mut previous = vec![];
        for col in columns {
            let assigned: Vec<_> = col
                .iter()
                .filter(|id| self.rules.0[id].column.is_some())
                .map(|id| index[id])
                .collect();
            if assigned.is_empty() {
                continue;
            }
            if axis == Axis::Y {
                for pair in assigned.windows(2) {
                    scale.edges.push(gap(pair[0], pair[1], self.cfg.row_gap));
                }
            } else {
                for &a in &previous {
                    for &b in &assigned {
                        scale.edges.push(gap(a, b, self.cfg.column_gap));
                    }
                }
                previous = assigned;
            }
        }
        scale
            .solve(&mut self.probes)
            .map_err(|i| scale.conflict(self, ids, i))?;
        Ok(scale)
    }

    pub(super) fn relative(
        &mut self,
        columns: &[Vec<Id>],
        top: Option<i32>,
    ) -> Result<BTreeSet<Id>> {
        if self.cfg.align.is_empty() && self.cfg.distribute.is_empty() {
            return Ok(BTreeSet::new());
        }
        let ids: Vec<_> = self
            .rules
            .0
            .iter()
            .filter(|(_, r)| r.relative || r.column.is_some())
            .map(|(&id, _)| id)
            .collect();
        let index = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        let local: Vec<_> = ids.iter().map(|id| self.local(self.parts[id])).collect();
        let mut x = self.scale(Axis::X, &ids, &index, &local, top, columns)?;
        let mut y = self.scale(Axis::Y, &ids, &index, &local, top, columns)?;
        // Commit only feasible separations. Re-solve the group as a whole
        // so a keepout at a later member moves its aligned peers as well.
        'retry: loop {
            let mut placed = Vec::new();
            for (i, &id) in ids.iter().enumerate() {
                if self.placements.contains_key(&id) {
                    continue;
                }
                let pos = Point::new(x.at[i], y.at[i]);
                let (a, b) = local[i];
                let bounds = (pos + a, pos + b);
                let mut hit = self.collision(id, bounds)?;
                if hit.is_none() {
                    for &(j, other) in &placed {
                        if self.probes >= SEARCH_LIMIT {
                            return Err(x.conflict(self, &ids, i));
                        }
                        self.probes += 1;
                        if overlaps(bounds, other) {
                            hit = Some(Obstacle {
                                id: Some(ids[j]),
                                bounds: other,
                                keepout: None,
                            });
                            break;
                        }
                    }
                }
                let Some(obstacle) = hit else {
                    placed.push((i, bounds));
                    continue;
                };
                let j = obstacle
                    .id
                    .and_then(|id| index.get(&id).copied())
                    .unwrap_or(ids.len());
                let (lo, hi) = if j == ids.len() {
                    obstacle.bounds
                } else {
                    local[j]
                };
                for (scale, space) in [(&mut y, self.cfg.row_gap), (&mut x, self.cfg.column_gap)] {
                    let axis = scale.axis;
                    for n in [space, 1] {
                        for edge in [
                            (j, i, ceil(axis.get(hi) + n - axis.get(a))),
                            (i, j, ceil(axis.get(b) + n - axis.get(lo))),
                        ] {
                            if scale.separate(edge, &mut self.probes) {
                                continue 'retry;
                            }
                        }
                    }
                }
                return Err(self.blocked(
                    id,
                    &obstacle,
                    bounds,
                    "both",
                    "No free interval for the relative group.",
                ));
            }
            for (i, bounds) in placed {
                let id = ids[i];
                self.reserve(
                    id,
                    Point::new(x.at[i], y.at[i]),
                    self.parts[&id].facing,
                    bounds,
                    "relative",
                    Trial::default(),
                )?;
            }
            return Ok(ids.into_iter().collect());
        }
    }
}
