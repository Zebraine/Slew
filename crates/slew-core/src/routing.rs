//! Bounded Manhattan wiring. Plans borrow no circuit state and allocate no document IDs.
//! Apply a successful plan with Circuit::add_wire and Circuit::add_component.
mod attempts;
mod batch;
mod clearance;
pub use attempts::{Attempt, Attempts};
mod diagnostics;
mod guide;
mod metrics;
mod objective;
use objective::Objective;
pub use objective::{RouteQuality, RouteScore};
mod polyline;
pub use polyline::{GeometryError, MAX_SEGMENTS, check_polyline, polyline};
mod search;
mod text;
use text::TextMap;
pub use text::{LabelHit, RouteLabel};
mod simplify;
mod tunnels;
pub use batch::{
    BatchConfig, BatchRoute, NetRequest, NetRoute, RouteConstraints, RoutePreset, TapSearch,
    TunnelMode, route_batch, route_batch_ordered, route_batch_with_labels,
};
pub use diagnostics::{
    BlockerSummary, BlockingComponent, BoundaryHuggingWire, ComponentOverlap, CrossingPoint,
    DanglingWireEnd, LayoutDiagnostics, UnconnectedPort, WireBodyCollision,
};
pub use guide::{RouteCorner, RouteGuide, RouteMode, RouteTrunk, RouteWaypoint, verify_taps};
pub use metrics::{
    CircuitMetrics, CircuitQuality, NetMetrics, NetQuality, QualityCounts, QualitySample,
    QualitySummary, Ratio,
};

#[cfg(test)]
mod tests;

use crate::{Circuit, Component, Connectivity, Facing, GRID, Id, Kind, Point, Terminal, WireIndex};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RouteStyle {
    Wire,
    WireOrTunnel,
    Tunnel,
}

/// One observed rejection, not necessarily the cause of a failed search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocker {
    pub reason: &'static str,
    pub point: Point,
    pub segment: (Point, Point),
    pub component: Option<Id>,
    pub wire: Option<Id>,
    pub foreign_net: Option<usize>,
    pub bounds: Option<(Point, Point)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchFailure {
    pub reason: &'static str,
    pub blocker_count: usize,
    pub contact_proof: Vec<Point>,
    pub window: (Point, Point),
    pub pops_used: usize,
    pub pop_limit: usize,
    pub blockers: Vec<Blocker>,
    pub start: Option<Point>,
    pub destination: Option<Point>,
    pub waypoint: Option<usize>,
}

/// Local escape evidence independent of the bounded candidate history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StubSummary {
    pub component: Id,
    pub port: usize,
    pub point: Point,
    pub directions: [(Facing, Option<Blocker>); 4],
    pub escape: Option<(Facing, i32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteError {
    InvalidEndpoint,
    InvalidTunnelName,
    InvalidGuide {
        off_grid: bool,
        reason: &'static str,
        waypoint: Option<usize>,
        point: Option<Point>,
    },
    TapExhausted {
        path: Vec<Point>,
    },
    Bypass {
        path: Vec<Point>,
    },
    AtTap {
        index: usize,
        port: (Id, usize),
        at: Point,
        error: Box<RouteError>,
    },
    WidthMismatch(Vec<Option<u8>>),
    Blocked,
    StubFailed {
        summary: Box<StubSummary>,
        blockers: Vec<Blocker>,
    },
    OffGrid {
        port: (Id, usize),
        point: Point,
    },
    SearchFailed(Box<SearchFailure>),
    BlockedAt {
        blocker: Box<Blocker>,
        waypoint: Option<usize>,
    },
    /// Original request indices, independent of negotiation and trial order.
    InNet {
        attempts: Box<Attempts>,
        trial_index: Option<usize>,
        index: usize,
        blocked_nets: Vec<usize>,
        error: Box<RouteError>,
    },
}

impl RouteError {
    fn blocked(&self) -> bool {
        matches!(
            self,
            Self::Blocked | Self::SearchFailed(_) | Self::StubFailed { .. }
        )
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Route {
    pub wires: Vec<(Point, Point)>,
    /// Ordered physical spine before discarding duplicate existing geometry.
    pub spine: Vec<(Point, Point)>,
    pub tunnels: Vec<Component>,
}

/// Terminals are (component ID, port index) with the tree root first. A tunnel
/// label must be fresh to avoid silently attaching unrelated named nets.
pub fn route(
    circuit: &Circuit,
    endpoints: &[(Id, usize)],
    style: RouteStyle,
    tunnel_name: Option<&str>,
) -> Result<Route, RouteError> {
    route_with_guide(circuit, endpoints, style, tunnel_name, None)
}

/// Resolve a constrained single wire without permitting another root or a tunnel fallback.
pub fn route_fixed(
    circuit: &Circuit,
    endpoints: &[(Id, usize)],
    guide: Option<&RouteGuide>,
    constraints: &RouteConstraints,
) -> Result<Route, RouteError> {
    if !(2..=64).contains(&endpoints.len()) {
        return Err(RouteError::InvalidEndpoint);
    }
    let nets = circuit.connectivity();
    let (terminals, _) = resolve(
        &nets,
        endpoints,
        guide,
        Some(RouteStyle::Wire),
        !constraints.taps.is_empty(),
    )?;
    let mut layout = Layout::new(circuit, &nets);
    layout.exclude(&constraints.keepouts, &terminals);
    layout.constrained(&terminals, guide, constraints)
}

/// A guide requests wires between the exact ports, even under a tunnel fallback
/// policy. Explicit waypoints or trunks can add a path to already connected ports.
pub fn route_with_guide(
    circuit: &Circuit,
    endpoints: &[(Id, usize)],
    style: RouteStyle,
    tunnel_name: Option<&str>,
    guide: Option<&RouteGuide>,
) -> Result<Route, RouteError> {
    if !(2..=64).contains(&endpoints.len()) {
        return Err(RouteError::InvalidEndpoint);
    }
    let nets = circuit.connectivity();
    let (terminals, bits) = resolve(&nets, endpoints, guide, Some(style), false)?;
    if guide.is_some() && tunnel_name.is_some() {
        return Err(RouteError::InvalidGuide {
            off_grid: false,
            reason: "A wire guide cannot specify a tunnel name.",
            waypoint: None,
            point: None,
        });
    }
    if let Some(name) = tunnel_name
        && (style == RouteStyle::Wire || name.trim().is_empty() || name.chars().count() > 64)
    {
        return Err(RouteError::InvalidTunnelName);
    }
    if terminals.len() == 1 {
        return Ok(Route::default());
    }
    let layout = Layout::new(circuit, &nets);
    if let Some(guide) = guide {
        return layout.guided(&terminals, guide);
    }
    if style != RouteStyle::Tunnel {
        match layout.tree(&terminals) {
            Err(e) if e.blocked() && style == RouteStyle::WireOrTunnel => {}
            result => return result,
        }
    }
    layout.tunnels(&terminals, bits, tunnel_name, false)
}

fn resolve<'a>(
    nets: &'a Connectivity<'a>,
    endpoints: &[(Id, usize)],
    guide: Option<&RouteGuide>,
    style: Option<RouteStyle>,
    pinned: bool,
) -> Result<(Vec<&'a Terminal<'a>>, u8), RouteError> {
    let mut terminals = Vec::new();
    let mut widths = Vec::new();
    let mut seen = BTreeSet::new();
    let mut locations = BTreeSet::new();
    for &(id, index) in endpoints {
        let t = nets
            .terminals
            .iter()
            .find(|t| t.component.id == id && t.index == index)
            .ok_or(RouteError::InvalidEndpoint)?;
        widths.push(t.component.port_width(index));
        let include = pinned
            || match guide {
                Some(g) if g.trunk.is_some() => locations.insert(t.point),
                Some(g) if !g.waypoints.is_empty() => true,
                _ => seen.insert(t.net),
            };
        if include {
            terminals.push(t);
        }
    }
    let bits = widths.iter().flatten().copied().next().unwrap_or(1);
    if widths.iter().flatten().any(|&width| width != bits) {
        return Err(RouteError::WidthMismatch(widths));
    }
    if let Some(guide) = guide {
        guide.validate(endpoints.len(), style)?;
    }
    Ok((terminals, bits))
}

/// Inclusive world-space obstruction. A label has separate diagnostic provenance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keepout {
    pub min: Point,
    pub max: Point,
    pub label: Option<RouteLabel>,
}

#[derive(Clone, Copy)]
struct Rect {
    min: Point,
    max: Point,
}

impl Rect {
    fn new(a: Point, b: Point) -> Self {
        Self {
            min: Point::new(a.x.min(b.x), a.y.min(b.y)),
            max: Point::new(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    fn body(c: &Component) -> Self {
        let (min, max) = c.grid_bounds();
        Self { min, max }
    }

    fn contains(self, p: Point) -> bool {
        (self.min.x..=self.max.x).contains(&p.x) && (self.min.y..=self.max.y).contains(&p.y)
    }

    fn touches(self, other: Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
    }

    fn inside(self, p: Point) -> bool {
        self.min.x < p.x && p.x < self.max.x && self.min.y < p.y && p.y < self.max.y
    }
}

// Native documents may contain unsnapped older placements. Never round an
// endpoint or miss a foreign pin or wire end between two adjacent grid points.
fn on_grid(p: Point) -> bool {
    p.x % GRID == 0 && p.y % GRID == 0
}

fn routable(p: Point) -> bool {
    on_grid(p) && p.x.unsigned_abs() <= 1_000_000 && p.y.unsigned_abs() <= 1_000_000
}

#[derive(Clone, Default)]
struct Columns {
    by_x: BTreeMap<i32, Vec<(usize, i32)>>,
    wide: Vec<usize>,
}

impl Columns {
    fn insert(&mut self, i: usize, rect: Rect) {
        let lo = rect.min.x.div_euclid(100);
        let hi = rect.max.x.div_euclid(100);
        if hi - lo > 32 {
            self.wide.push(i);
        } else {
            for col in lo..=hi {
                self.by_x.entry(col).or_default().push((i, lo));
            }
        }
    }

    // Visit each rectangle only in its first column shared with the query.
    fn candidates(&self, area: Rect) -> impl Iterator<Item = usize> {
        let first = area.min.x.div_euclid(100);
        self.by_x
            .range(first..=area.max.x.div_euclid(100))
            .flat_map(move |(&col, indices)| {
                indices
                    .iter()
                    .filter_map(move |&(i, lo)| (col == first || col == lo).then_some(i))
            })
            .chain(self.wide.iter().copied())
    }
}

type CaptionGeometry<'a> = &'a dyn Fn(&Component) -> Vec<crate::LabelEstimate>;

struct Layout<'a> {
    captions: Option<CaptionGeometry<'a>>,
    circuit: &'a Circuit,
    nets: &'a Connectivity<'a>,
    pins: BTreeMap<Point, usize>,
    normals: BTreeMap<Point, Facing>,
    wires: WireIndex<'a>,
    bodies: Vec<(Id, Rect)>,
    keepouts: Vec<(Rect, &'static str, Option<Id>)>,
    text: TextMap,
    objective: Option<Objective>,
    requested: BTreeSet<usize>,
    off_grid: bool,
    attempts: std::cell::RefCell<Attempts>,
    costs: search::Costs<'a>,
    body_index: Columns,
    keepout_index: Columns,
}

impl<'a> Layout<'a> {
    fn new(circuit: &'a Circuit, nets: &'a Connectivity<'a>) -> Self {
        let off_grid = nets.terminals.iter().any(|t| !on_grid(t.point))
            || circuit.wires.iter().any(|w| !on_grid(w.a) || !on_grid(w.b));
        let mut body_index = Columns::default();
        let bodies: Vec<_> = circuit
            .components
            .iter()
            .map(|c| (c.id, Rect::body(c)))
            .collect();
        for (i, (_, body)) in bodies.iter().enumerate() {
            // Frames and callouts allow routes through their bounds. Text still reserves space for legibility.
            if !matches!(circuit.components[i].kind, Kind::Frame | Kind::Callout) {
                body_index.insert(i, *body);
            }
        }
        Self {
            circuit,
            captions: None,
            attempts: Default::default(),
            costs: search::Costs::default(),
            body_index,
            keepout_index: Columns::default(),
            nets,
            normals: nets
                .terminals
                .iter()
                .filter_map(|t| Some((t.point, t.component.port_side(t.index)?)))
                .collect(),
            pins: nets.terminals.iter().map(|t| (t.point, t.net)).collect(),
            wires: WireIndex::new(&circuit.wires),
            bodies,
            keepouts: vec![],
            text: TextMap::default(),
            objective: None,
            requested: BTreeSet::new(),
            off_grid,
        }
    }

    fn exclude<'k>(
        &mut self,
        boxes: impl IntoIterator<Item = &'k Keepout>,
        terminals: &[&Terminal<'_>],
    ) {
        // Resolve electrical ownership once, and only for soft text. An unbound
        // label on a multiport component has no unique terminal to escape from.
        let bindings = std::cell::LazyCell::new(|| {
            let mut map = BTreeMap::new();
            for t in &self.nets.terminals {
                if terminals.iter().any(|port| port.net == t.net) {
                    let escape = terminals
                        .iter()
                        .any(|port| port.component.id == t.component.id && port.index == t.index)
                        .then_some(t.point);
                    map.insert((t.component.id, Some(t.index)), escape);
                    if t.component.ports().len() == 1 {
                        map.insert((t.component.id, None), escape);
                    }
                }
            }
            map
        });
        // Hard rectangles containing a requested terminal stay exempt on this net.
        for k in boxes {
            let rect = Rect::new(k.min, k.max);
            if let Some(label) = k.label.filter(|l| l.soft) {
                let binding = label
                    .owner
                    .and_then(|id| bindings.get(&(id, label.port_index)));
                self.text.insert(rect, label, binding);
            } else if !terminals.iter().any(|t| rect.contains(t.point)) {
                self.keepout_index.insert(self.keepouts.len(), rect);
                self.keepouts.push((
                    rect,
                    if k.label.is_some() {
                        "label_keepout"
                    } else {
                        "keepout"
                    },
                    k.label.and_then(|label| label.owner),
                ));
            }
        }
    }

    fn obstruction(&self, a: Point, b: Point) -> Option<Blocker> {
        let segment = Rect::new(a, b);
        if self.keepouts.is_empty() {
            return None;
        }
        let (rect, reason, component) = self
            .keepout_index
            .candidates(segment)
            .map(|i| self.keepouts[i])
            .find(|(r, ..)| r.touches(segment))?;
        Some(Blocker {
            reason,
            bounds: Some((rect.min, rect.max)),
            point: rect.nearest(b),
            segment: (a, b),
            component,
            wire: None,
            foreign_net: None,
        })
    }

    fn clears_bodies(&self, a: Point, b: Point) -> bool {
        self.blocking_bodies(a, b).next().is_none()
    }

    fn body_candidates(&self, area: Rect) -> impl Iterator<Item = usize> {
        self.body_index.candidates(area)
    }

    fn owns_port(&self, i: usize, p: Point) -> bool {
        self.pins.contains_key(&p) && self.circuit.components[i].ports().contains(&p)
    }

    fn blocking_bodies(&self, a: Point, b: Point) -> impl Iterator<Item = usize> {
        self.body_candidates(Rect::new(a, b)).filter(move |&i| {
            clearance::blocks_body(a, b, self.bodies[i].1, |p| self.owns_port(i, p))
        })
    }
}
