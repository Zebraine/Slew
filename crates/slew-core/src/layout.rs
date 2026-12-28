//! Deterministic placement. Routing is a separate operation so callers can
//! choose the wiring policy after inspecting the new geometry.
mod graph;
#[cfg(test)]
mod tests;

use crate::{Circuit, Component, Facing, GRID, Id, Kind, Point};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct LayoutConfig {
    pub origin: Point,
    pub column_gap: i32,
    pub row_gap: i32,
    pub place_single_fanout_constants: bool,
    pub keep_pinned: BTreeSet<Id>,
    pub columns: Option<Vec<Vec<Id>>>,
    pub keep_facing: BTreeSet<Id>,
    pub clear_wires: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            origin: Point::new(40, 40),
            column_gap: 100,
            row_gap: 60,
            place_single_fanout_constants: true,
            keep_pinned: BTreeSet::new(),
            keep_facing: BTreeSet::new(),
            columns: None,
            clear_wires: false,
        }
    }
}

type Bounds = (Point, Point);
type Port = (Id, usize);
type Parts<'a> = BTreeMap<Id, &'a Component>;

fn overlaps((a, b): Bounds, (c, d): Bounds) -> bool {
    a.x <= d.x && b.x >= c.x && a.y <= d.y && b.y >= c.y
}

fn supported(p: Point) -> bool {
    [p.x, p.y]
        .into_iter()
        .all(|v| (-1_000_000..=1_000_000).contains(&v))
}

fn ceil(n: i32) -> i32 {
    (n + GRID - 1).div_euclid(GRID) * GRID
}

#[derive(Default)]
struct Placement {
    occupied: Vec<Bounds>,
    positions: BTreeMap<Id, (Point, Facing)>,
}

impl Placement {
    fn reserve(
        &mut self,
        id: Id,
        p: Point,
        facing: Facing,
        bounds: Bounds,
    ) -> Result<(), &'static str> {
        if !supported(p) || !supported(bounds.0) || !supported(bounds.1) {
            return Err("Layout exceeds circuit coordinate limits.");
        }
        self.occupied.push(bounds);
        self.positions.insert(id, (p, facing));
        Ok(())
    }

    // Each column advances past the widest body in the preceding column.
    // Only fixed obstacles can interrupt a vertical run.
    fn column(
        &mut self,
        part: &Component,
        start: Point,
        row_gap: i32,
        pinned: usize,
    ) -> Result<Point, &'static str> {
        let (a, b) = part.grid_bounds();
        let local = a - part.position;
        let x = ceil(start.x - local.x) - part.position.x;
        let mut y = ceil(start.y - local.y) - part.position.y;
        for &obstacle in &self.occupied[..pinned] {
            let delta = Point::new(x, y);
            if overlaps((a + delta, b + delta), obstacle) {
                y = ceil(obstacle.1.y + row_gap - local.y) - part.position.y;
            }
        }
        let delta = Point::new(x, y);
        self.reserve(
            part.id,
            part.position + delta,
            part.facing,
            (a + delta, b + delta),
        )?;
        Ok(b + delta)
    }

    fn tuck(&mut self, source: &Component, target: &Component, port: usize) -> bool {
        let (a, b) = target.grid_bounds();
        let pin = target.ports()[port];
        let anchor = self.positions[&target.id].0 + (pin - target.position);
        if anchor.x % GRID != 0 || anchor.y % GRID != 0 {
            return false;
        }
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
        // Ground and Power extend in the opposite direction to a Constant.
        part.facing = if part.kind == Kind::Constant {
            direction
        } else {
            direction.next().next()
        };
        for offset in [0, -40, 40] {
            part.position = anchor + direction.transform(Point::new(-30, offset));
            let bounds = part.grid_bounds();
            if !self.occupied.iter().any(|&other| overlaps(bounds, other))
                && self
                    .reserve(part.id, part.position, part.facing, bounds)
                    .is_ok()
            {
                return true;
            }
        }
        false
    }
}

/// Apply a complete placement or leave the circuit untouched. Nonempty
/// logical nets supersede physical connectivity (including coincident ports
/// at temporary anchors). Existing wire coordinates stay fixed unless cleared.
/// Returns the number of components whose anchor or facing changed.
pub fn layout_circuit(
    circuit: &mut Circuit,
    config: &LayoutConfig,
    nets: &[Vec<Port>],
) -> Result<usize, &'static str> {
    Ok(layout_with_report(circuit, config, nets)?.moved)
}

/// Logical ordering and placement decisions from the actual placement pass.
pub struct LayoutReport {
    pub moved: usize,
    pub columns: Vec<Vec<Id>>,
    pub reasons: BTreeMap<Id, &'static str>,
}

pub fn layout_with_report(
    circuit: &mut Circuit,
    config: &LayoutConfig,
    nets: &[Vec<Port>],
) -> Result<LayoutReport, &'static str> {
    let origin = config.origin;
    if !supported(origin)
        || origin.x % GRID != 0
        || origin.y % GRID != 0
        || [config.column_gap, config.row_gap]
            .into_iter()
            .any(|n| !(20..=1000).contains(&n) || n % GRID != 0)
    {
        return Err("Use a grid-aligned origin and grid gaps between 20 and 1000.");
    }
    let parts: Parts = circuit.components.iter().map(|p| (p.id, p)).collect();
    if parts.values().any(|part| {
        let (a, b) = part.grid_bounds();
        !supported(a) || !supported(b) || !supported(part.position)
    }) {
        return Err("Unsupported component coordinates.");
    }
    let mut plan = Placement::default();
    for &id in &config.keep_pinned {
        let part = parts.get(&id).ok_or("Unknown pinned component.")?;
        let bounds = part.grid_bounds();
        if plan.occupied.iter().any(|&other| overlaps(bounds, other)) {
            return Err("Pinned components overlap.");
        }
        plan.reserve(id, part.position, part.facing, bounds)?;
    }
    // Sorting by top edge makes a single scan sufficient when skipping obstacles.
    plan.occupied.sort_by_key(|(a, _)| a.y);
    let pinned = plan.occupied.len();
    let (mut columns, mut ties) = graph::order(circuit, &parts, config, nets)?;
    if !config.keep_facing.iter().all(|id| parts.contains_key(id)) {
        return Err("Unknown keep_facing component.");
    }
    let mut reasons = BTreeMap::new();
    for &id in &config.keep_pinned {
        reasons.insert(id, "pinned");
    }
    if let Some(explicit) = &config.columns {
        let mut seen = config.keep_pinned.clone();
        for column in explicit {
            if column.is_empty() {
                return Err("Empty layout column.");
            }
            for &id in column {
                if !parts.contains_key(&id) || !seen.insert(id) {
                    return Err("Columns require distinct, unpinned components.");
                }
            }
        }
        if seen.len() != parts.len() {
            return Err("Include every unpinned component in columns.");
        }
        columns.clone_from(explicit);
        ties.clear();
    } else {
        ties.retain(|id, _| !config.keep_facing.contains(id));
    }
    let mut top = origin.y;
    let mut x = origin.x;
    for part in parts.values().filter(|p| {
        config.columns.is_none() && p.kind == Kind::Text && !config.keep_pinned.contains(&p.id)
    }) {
        reasons.insert(part.id, "text");
        let end = plan.column(part, Point::new(x, origin.y), config.row_gap, pinned)?;
        x = ceil(end.x + config.column_gap);
        top = top.max(ceil(end.y + config.row_gap));
    }
    x = origin.x;
    // Reserve a column for constants that don't fit near their consumer.
    let mut fallback = Point::new(x, top);
    for (level, column) in columns.iter().enumerate() {
        let mut right = x;
        let mut y = top;
        for &id in column {
            if config.keep_pinned.contains(&id) || ties.contains_key(&id) {
                continue;
            }
            reasons.insert(
                id,
                if config.columns.is_some() {
                    "explicit"
                } else {
                    "flow"
                },
            );
            let end = plan.column(parts[&id], Point::new(x, y), config.row_gap, pinned)?;
            right = right.max(end.x);
            y = ceil(end.y + config.row_gap);
        }
        if level == 1 {
            fallback = Point::new(x, y);
            for &id in ties.keys() {
                let (a, b) = parts[&id].grid_bounds();
                right = right.max(x + ceil(b.x - a.x) + GRID);
            }
        }
        if y > top || level == 1 && !ties.is_empty() {
            x = ceil(right + config.column_gap);
        }
    }
    let remaining: Vec<_> = ties
        .into_iter()
        .filter_map(|(id, (target, index))| {
            reasons.insert(id, "single_fanout");
            (!plan.tuck(parts[&id], parts[&target], index)).then_some(id)
        })
        .collect();
    plan.occupied.sort_by_key(|(a, _)| a.y);
    let obstacles = plan.occupied.len();
    for id in remaining {
        reasons.insert(id, "fallback");
        let end = plan.column(parts[&id], fallback, config.row_gap, obstacles)?;
        fallback.y = ceil(end.y + config.row_gap);
    }
    let mut moved = 0;
    for part in &mut circuit.components {
        let (position, facing) = plan.positions[&part.id];
        moved += usize::from((part.position, part.facing) != (position, facing));
        part.position = position;
        part.facing = facing;
    }
    if config.clear_wires {
        circuit.wires.clear();
        circuit.retain_agent_ids();
    }
    Ok(LayoutReport {
        moved,
        columns,
        reasons,
    })
}
