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
    Explicit,
    Blocked,
    GlobalOnly,
    Congested,
    Auto,
}

#[derive(Clone, Debug)]
pub struct BatchConfig {
    pub quality: RouteQuality,
    /// Protect prospective captions even on sheets that currently have no text.
    pub protect_tunnel_captions: bool,
    pub keepouts: Vec<Keepout>,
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
            quality: RouteQuality::Legacy,
            protect_tunnel_captions: false,
            keepouts: vec![],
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
    pub guide: Option<RouteGuide>,
    pub constraints: RouteConstraints,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TapSearch {
    #[default]
    Reject,
    Bounded,
}

#[derive(Clone, Debug, Default)]
pub struct RouteConstraints {
    /// Candidate caps. The host independently verifies the normalized net.
    pub max_crossings: Option<u32>,
    pub max_wire_length: Option<u32>,
    pub max_wire_span: Option<u32>,
    pub keepouts: Vec<Keepout>,
    /// Ordered stops from the root to its projected corridor junction.
    pub approach: Vec<RouteWaypoint>,
    /// The caller orders this terminal first before resolution.
    pub fixed_root: bool,
    pub taps: Vec<((Id, usize), Point)>,
    pub allow_reverse: Option<bool>,
    pub exact_name: bool,
    pub tap_search: TapSearch,
}

impl RouteConstraints {
    pub fn fixed(&self) -> bool {
        self.fixed_root || !self.taps.is_empty()
    }
    pub fn reversible(&self) -> bool {
        !self.fixed() && self.allow_reverse == Some(true)
    }
}

impl RouteError {
    fn in_net(self, index: usize) -> Self {
        Self::InNet {
            attempts: Box::default(),
            trial_index: None,
            index,
            blocked_nets: vec![index],
            error: Box::new(self),
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct NetRoute {
    pub score: Option<RouteScore>,
    /// An unnormalized plan can still require final validation by a host.
    pub exceeds_limits: bool,
    pub label_hits: Vec<LabelHit>,
    pub route: Route,
    pub recovered: bool,
    pub recovery_strategy: Option<&'static str>,
    pub attempts: Attempts,
    pub crossings: usize,
    pub span: u64,
    pub trial_index: usize,
    pub reversed: bool,
    pub pass: u8,
    pub crossing_cost: u64,
    pub turn_cost: u64,
    pub pop_limit: usize,
    pub tunnel_trigger: Option<&'static str>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct BatchRoute {
    /// Outcomes are in request order regardless of routing priority.
    pub nets: Vec<NetRoute>,
    /// Crossings involving at least one new wire, counted once per point.
    pub total_crossings: usize,
}

struct Job<'a> {
    allow_boundary_hug: bool,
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

struct Trial<'a> {
    captions: Option<CaptionGeometry<'a>>,
    frozen_components: usize,
    preset: RoutePreset,
    owners: &'a [Option<usize>],
    escapes: &'a [clearance::Escape],
    pending: &'a BTreeSet<usize>,
    history: &'a BTreeMap<Point, u64>,
    pass: u8,
}

impl BatchConfig {
    fn plan(
        &self,
        c: &Circuit,
        job: &Job<'_>,
        trial: &Trial<'_>,
        decision: &mut NetRoute,
        attempts: &mut Attempts,
    ) -> Result<Route, RouteError> {
        let topology = c.connectivity();
        let endpoints = &job.request.endpoints;
        let reversed;
        let endpoints = if decision.reversed {
            reversed = endpoints.iter().rev().copied().collect::<Vec<_>>();
            &reversed
        } else {
            endpoints
        };
        let (terminals, bits) = resolve(
            &topology,
            endpoints,
            job.request.guide.as_ref(),
            job.request.style,
            !job.request.constraints.taps.is_empty(),
        )?;
        let mut layout = Layout::new(c, &topology);
        layout.exclude(
            self.keepouts
                .iter()
                .chain(&job.request.constraints.keepouts),
            &terminals,
        );
        layout.captions = trial.captions;
        layout.reserve_captions(trial.frozen_components);
        for escape in trial.escapes {
            if trial.pending.contains(&escape.job) && !job.original.contains(&escape.net) {
                escape.reserve(&mut layout, &terminals);
            }
        }
        let pass = trial.pass;
        let (crossing, mut turn) = self.preset.prices();
        if self.quality == RouteQuality::Tidy {
            turn = trial.preset.prices().1;
        }
        if self.quality == RouteQuality::Tidy {
            layout.requested = terminals.iter().map(|t| t.net).collect();
            let pair = (terminals.len() == 2
                && terminals.iter().all(|t| t.component.kind != Kind::Tunnel)
                && topology
                    .terminals
                    .iter()
                    .filter(|t| layout.requested.contains(&t.net))
                    .count()
                    == 2
                && terminals[0].point != terminals[1].point)
                .then(|| [terminals[0].point, terminals[1].point]);
            let caps = &job.request.constraints;
            layout.objective = Some(Objective {
                preset: trial.preset,
                pair,
                crossing_limit: self
                    .max_crossings
                    .into_iter()
                    .chain(caps.max_crossings)
                    .min(),
                length_limit: caps.max_wire_length,
            });
        }
        layout.costs = search::Costs {
            allow_boundary_hug: job.allow_boundary_hug,
            crossing: crossing + u64::from(pass) * 80,
            turn,
            history: (pass > 0).then_some(trial.history),
            pops: if pass == 0 { search::MAX_POPS } else { 12_000 },
        };
        decision.crossing_cost = layout.costs.crossing;
        decision.turn_cost = layout.costs.turn;
        decision.pop_limit = layout.costs.pops;
        decision.tunnel_trigger = None;
        layout.attempts.get_mut().pass = decision.pass;
        layout.attempts.get_mut().reversed = decision.reversed;
        let result = (|| {
            if job.request.constraints.fixed() || !job.request.constraints.approach.is_empty() {
                return layout.constrained(
                    &terminals,
                    job.request.guide.as_ref(),
                    &job.request.constraints,
                );
            }
            if terminals.len() == 1 {
                return Ok(Route::default());
            }
            if let Some(guide) = &job.request.guide {
                return layout.guided(&terminals, guide);
            }
            let policy = self.tunnel_policy;
            let wire_only = self.preset == RoutePreset::ZeroTunnel
                || policy == TunnelMode::Never
                || job.request.style == Some(RouteStyle::Wire);
            let tunnel_only = job.request.style == Some(RouteStyle::Tunnel)
                || (policy == TunnelMode::GlobalOnly
                    && job.fanout >= self.max_fanout_direct.unwrap_or(8));
            if wire_only
                || (matches!(policy, TunnelMode::GlobalOnly | TunnelMode::Explicit) && !tunnel_only)
            {
                return layout.tree(&terminals);
            }
            let automatic = policy == TunnelMode::Auto && !tunnel_only;
            let tunnels = || {
                let name = label(c, job.request.name.as_deref());
                if job.request.constraints.exact_name
                    && (name.is_none() || name != job.request.name)
                {
                    return Err(RouteError::InvalidTunnelName);
                }
                layout.tunnels(&terminals, bits, name.as_deref(), automatic)
            };
            if tunnel_only {
                decision.tunnel_trigger = Some(if job.request.style == Some(RouteStyle::Tunnel) {
                    "explicit"
                } else {
                    "global_fanout"
                });
                return tunnels();
            }

            if policy == TunnelMode::Blocked {
                return match layout.tree(&terminals) {
                    Err(e) if e.blocked() => {
                        decision.tunnel_trigger = Some("blocked");
                        tunnels()
                    }
                    result => result,
                };
            }
            let exceeds_limit = self
                .max_wire_span
                .is_some_and(|max| job.span > u64::from(max))
                || self.max_fanout_direct.is_some_and(|max| job.fanout > max);
            let exceeds_default = automatic
                && ((self.max_wire_span.is_none() && job.span > 1600)
                    || (self.max_fanout_direct.is_none() && job.fanout > 10));
            // Try preferred stubs first on long/global Auto nets. If labels
            // cannot fit, keep direct wiring available within explicit limits.
            let trigger = if job.span
                > u64::from(
                    self.max_wire_span
                        .unwrap_or(if automatic { 1600 } else { u32::MAX }),
                ) {
                "span"
            } else {
                "fanout"
            };
            if automatic && (exceeds_limit || exceeds_default) {
                decision.tunnel_trigger = Some(trigger);
                match tunnels() {
                    Err(e) if e.blocked() && !exceeds_limit => {
                        let route = layout.tree(&terminals)?;
                        if self
                            .max_crossings
                            .is_some_and(|limit| layout.over_budget(&route, &terminals, limit))
                        {
                            return Err(e);
                        }
                        return Ok(route);
                    }
                    result => return result,
                }
            }
            match layout.tree(&terminals) {
                Ok(route) if !exceeds_limit => {
                    let limit = self.max_crossings.or(automatic.then_some(14));
                    if limit.is_none_or(|max| !layout.over_budget(&route, &terminals, max)) {
                        return Ok(route);
                    }
                    decision.tunnel_trigger = Some("crossings");
                    match tunnels() {
                        Err(e) if e.blocked() && automatic && self.max_crossings.is_none() => {
                            Ok(route)
                        }
                        result => result,
                    }
                }
                Ok(_) => {
                    decision.tunnel_trigger = Some(trigger);
                    tunnels()
                }
                Err(e) if e.blocked() => {
                    decision.tunnel_trigger = Some("blocked");
                    tunnels()
                }
                Err(e) => Err(e),
            }
        })();
        if let Ok(route) = &result {
            decision.label_hits.clear();
            let soft_text = layout
                .text
                .assess(&route.wires, |hit| decision.label_hits.push(hit));
            if layout.objective.is_some() {
                decision.score = Some(RouteScore {
                    soft_text,
                    boundary_hug: layout.boundary_cost(&route.wires),
                    ..Default::default()
                });
            }
        }
        let mut trace = layout.attempts.into_inner();
        // Temporary wire IDs are local to this candidate. Resolve them
        // before merging evidence across trials with different routing orders.
        for (wire, owner) in c.wires.iter().zip(trial.owners) {
            if let Some(index) = owner
                && trace.wire_hits.contains(&wire.id)
            {
                trace.neighbors.insert(*index);
            }
        }
        trace.wire_hits.clear();
        attempts.append(trace);
        if result.as_ref().is_ok_and(|route| route.tunnels.is_empty()) {
            decision.tunnel_trigger = None;
        }
        result
    }
}

impl Layout<'_> {
    fn over_budget(&self, route: &Route, terminals: &[&Terminal<'_>], limit: u32) -> bool {
        let mut crossed = BTreeSet::new();
        for &(a, b) in &route.wires {
            for (i, &wire) in self.circuit.wires.iter().enumerate() {
                if let Some(p) = metrics::intersection(a, b, wire)
                    && !terminals.iter().any(|t| t.net == self.nets.wire_nets[i])
                    && crossed.insert(p)
                    && crossed.len() > limit as usize
                {
                    return true;
                }
            }
        }
        false
    }
}

#[derive(Default)]
struct Candidate {
    plan: BatchRoute,
    blocked: BTreeMap<usize, RouteError>,
    segments: usize,
    tunnels: usize,
    violations: BTreeSet<usize>,
    total: u64,
    length: u64,
    retry: Vec<usize>,
}

impl Candidate {
    fn exhausted(&self) -> bool {
        self.blocked.values().any(|e| {
            matches!(e, RouteError::SearchFailed(f)
                if matches!(f.reason, "budget_exhausted" | "window_exhausted"))
        })
    }

    fn score(&self) -> (usize, usize, usize, u64) {
        (
            self.blocked.len(),
            self.plan.total_crossings,
            self.segments,
            self.length,
        )
    }

    fn prefer(&self, old: &Self, floors: &[usize], tidy: bool) -> bool {
        if !tidy {
            return self.score() < old.score();
        }
        let over = |c: &Self| {
            c.plan
                .nets
                .iter()
                .zip(floors)
                .filter(|(n, x)| n.crossings > x.saturating_add(1))
                .count()
        };
        let rank = |c: &Self| (c.blocked.len(), c.violations.len(), over(c), c.tunnels);
        if rank(self) != rank(old) {
            return rank(self) < rank(old);
        }
        for (new, prior) in self.plan.nets.iter().zip(&old.plan.nets) {
            if new.crossings > prior.crossings
                && new
                    .score
                    .zip(prior.score)
                    .is_some_and(|(a, b)| a.total >= b.total)
            {
                return false;
            }
        }
        let stable = |n: &NetRoute| n.trial_index;
        (self.total, self.plan.total_crossings)
            .cmp(&(old.total, old.plan.total_crossings))
            .then_with(|| {
                self.plan
                    .nets
                    .iter()
                    .map(stable)
                    .cmp(old.plan.nets.iter().map(stable))
            })
            .then_with(|| {
                self.plan
                    .nets
                    .iter()
                    .map(|n| &n.route.wires)
                    .cmp(old.plan.nets.iter().map(|n| &n.route.wires))
            })
            .is_lt()
    }

    fn assess(
        &mut self,
        c: &Circuit,
        owners: &[Option<usize>],
        history: &mut BTreeMap<Point, u64>,
        jobs: &[Job<'_>],
        config: &BatchConfig,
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
        if config.quality == RouteQuality::Tidy {
            // Measure both ends, including junctions formed by subsequent taps.
            let metrics = c.route_measurements();
            let ports: BTreeMap<_, _> = topology
                .terminals
                .iter()
                .map(|t| ((t.component.id, t.index), t.net))
                .collect();
            let mut counted = BTreeSet::new();
            for (i, net) in self.plan.nets.iter_mut().enumerate() {
                let Some(score) = &mut net.score else {
                    continue;
                };
                let request = jobs[i].request;
                let id = ports[&request.endpoints[0]];
                let m = &metrics.top_longest_nets[id];
                let q = m.quality.as_ref().unwrap();
                score.price(
                    config.preset,
                    m.wire_length,
                    m.crossings,
                    q.counts.bends,
                    q.counts.forward_backtracks,
                    q.endpoint_span,
                );
                self.tunnels += net.route.tunnels.len();
                self.total += score.boundary_hug + score.soft_text;
                if counted.insert(id) {
                    self.total += score.total - score.boundary_hug - score.soft_text;
                }
                net.exceeds_limits = false;
                let caps = &request.constraints;
                if caps
                    .max_crossings
                    .into_iter()
                    .chain(config.max_crossings)
                    .any(|max| m.crossings > max as usize)
                    || caps
                        .max_wire_length
                        .is_some_and(|max| m.wire_length > u64::from(max))
                    || caps
                        .max_wire_span
                        .is_some_and(|max| m.span > u64::from(max))
                {
                    net.exceeds_limits = true;
                    self.violations.insert(i);
                }
            }
        }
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
            if self.blocked.contains_key(&i)
                || (net.route.tunnels.is_empty()
                    && (net.crossings > 0
                        || length > net.span * 2
                        || net.score.is_some_and(|s| s.flagged())))
            {
                self.retry.push(i);
            }
        }
        self.retry.sort_by_key(|&i| {
            (
                !self.blocked.contains_key(&i),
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

/// Plan without mutating the caller's circuit. Pin guides before short local nets.
/// Later passes retry a bounded set of conflicts and their dependent taps.
pub fn route_batch(
    circuit: &Circuit,
    requests: &[NetRequest],
    config: &BatchConfig,
) -> Result<BatchRoute, RouteError> {
    route_batch_ordered(circuit, requests, config, true)
}

/// Request order replays every net in sequence on each negotiation pass.
pub fn route_batch_ordered(
    circuit: &Circuit,
    requests: &[NetRequest],
    config: &BatchConfig,
    request_order: bool,
) -> Result<BatchRoute, RouteError> {
    let plan = route_batch_with_labels(
        circuit,
        requests,
        config,
        request_order,
        &Component::estimated_labels,
    )?;
    if let Some(i) = plan.nets.iter().position(|n| n.exceeds_limits) {
        return Err(RouteError::Blocked.in_net(i));
    }
    Ok(plan)
}

/// The host can supply measured geometry for newly proposed tunnel captions.
/// Ordinary legacy jobs never call the provider. The caller must enforce caps
/// on the normalized graph, including later patch operations. An over-limit
/// provisional winner is flagged for precise host-side diagnostics.
pub fn route_batch_with_labels(
    circuit: &Circuit,
    requests: &[NetRequest],
    config: &BatchConfig,
    request_order: bool,
    geometry: CaptionGeometry<'_>,
) -> Result<BatchRoute, RouteError> {
    let protect_captions = config.protect_tunnel_captions
        || config.quality == RouteQuality::Tidy
        || config
            .keepouts
            .iter()
            .chain(requests.iter().flat_map(|r| &r.constraints.keepouts))
            .any(|k| k.label.is_some_and(|l| l.soft));
    let topology = circuit.connectivity();
    let mut jobs = Vec::new();
    let mut escapes = Vec::new();
    let mut adjacent = BTreeMap::<usize, Vec<usize>>::new();
    for (i, request) in requests.iter().enumerate() {
        if !(2..=64).contains(&request.endpoints.len()) {
            return Err(RouteError::InvalidEndpoint.in_net(i));
        }
        if (request.style == Some(RouteStyle::Tunnel)
            && (request.constraints.fixed()
                || matches!(
                    config.tunnel_policy,
                    TunnelMode::Never | TunnelMode::Blocked
                )
                || config.preset == RoutePreset::ZeroTunnel))
            || (request.constraints.fixed() && request.constraints.allow_reverse == Some(true))
        {
            return Err(RouteError::InvalidEndpoint.in_net(i));
        }
        let (terminals, _) = resolve(
            &topology,
            &request.endpoints,
            request.guide.as_ref(),
            request.style,
            !request.constraints.taps.is_empty(),
        )
        .map_err(|e| e.in_net(i))?;
        escapes.extend(
            terminals
                .iter()
                .filter_map(|t| clearance::Escape::dense(i, t)),
        );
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
            allow_boundary_hug: false,
            request,
            span,
            fanout: endpoints.len() as u32,
            original,
        });
    }
    let mut order: Vec<_> = (0..jobs.len()).collect();
    if !request_order {
        order.sort_by_key(|&i| {
            if jobs[i].request.guide.is_some() {
                (false, 0, 0, i)
            } else {
                (true, jobs[i].span, jobs[i].fanout, i)
            }
        });
    }
    let initial_order = order.clone();
    let mut best: Option<Candidate> = None;
    let mut history = BTreeMap::new();
    let mut attempts = vec![Attempts::default(); jobs.len()];
    let mut stale = 0;
    let mut floors = vec![usize::MAX; jobs.len()];
    let tidy = config.quality == RouteQuality::Tidy;
    let passes = config.congestion_passes.clamp(1, 16);
    // Even one-pass optimized batches may reopen a blocked local channel
    // twice. Explicit request order never promotes a later job.
    let mut promotions = 0;
    'passes: for pass in 0..passes.saturating_add(2) {
        let promote = !request_order && best.as_ref().is_some_and(Candidate::exhausted);
        if promote && promotions == 2 {
            break;
        }
        if pass >= passes && !promote {
            break;
        }
        if promote {
            promotions += 1;
        }
        let mut c = circuit.clone();
        let mut owners = vec![None; c.wires.len()];
        let mut candidate = Candidate::default();
        candidate
            .plan
            .nets
            .resize_with(jobs.len(), NetRoute::default);
        if let Some(old) = &best {
            // Once both windows have exhausted the search budget, give a
            // blocked leg a bounded last resort on its next negotiation pass.
            for (&i, error) in &old.blocked {
                if matches!(error, RouteError::SearchFailed(f) if f.reason == "budget_exhausted") {
                    jobs[i].allow_boundary_hug = true;
                }
            }
            if old.retry.is_empty() || stale >= 2 {
                break;
            }
            if !request_order {
                order = if !old.blocked.is_empty() {
                    old.blocked.keys().copied().collect()
                } else {
                    old.retry.iter().copied().take(48).collect()
                };
                // If a leg failed, free nearby routes too so it gets first choice.
                for &i in old.blocked.keys() {
                    if order.len() >= 64 {
                        break;
                    }
                    let mut points: Vec<_> = topology
                        .terminals
                        .iter()
                        .filter(|t| jobs[i].original.contains(&t.net))
                        .map(|t| t.point)
                        .collect();
                    // A boxed-in source needs its local channel reopened. Avoid
                    // displacing other routes near distant, reachable terminals.
                    if let RouteError::SearchFailed(f) = &old.blocked[&i]
                        && f.reason == "window_exhausted"
                        && let Some(p) = f.start
                    {
                        points = vec![p];
                    }
                    for (j, net) in old.plan.nets.iter().enumerate() {
                        if order.len() >= 64 {
                            break;
                        }
                        if jobs[j].request.guide.is_none()
                            && !order.contains(&j)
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
                // Follow dependencies through pinned links, but never rip them up.
                order.retain(|&i| {
                    jobs[i].request.guide.is_none() && jobs[i].request.constraints.taps.is_empty()
                });
                selected.retain(|&i| {
                    jobs[i].request.guide.is_none() && jobs[i].request.constraints.taps.is_empty()
                });
                for (i, net) in old.plan.nets.iter().enumerate() {
                    if selected.contains(&i) {
                        continue;
                    }
                    candidate.plan.nets[i] = net.clone();
                    if old.blocked.contains_key(&i) {
                        candidate.blocked.insert(i, old.blocked[&i].clone());
                    }
                    apply(&mut c, &mut owners, i, &net.route);
                }
            }
        }
        // Recover feasibility before spending search effort on crossing
        // reductions. Inflate costs only after obtaining a complete plan.
        let negotiation = if best.as_ref().is_none_or(|b| !b.blocked.is_empty()) {
            0
        } else {
            pass
        };
        let mut pending: BTreeSet<_> = order.iter().copied().collect();
        for (trial_index, &i) in order.iter().enumerate() {
            pending.remove(&i);
            let trial = Trial {
                captions: protect_captions.then_some(geometry),
                frozen_components: circuit.components.len(),
                preset: config.preset,
                owners: &owners,
                escapes: &escapes,
                pending: &pending,
                history: &history,
                pass: negotiation,
            };
            let net = &mut candidate.plan.nets[i];
            net.span = jobs[i].span;
            net.trial_index = trial_index;
            net.pass = pass;
            let job = &jobs[i];
            if tidy && pass > 0 {
                attempts[i].retries += 1;
            }
            let route = config
                .plan(&c, job, &trial, net, &mut attempts[i])
                .or_else(|error| {
                    if !error.blocked()
                        || job.request.guide.is_some()
                        || !job.request.constraints.reversible()
                        || negotiation != 0
                    {
                        return Err(error);
                    }
                    // A different root changes both the first leg and subsequent taps.
                    net.reversed = true;
                    config.plan(&c, job, &trial, net, &mut attempts[i])
                })
                .or_else(|error| {
                    let exhausted = matches!(&error, RouteError::SearchFailed(f)
                        if f.reason == "budget_exhausted");
                    if config.preset != RoutePreset::LowCrossing || negotiation != 0 || !exhausted {
                        return Err(error);
                    }
                    // Change costs only, retaining every policy and the normal
                    // 40k-pop per-leg cap. Never relax geometric exclusions.
                    let relaxed = BatchConfig {
                        preset: RoutePreset::Balanced,
                        ..config.clone()
                    };
                    let route = relaxed.plan(&c, job, &trial, net, &mut attempts[i])?;
                    net.recovery_strategy = Some("balanced_crossing_cost");
                    Ok(route)
                });
            match route {
                Ok(route) => {
                    if let Some(old) = &best {
                        net.recovery_strategy = net
                            .recovery_strategy
                            .or(old.plan.nets[i].recovery_strategy)
                            .or_else(|| {
                                (promote && old.blocked.contains_key(&i))
                                    .then_some("promote_blocked_net")
                            });
                    }
                    net.recovered = net.recovery_strategy.is_some();
                    apply(&mut c, &mut owners, i, &route);
                    net.route = route;
                }
                Err(error)
                    if error.blocked()
                        && job.request.guide.is_none()
                        && job.request.constraints.taps.is_empty() =>
                {
                    candidate.blocked.insert(i, error);
                    // A partial plan can never beat a complete one.
                    if best.as_ref().is_some_and(|b| b.blocked.is_empty()) {
                        stale += 1;
                        continue 'passes;
                    }
                }
                Err(_) if tidy && best.as_ref().is_some_and(|b| b.blocked.is_empty()) => {
                    stale += 1;
                    continue 'passes;
                }
                Err(error) => {
                    return Err(RouteError::InNet {
                        attempts: Box::new(std::mem::take(&mut attempts[i])),
                        index: i,
                        trial_index: Some(trial_index),
                        blocked_nets: vec![i],
                        error: Box::new(error),
                    });
                }
            }
        }
        // A plan with too many bends cannot be committed. Spend the remaining
        // negotiation passes rebuilding from the unchanged input with optional
        // clearance relaxed. Keep the same search, tap and document limits.
        let oversized = c.wires.len() + c.components.len() > crate::MAX_CIRCUIT_ITEMS;
        if oversized && best.as_ref().is_some_and(|b| b.blocked.is_empty()) {
            // Do not discard a feasible plan to improve its crossing count.
            stale += 1;
            continue;
        }
        if oversized && pass + 1 < passes && jobs.iter().any(|j| !j.allow_boundary_hug) {
            for job in &mut jobs {
                job.allow_boundary_hug = true;
            }
            order.clone_from(&initial_order);
            best = None;
            stale = 0;
            history.clear();
            continue;
        }
        candidate.assess(&c, &owners, &mut history, &jobs, config);
        if tidy && candidate.blocked.is_empty() && !oversized && candidate.violations.is_empty() {
            for (floor, net) in floors.iter_mut().zip(&candidate.plan.nets) {
                *floor = (*floor).min(net.crossings);
            }
        }
        candidate.retry.retain(|&i| {
            jobs[i].request.guide.is_none() && jobs[i].request.constraints.taps.is_empty()
        });
        let better = best
            .as_ref()
            .is_none_or(|b| candidate.prefer(b, &floors, tidy));
        if tidy && let Some(prior) = &best {
            let loser = if better { prior } else { &candidate };
            for (i, (trace, net)) in attempts.iter_mut().zip(&loser.plan.nets).enumerate() {
                if net.score != (if better { &candidate } else { prior }).plan.nets[i].score {
                    trace.losing_score = net.score.or(trace.losing_score);
                }
                if loser.violations.contains(&i) {
                    trace.failed_constraints.insert("hard_limits");
                }
                if net.crossings > floors[i].saturating_add(1) {
                    trace.failed_constraints.insert("crossing_allowance");
                }
            }
        }
        if better {
            best = Some(candidate);
            stale = 0;
        } else {
            stale += 1;
        }
    }
    let mut best = best.unwrap();
    if best.blocked.is_empty() {
        for (net, trace) in best.plan.nets.iter_mut().zip(attempts) {
            net.attempts = trace;
        }
        Ok(best.plan)
    } else {
        let blocked_nets = best.blocked.keys().copied().collect();
        let (index, error) = best.blocked.into_iter().next().unwrap();
        Err(RouteError::InNet {
            attempts: Box::new(std::mem::take(&mut attempts[index])),
            trial_index: Some(best.plan.nets[index].trial_index),
            index,
            blocked_nets,
            error: Box::new(error),
        })
    }
}
