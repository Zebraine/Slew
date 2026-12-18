//! Negotiated batch routing. Rebuild each candidate from the immutable
//! input and held routes, so a failed leg never leaks a partial tree.
use super::*;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutePreset {
    Compact,
    #[default]
    Balanced,
    LowCrossing,
    ZeroTunnel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunnelMode {
    #[default]
    Never,
    GlobalOnly,
    Congested,
    Auto,
}

#[derive(Clone, Copy, Debug)]
pub struct BatchConfig {
    pub preset: RoutePreset,
    pub tunnel_policy: TunnelMode,
    pub max_wire_span: Option<u32>,
    pub max_crossings: Option<u32>,
    pub max_fanout_direct: Option<u32>,
    pub congestion_passes: u8,
}
impl Default for BatchConfig {
    fn default() -> Self {
        Self {
            preset: RoutePreset::Balanced,
            tunnel_policy: TunnelMode::Never,
            max_wire_span: None,
            max_crossings: None,
            max_fanout_direct: None,
            congestion_passes: 4,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct NetRequest {
    pub endpoints: Vec<(Id, usize)>,
    pub name: Option<String>,
    pub style: Option<RouteStyle>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct NetRoute {
    pub route: Route,
    pub crossings: usize,
    pub span: u64,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct BatchRoute {
    /// Outcomes are in request order regardless of routing priority.
    pub nets: Vec<NetRoute>,
    /// Crossings involving at least one new wire, counted once per point.
    pub total_crossings: usize,
}

struct Job<'a> {
    request: &'a NetRequest,
    span: u64,
    fanout: u32,
    original: BTreeSet<usize>,
}

fn label(c: &Circuit, requested: Option<&str>) -> Option<String> {
    let name = requested?.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return None;
    }
    let used: BTreeSet<_> = c
        .components
        .iter()
        .filter(|c| c.kind == Kind::Tunnel)
        .map(|c| c.label.as_str())
        .collect();
    if !used.contains(name) {
        return Some(name.to_owned());
    }
    (2..)
        .map(|i| {
            let suffix = format!("_{i}");
            let mut prefix: String = name.chars().take(64 - suffix.len()).collect();
            prefix.push_str(&suffix);
            prefix
        })
        .find(|s| !used.contains(s.as_str()))
}

impl BatchConfig {
    fn plan(
        &self,
        c: &Circuit,
        job: &Job<'_>,
        history: &BTreeMap<Point, u64>,
        pass: u8,
    ) -> Result<Route, RouteError> {
        let topology = c.connectivity();
        let (terminals, bits) = resolve(&topology, &job.request.endpoints)?;
        if terminals.len() == 1 {
            return Ok(Route::default());
        }
        let mut layout = Layout::new(c, &topology);
        let (crossing, turn) = match self.preset {
            RoutePreset::Compact => (3, 25),
            RoutePreset::LowCrossing => (80, 10),
            _ => (8, 15),
        };
        layout.costs = search::Costs {
            crossing: crossing + u64::from(pass) * 80,
            turn,
            history: Some(history),
            pops: 12_000,
        };
        let policy = self.tunnel_policy;
        let wire_only = self.preset == RoutePreset::ZeroTunnel
            || policy == TunnelMode::Never
            || job.request.style == Some(RouteStyle::Wire);
        let tunnel_only = job.request.style == Some(RouteStyle::Tunnel)
            || (policy == TunnelMode::GlobalOnly
                && job.fanout >= self.max_fanout_direct.unwrap_or(8));
        if wire_only || (policy == TunnelMode::GlobalOnly && !tunnel_only) {
            return layout.tree(&terminals);
        }
        let auto = policy == TunnelMode::Auto;
        let exceeds = job.span
            > u64::from(
                self.max_wire_span
                    .unwrap_or(if auto { 1600 } else { u32::MAX }),
            )
            || job.fanout
                > self
                    .max_fanout_direct
                    .unwrap_or(if auto { 10 } else { u32::MAX });
        if !(tunnel_only || auto && exceeds) {
            match layout.tree(&terminals) {
                Ok(route) if !exceeds => {
                    let max = self
                        .max_crossings
                        .unwrap_or(if auto { 14 } else { u32::MAX });
                    if max == u32::MAX {
                        return Ok(route);
                    }
                    let foreign =
                        |i: usize| !terminals.iter().any(|t| t.net == topology.wire_nets[i]);
                    let count = route
                        .wires
                        .iter()
                        .flat_map(|&(a, b)| {
                            c.wires.iter().enumerate().filter_map(move |(i, &w)| {
                                metrics::intersection(a, b, w).filter(|_| foreign(i))
                            })
                        })
                        .take(max as usize + 1)
                        .count();
                    if count <= max as usize {
                        return Ok(route);
                    }
                }
                Ok(_) | Err(RouteError::Blocked) => {}
                Err(e) => return Err(e),
            }
        }
        let name = label(c, job.request.name.as_deref());
        layout.tunnels(&terminals, bits, name.as_deref())
    }
}

#[derive(Default)]
struct Candidate {
    plan: BatchRoute,
    blocked: BTreeSet<usize>,
    segments: usize,
    length: u64,
    retry: Vec<usize>,
}

impl Candidate {
    fn score(&self) -> (usize, usize, usize, u64) {
        (
            self.blocked.len(),
            self.plan.total_crossings,
            self.segments,
            self.length,
        )
    }

    fn assess(
        &mut self,
        c: &Circuit,
        owners: &[Option<usize>],
        history: &mut BTreeMap<Point, u64>,
    ) {
        let topology = c.connectivity();
        for net in &mut self.plan.nets {
            net.crossings = 0;
        }
        self.plan.total_crossings = 0;
        metrics::crossings(c, &topology, |i, j, p| {
            if owners[i].is_none() && owners[j].is_none() {
                return;
            }
            self.plan.total_crossings += 1;
            for index in [owners[i], owners[j]].into_iter().flatten() {
                self.plan.nets[index].crossings += 1;
            }
            *history.entry(p).or_default() += 120;
        });
        self.retry.clear();
        self.segments = 0;
        self.length = 0;
        for (i, net) in self.plan.nets.iter().enumerate() {
            let length: u64 = net
                .route
                .wires
                .iter()
                .map(|&(a, b)| metrics::length(a, b))
                .sum();
            self.length += length;
            self.segments += net.route.wires.len();
            if self.blocked.contains(&i)
                || (net.route.tunnels.is_empty() && (net.crossings > 0 || length > net.span * 2))
            {
                self.retry.push(i);
            }
        }
        self.retry.sort_by_key(|&i| {
            (
                !self.blocked.contains(&i),
                Reverse(self.plan.nets[i].crossings),
                i,
            )
        });
    }
}

fn apply(c: &mut Circuit, owners: &mut Vec<Option<usize>>, index: usize, route: &Route) {
    for tunnel in &route.tunnels {
        c.add_component(tunnel.clone());
    }
    for &(a, b) in &route.wires {
        c.add_wire(a, b);
    }
    owners.resize(c.wires.len(), Some(index));
}

/// Plan without mutating the caller's circuit. Route short local nets first.
/// Later passes retry a bounded set of conflicts and their dependent taps.
pub fn route_batch(
    circuit: &Circuit,
    requests: &[NetRequest],
    config: &BatchConfig,
) -> Result<BatchRoute, RouteError> {
    let topology = circuit.connectivity();
    let mut jobs = Vec::new();
    let mut adjacent = BTreeMap::<usize, Vec<usize>>::new();
    for (i, request) in requests.iter().enumerate() {
        if !(2..=64).contains(&request.endpoints.len()) {
            return Err(RouteError::InvalidEndpoint);
        }
        let (terminals, _) = resolve(&topology, &request.endpoints)?;
        let original: BTreeSet<_> = terminals.iter().map(|t| t.net).collect();
        for &net in &original {
            adjacent.entry(net).or_default().push(i);
        }
        let endpoints: BTreeSet<_> = request.endpoints.iter().copied().collect();
        let span = metrics::span(
            topology
                .terminals
                .iter()
                .filter(|t| endpoints.contains(&(t.component.id, t.index)))
                .map(|t| t.point),
        );
        jobs.push(Job {
            request,
            span,
            fanout: endpoints.len() as u32,
            original,
        });
    }
    let mut order: Vec<_> = (0..jobs.len()).collect();
    order.sort_by_key(|&i| (jobs[i].span, jobs[i].fanout, i));
    let mut best: Option<Candidate> = None;
    let mut history = BTreeMap::new();
    let mut stale = 0;
    for pass in 0..config.congestion_passes.clamp(1, 16) {
        let mut c = circuit.clone();
        let mut owners = vec![None; c.wires.len()];
        let mut candidate = Candidate::default();
        candidate
            .plan
            .nets
            .resize_with(jobs.len(), NetRoute::default);
        if let Some(old) = &best {
            if old.retry.is_empty() || stale >= 2 {
                break;
            }
            order = old.retry.iter().copied().take(48).collect();
            // If a leg failed, free nearby routes too so it gets first choice.
            for &i in &old.blocked {
                if order.len() >= 64 {
                    break;
                }
                let points: Vec<_> = topology
                    .terminals
                    .iter()
                    .filter(|t| jobs[i].original.contains(&t.net))
                    .map(|t| t.point)
                    .collect();
                for (j, net) in old.plan.nets.iter().enumerate() {
                    if order.len() >= 64 {
                        break;
                    }
                    if !order.contains(&j)
                        && net.route.wires.iter().any(|&(a, b)| {
                            points.iter().any(|&p| Rect::new(a, b).distance(p) <= 100)
                        })
                    {
                        order.push(j);
                    }
                }
            }
            if pass % 2 == 1 && old.blocked.is_empty() {
                order.reverse();
            }
            // Taps that depend on a ripped-up trunk must move with it.
            let mut selected: BTreeSet<_> = order.iter().copied().collect();
            let mut visited = BTreeSet::new();
            let mut cursor = 0;
            while cursor < order.len() {
                for &net in &jobs[order[cursor]].original {
                    if visited.insert(net) {
                        for &j in &adjacent[&net] {
                            if selected.insert(j) {
                                order.push(j);
                            }
                        }
                    }
                }
                cursor += 1;
            }
            for (i, net) in old.plan.nets.iter().enumerate() {
                if selected.contains(&i) {
                    continue;
                }
                candidate.plan.nets[i] = net.clone();
                if old.blocked.contains(&i) {
                    candidate.blocked.insert(i);
                }
                apply(&mut c, &mut owners, i, &net.route);
            }
        }
        for &i in &order {
            let net = &mut candidate.plan.nets[i];
            net.span = jobs[i].span;
            match config.plan(&c, &jobs[i], &history, pass) {
                Ok(route) => {
                    apply(&mut c, &mut owners, i, &route);
                    net.route = route;
                }
                Err(RouteError::Blocked) => {
                    candidate.blocked.insert(i);
                }
                Err(error) => return Err(error),
            }
        }
        candidate.assess(&c, &owners, &mut history);
        if best.as_ref().is_none_or(|b| candidate.score() < b.score()) {
            best = Some(candidate);
            stale = 0;
        } else {
            stale += 1;
        }
    }
    let best = best.unwrap();
    if best.blocked.is_empty() {
        Ok(best.plan)
    } else {
        Err(RouteError::Blocked)
    }
}
