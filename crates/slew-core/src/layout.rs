//! Atomic, deterministic placement. Routing is a separate operation.
mod constraints;
mod graph;
mod solver;
#[cfg(test)]
mod tests;

use crate::{Circuit, Component, Facing, GRID, Id, Kind, Point};
use constraints::Rules;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WireAction {
    #[default]
    Reject,
    KeepCoordinates,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectivitySource {
    Physical,
    Explicit,
    None,
    ContactsOnly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TextPolicy {
    #[default]
    Keep,
    Header,
    Flow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FanoutMode {
    #[default]
    Flow,
    Nearby,
    NearbyOrFlow,
}

#[derive(Clone, Debug, Serialize)]
pub struct SingleFanout {
    pub mode: FanoutMode,
    pub distance: i32,
    pub offsets: Vec<i32>,
    pub rotate: bool,
}

impl Default for SingleFanout {
    fn default() -> Self {
        Self {
            mode: FanoutMode::Flow,
            distance: 30,
            offsets: vec![0, -40, 40],
            rotate: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PartialColumn {
    pub index: usize,
    pub members: Vec<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlignEdge {
    #[default]
    Anchor,
    Min,
    Center,
    Max,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DistributeMode {
    #[default]
    Pitch,
    Gap,
}

#[derive(Clone, Debug)]
pub struct AlignConstraint {
    pub axis: Axis,
    pub edge: AlignEdge,
    pub members: Vec<Id>,
}

#[derive(Clone, Debug)]
pub struct DistributeConstraint {
    pub axis: Axis,
    pub mode: DistributeMode,
    pub spacing: i32,
    pub members: Vec<Id>,
}

#[derive(Clone, Debug)]
pub struct LayoutConfig {
    pub origin: Point,
    pub column_gap: i32,
    pub row_gap: i32,
    pub wire_action: WireAction,
    pub connectivity: Option<ConnectivitySource>,
    pub text: TextPolicy,
    pub single_fanout: SingleFanout,
    pub pinned: Vec<Id>,
    pub lock_x: Vec<Id>,
    pub lock_y: Vec<Id>,
    pub keep_facing: Vec<Id>,
    pub columns: Option<Vec<Vec<Id>>>,
    pub partial_columns: Option<Vec<PartialColumn>>,
    pub align: Vec<AlignConstraint>,
    pub distribute: Vec<DistributeConstraint>,
    pub keepouts: Vec<(Point, Point)>,
    /// Local visual bounds supplied by a host, relative to the current anchor.
    pub visual_extents: BTreeMap<Id, (Point, Point)>,
    /// Alternative local bounds for sources eligible for nearby rotation.
    pub rotated_extents: BTreeMap<Id, Vec<(Facing, Bounds)>>,
    pub avoid_labels: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            origin: Point::new(40, 40),
            column_gap: 100,
            row_gap: 60,
            wire_action: WireAction::Reject,
            connectivity: None,
            text: TextPolicy::Keep,
            single_fanout: SingleFanout::default(),
            pinned: vec![],
            lock_x: vec![],
            lock_y: vec![],
            keep_facing: vec![],
            columns: None,
            partial_columns: None,
            align: vec![],
            distribute: vec![],
            keepouts: vec![],
            visual_extents: BTreeMap::new(),
            rotated_extents: BTreeMap::new(),
            avoid_labels: false,
        }
    }
}

type Bounds = (Point, Point);
type Port = (Id, usize);
type Parts<'a> = BTreeMap<Id, &'a Component>;
type Result<T> = std::result::Result<T, Box<LayoutError>>;

pub const COORD_LIMIT: i32 = 1_000_000;
pub const MAX_OFFSETS: usize = 64;
pub const MAX_LEVEL: usize = crate::MAX_CIRCUIT_ITEMS - 1;
/// Includes all collision probes, including rejected nearby candidates.
pub const SEARCH_LIMIT: usize = 32 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct LayoutError {
    pub field_path: String,
    pub message: &'static str,
    pub component_ids: Vec<Id>,
    pub selector_paths: Vec<String>,
    pub axes: Vec<&'static str>,
    pub bounds: Vec<Bounds>,
    pub wire_count: Option<usize>,
    pub probes: usize,
}

impl LayoutError {
    fn new(field: impl Into<String>, message: &'static str) -> Box<Self> {
        Box::new(Self {
            field_path: field.into(),
            message,
            ..Default::default()
        })
    }
}

fn overlaps((a, b): Bounds, (c, d): Bounds) -> bool {
    a.x <= d.x && b.x >= c.x && a.y <= d.y && b.y >= c.y
}

fn supported(p: Point) -> bool {
    [p.x, p.y]
        .into_iter()
        .all(|v| (-COORD_LIMIT..=COORD_LIMIT).contains(&v))
}

fn ceil(n: i32) -> i32 {
    (n + GRID - 1).div_euclid(GRID) * GRID
}

#[derive(Debug)]
pub struct Placement {
    pub position: Point,
    pub facing: Facing,
    pub bounds: Bounds,
    pub reason: &'static str,
    pub pinned: bool,
    pub lock_x: bool,
    pub lock_y: bool,
    pub keep_facing: bool,
    pub selector_paths: Vec<String>,
    pub obstacle: Option<Id>,
    pub fallback_reason: Option<&'static str>,
    pub nearby_offset: Option<i32>,
    pub nearby_target: Option<Port>,
}

#[derive(Debug)]
pub struct LayoutReport {
    pub moved: usize,
    pub connectivity: ConnectivitySource,
    pub inferred_columns: Vec<Vec<Id>>,
    /// Only participants in the final column pass have row and column indices.
    pub columns: Vec<Vec<Id>>,
    pub displaced_edges: Vec<(Id, Id)>,
    pub placements: BTreeMap<Id, Placement>,
    pub probes: usize,
}

pub fn layout_circuit(
    circuit: &mut Circuit,
    config: &LayoutConfig,
    nets: Option<&[Vec<Port>]>,
) -> Result<usize> {
    Ok(layout_with_report(circuit, config, nets)?.moved)
}

/// Resolve the graph and every placement against the same pre-edit snapshot.
/// An explicitly empty slice means no edges. Commit only a complete solution.
pub fn layout_with_report(
    circuit: &mut Circuit,
    config: &LayoutConfig,
    nets: Option<&[Vec<Port>]>,
) -> Result<LayoutReport> {
    let connectivity = config.source(circuit.wires.len(), nets.is_some())?;
    let parts: Parts = circuit.components.iter().map(|p| (p.id, p)).collect();
    let rules = config.constraints(&parts)?;
    let graph = graph::order(circuit, &parts, &rules, connectivity, nets)?;
    let mut columns = rules.columns(config, &graph.columns);
    let mut plan = solver::Solver::new(config, &parts, &rules);
    plan.solve(&mut columns, &graph.ties)?;
    let displaced_edges = graph.displaced(&columns);
    let solver::Solver {
        placements, probes, ..
    } = plan;
    let mut moved = 0;
    for part in &mut circuit.components {
        let placement = &placements[&part.id];
        moved +=
            usize::from((part.position, part.facing) != (placement.position, placement.facing));
        part.position = placement.position;
        part.facing = placement.facing;
    }
    if config.wire_action == WireAction::Clear {
        circuit.wires.clear();
        circuit.retain_agent_ids();
    }
    Ok(LayoutReport {
        moved,
        connectivity,
        inferred_columns: graph.columns,
        columns,
        displaced_edges,
        placements,
        probes,
    })
}
