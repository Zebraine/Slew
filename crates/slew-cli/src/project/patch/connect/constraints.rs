//! Explicit route decisions are resolved once. Final caps are checked only after all edits.
use super::*;
use crate::policy::HardLimits;
use routing::RouteConstraints;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Request,
    Optimized,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum NameMode {
    Exact,
    Automatic,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tap {
    #[serde(alias = "target")]
    endpoint: Endpoint,
    at: Value,
}
#[derive(Default, Debug, Deserialize, Serialize)]
pub struct Controls {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) forbid_dangling: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    root: Option<Endpoint>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    taps: Option<Vec<Tap>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    name_mode: Option<NameMode>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    allow_reverse: Option<bool>,
    #[serde(default)]
    tap_search: routing::TapSearch,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) hard_limits: Option<HardLimits>,
}

impl Controls {
    // The resolved port list may have been rotated to put the selected
    // root first. Report the index and selector in the caller's order.
    pub(super) fn attribute_tap<'a>(
        &self,
        e: &mut Error,
        project: &Project,
        owner: Id,
        aliases: &Aliases,
        mut endpoints: impl Iterator<Item = &'a Endpoint>,
    ) {
        if let Some(index) = e.details["tap_index"].as_u64()
            && let Some(tap) = self.taps.as_ref().and_then(|t| t.get(index as usize))
            && let Ok(port) = tap.endpoint.resolve(project, owner, aliases)
        {
            e.details["selector"] = json!(tap.endpoint);
            e.details["endpoint_index"] = json!(
                endpoints.position(|p| p.resolve(project, owner, aliases).ok() == Some(port))
            );
        }
    }

    pub(super) fn checked(&self) -> bool {
        self.hard_limits.is_some()
            || self.root.is_some()
            || self.taps.as_ref().is_some_and(|t| !t.is_empty())
            || matches!(self.name_mode, Some(NameMode::Exact))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve(
        &self,
        project: &Project,
        owner: Id,
        aliases: &Aliases,
        axes: &mut super::super::axes::Axes<'_>,
        ports: &mut [(Id, usize)],
        guide: Option<&RouteGuide>,
        style: RouteStyle,
        name: Option<&str>,
    ) -> Result<RouteConstraints> {
        let mut result = RouteConstraints {
            max_crossings: self.hard_limits.and_then(|l| l.max_crossings),
            max_wire_length: self.hard_limits.and_then(|l| l.max_wire_length),
            max_wire_span: self.hard_limits.and_then(|l| l.max_wire_span),
            exact_name: matches!(self.name_mode, Some(NameMode::Exact))
                || self.name_mode.is_none() && name.is_some(),
            tap_search: self.tap_search,
            allow_reverse: self.allow_reverse,
            ..Default::default()
        };
        if !(2..=64).contains(&ports.len()) {
            return Err(field_error("endpoints", "Select 2 to 64 endpoints."));
        }
        let prefix = axes.prefix.clone();
        let select = |endpoint: &Endpoint, field: &str, ports: &[(Id, usize)]| {
            let resolve = || {
                let port = endpoint.resolve(project, owner, aliases)?;
                aliases.resolved(
                    owner,
                    port.0,
                    super::super::Role::Constraint,
                    &format!("{prefix}{field}"),
                );
                if ports.iter().filter(|&&p| p == port).count() != 1 {
                    return Err(field_error(
                        field,
                        "The selected port must occur exactly once in endpoints.",
                    ));
                }
                Ok(port)
            };
            resolve().map_err(|mut e: Error| {
                e.details["field_path"] = field.into();
                e.details["selector"] = json!(endpoint);
                e.details["circuit"] = owner.into();
                e
            })
        };
        if let Some(root) = &self.root {
            let p = select(root, "root", ports)?;
            let index = ports.iter().position(|&v| v == p).unwrap();
            ports[..=index].rotate_right(1);
            result.fixed_root = true;
        }
        let mut seen = BTreeSet::new();
        for (index, tap) in self.taps.iter().flatten().enumerate() {
            let path = format!("taps[{index}]");
            let p = select(&tap.endpoint, &format!("{path}.endpoint"), ports)?;
            if p == ports[0] || !seen.insert(p) {
                return Err(field_error(&path, "Tap a distinct non-root terminal once."));
            }
            let at = axes.point(&tap.at, None, &format!("{path}.at"))?;
            result.taps.push((p, at));
        }
        if self.allow_reverse == Some(true)
            && (result.fixed() || guide.is_some() || style == RouteStyle::Tunnel)
        {
            return Err(field_error(
                "allow_reverse",
                "Reversal is available only for automatic wire searches without fixed roots or taps.",
            ));
        }
        if self.tap_search == routing::TapSearch::Bounded
            && (result.taps.is_empty() || guide.is_some_and(|g| g.mode == RouteMode::Direct))
        {
            return Err(field_error(
                "tap_search",
                "Bounded search requires pinned automatic or guided branches.",
            ));
        }
        if result.fixed() && style == RouteStyle::Tunnel {
            return Err(field_error(
                "style",
                "A fixed wire root or tap cannot use tunnels.",
            ));
        }
        if !result.taps.is_empty() && guide.is_some_and(|g| g.trunk.is_none()) {
            return Err(field_error(
                "taps",
                "Use taps with an automatic tree or a trunk, without waypoints.",
            ));
        }
        if result.exact_name && name.is_none() {
            return Err(field_error("name_mode", "Exact naming requires a name."));
        }
        if name.is_some_and(|v| {
            v.trim() != v
                || v.is_empty()
                || v.chars().count() > 64
                || v.chars().any(char::is_control)
        }) {
            return Err(field_error(
                "name",
                "Use an exact nonblank tunnel name of at most 64 characters.",
            ));
        }
        Ok(result)
    }
}

#[derive(Clone)]
pub(in crate::project::patch) struct Verification {
    owner: Id,
    pub(super) index: Option<usize>,
    pub(super) override_index: Option<usize>,
    pub(super) lane: Option<Lane>,
    ports: Vec<(Id, usize)>,
    constraints: RouteConstraints,
    limits: Option<HardLimits>,
    strict_labels: Option<(LabelAvoidance, bool)>,
    crossing_cap: Option<u32>,
    evidence: Value,
    original_wires: Vec<Id>,
    spine: Vec<(slew_core::Point, slew_core::Point)>,
    lineage: Vec<BTreeSet<Id>>,
    labels: Vec<(Id, String)>,
    pub(super) original_ports: Vec<(Id, usize)>,
    pub(in crate::project::patch) wires: Vec<Id>,
}

impl Verification {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        ids: &mut BatchIds,
        owner: Id,
        index: Option<usize>,
        ports: &[(Id, usize)],
        constraints: &RouteConstraints,
        guide: Option<&RouteGuide>,
        limits: Option<HardLimits>,
        net: &routing::NetRoute,
        wires: &[Id],
    ) -> Self {
        let root = if net.reversed {
            ports[ports.len() - 1]
        } else {
            ports[0]
        };
        let taps: Vec<_> = constraints
            .taps
            .iter()
            .map(|&((id, port), at)| json!({"endpoint":{"id":id,"port":port},"at":point(at)}))
            .collect();
        for (_, at) in &constraints.taps {
            ids.journal.stop(owner, *at);
        }
        ids.stops
            .entry(owner)
            .or_default()
            .extend(constraints.taps.iter().map(|t| t.1));
        let evidence = json!({"request_index":index.unwrap_or(0),"trial_index":net.trial_index,"pass_index":net.pass,
            "name_mode":if constraints.exact_name {"exact"} else {"automatic"},
            "costs":{"crossing":net.crossing_cost,"turn":net.turn_cost,"pop_limit":net.pop_limit},
            "allow_reverse":constraints.reversible()&&guide.is_none(),"root":{"id":root.0,"port":root.1},"taps":taps,"reversed":net.reversed,"guide":guide,
            "junctions":[],"tunnel_trigger":net.tunnel_trigger,"hard_limits":limits});
        Self {
            owner,
            index,
            override_index: None,
            lane: None,
            ports: ports.to_vec(),
            constraints: constraints.clone(),
            limits,
            strict_labels: None,
            crossing_cap: None,
            evidence,
            original_wires: wires.to_vec(),
            spine: vec![],
            lineage: vec![],
            labels: vec![],
            original_ports: vec![],
            wires: wires.to_vec(),
        }
    }

    pub(super) fn capture(
        &mut self,
        project: &Project,
        spine: Vec<(slew_core::Point, slew_core::Point)>,
        tunnels: &[Value],
        policy: &RoutingPolicy,
        ordered: bool,
        net: &routing::NetRoute,
    ) -> Result<()> {
        if self.constraints.exact_name {
            self.labels = tunnels
                .iter()
                .map(|t| {
                    (
                        t["id"].as_u64().unwrap(),
                        t["label"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
        }
        let c = &project.circuit(self.owner).unwrap().circuit;
        for &(a, b) in &spine {
            let ids = c
                .wires
                .iter()
                .filter(|w| (w.a, w.b) == (a, b) || (w.b, w.a) == (a, b))
                .map(|w| w.id)
                .collect::<BTreeSet<_>>();
            if ids.len() != 1 {
                return Err(self.error("taps", "Missing or ambiguous source spine segment."));
            }
            self.original_wires.extend(&ids);
            self.lineage.push(ids);
        }
        self.evidence["spine"] = spine
            .iter()
            .map(|&(a, b)| json!([point(a), point(b)]))
            .collect();
        self.spine = spine;
        if policy.forbid_unrelated_label_hits {
            self.strict_labels = Some((
                policy.avoid_labels,
                policy.label_policy == Some(LabelPolicy::Soft),
            ));
        }
        if !policy.quality.legacy() {
            self.crossing_cap = policy.max_crossings;
        }
        self.evidence["policy"] = json!(policy);
        self.evidence["order"] = if ordered { "request" } else { "optimized" }.into();
        self.evidence["tap_search"] = json!(self.constraints.tap_search);
        let mut order = self.ports.clone();
        if net.reversed {
            order.reverse();
        }
        self.evidence["endpoint_order"] = json!(order);
        evidence(&mut self.evidence, &net.attempts);
        if let Some(score) = &net.score {
            self.evidence["score"] = json!(score);
            self.evidence["losing_score"] = json!(net.attempts.losing_score);
            self.evidence["retries"] = json!(net.attempts.retries);
            self.evidence["failed_constraints"] = json!(net.attempts.failed_constraints);
        }
        if policy.label_policy == Some(LabelPolicy::Soft) {
            self.evidence["label_hits"] = json!(net.label_hits);
        }
        Ok(())
    }

    pub(in crate::project::patch) fn remap_spine(
        &mut self,
        mapped: &BTreeMap<Id, BTreeSet<Id>>,
        count: &mut usize,
    ) -> Result<()> {
        for ids in &mut self.lineage {
            *ids = ids
                .iter()
                .flat_map(|id| mapped.get(id).into_iter().flatten().copied())
                .collect();
            *count += ids.len();
            crate::project::journal::bound(*count, "spine_survivors")?;
        }
        Ok(())
    }

    fn verify_spine(&self, c: &slew_core::Circuit, subjects: &mut BTreeSet<Id>) -> Result<()> {
        for (i, (&(a, b), ids)) in self.spine.iter().zip(&self.lineage).enumerate() {
            let lo = a.min(b);
            let hi = a.max(b);
            let mut spans = c
                .wires
                .iter()
                .filter(|w| {
                    ids.contains(&w.id)
                        && if a.y == b.y {
                            w.horizontal() && w.a.y == a.y
                        } else {
                            !w.horizontal() && w.a.x == a.x
                        }
                })
                .map(|w| (w.a.min(w.b).max(lo), w.a.max(w.b).min(hi)))
                .filter(|(x, y)| x < y)
                .collect::<Vec<_>>();
            spans.sort_unstable();
            let mut cursor = lo;
            let mut ambiguous = false;
            for (x, y) in spans {
                if cursor != x {
                    ambiguous = cursor > x;
                    break;
                }
                cursor = y;
            }
            if cursor != hi || ambiguous {
                subjects.extend(ids);
                let mut e = self.error("taps", "A spine segment was removed or became ambiguous.");
                e.details["reason"] = if ambiguous {
                    "ambiguous_spine"
                } else {
                    "removed_spine"
                }
                .into();
                e.details["spine_index"] = i.into();
                e.details["segment"] = json!([point(a), point(b)]);
                return Err(e);
            }
        }
        Ok(())
    }

    fn verify_contacts(&self, c: &slew_core::Circuit, subjects: &mut BTreeSet<Id>) -> Result<()> {
        if let Err(failure) =
            routing::verify_taps(c, &self.ports, &self.constraints.taps, &self.spine)
        {
            if let RouteError::AtTap { error, .. } = &failure
                && let RouteError::Bypass { path } = error.as_ref()
            {
                // Only writers along the first-contact witness contributed to
                // this bypass. Other arms of the final net can be unrelated.
                let edges = path
                    .windows(2)
                    .map(|p| (p[0].min(p[1]), p[0].max(p[1])))
                    .collect::<BTreeSet<_>>();
                let points = path.iter().copied().collect::<BTreeSet<_>>();
                subjects.clear();
                subjects.extend(
                    c.wires
                        .iter()
                        .filter(|w| edges.contains(&(w.a.min(w.b), w.a.max(w.b))))
                        .map(|w| w.id),
                );
                subjects.extend(
                    c.components
                        .iter()
                        .filter(|part| part.ports().iter().any(|p| points.contains(p)))
                        .map(|part| part.id),
                );
            }
            let mut e = route_error(failure, self.owner, &self.ports, None);
            e.details["phase"] = "normalize".into();
            if let Some(i) = e.details["tap_index"].as_u64() {
                let port = self.constraints.taps[i as usize].0;
                e.details["endpoint_index"] =
                    json!(self.original_ports.iter().position(|p| *p == port));
            }
            return Err(indexed(e, self.index));
        }
        Ok(())
    }

    fn record(
        &mut self,
        change: &mut Value,
        metric: Option<&routing::NetMetrics>,
        wires: &BTreeMap<Id, usize>,
    ) {
        let outcome = if let Some(i) = self.index {
            &mut change["nets"][i]
        } else {
            change
        };
        self.evidence["mode"] = outcome["mode"].clone();
        self.evidence["tunnel_label"] = if self.index.is_some() {
            outcome["tunnel_label"].clone()
        } else {
            outcome["tunnels"][0]["label"].clone()
        };
        self.evidence["measured"] = json!(metric);
        self.evidence["wire_ids"] = self
            .wires
            .iter()
            .filter(|id| {
                wires
                    .get(id)
                    .is_some_and(|net| metric.is_none_or(|m| m.id == *net))
            })
            .copied()
            .map(Value::from)
            .collect();
        outcome["wire_ids"] = self.evidence["wire_ids"].clone();
        outcome["explanation"] = self.evidence.take();
    }

    fn error(&self, field: &str, message: &str) -> Error {
        let mut e = field_error(field, message);
        e.details["phase"] = "normalize".into();
        e.details["circuit"] = self.owner.into();
        e.details["ports"] = json!(self.ports);
        if let Some(index) = self.index {
            e.details["net_index"] = index.into();
            e.details["field_path"] = format!("nets[{index}].{field}").into();
        }
        e.details["request_index"] = self.evidence["request_index"].clone();
        e.details["trial_index"] = self.evidence["trial_index"].clone();
        e
    }
}

pub(in crate::project::patch) fn verify(
    project: &Project,
    changes: &mut [super::super::Change],
    journal: &crate::project::journal::Journal,
) -> Result<()> {
    let mut sheets = BTreeMap::new();
    let mut label_checks = BTreeMap::new();
    for (op, change) in changes.iter_mut().enumerate() {
        for mut check in change.checks.drain(..) {
            let mut subjects: BTreeSet<_> = check.ports.iter().map(|p| p.0).collect();
            subjects.extend(&check.wires);
            subjects.extend(&check.original_wires);
            let mut validate = || {
                // Explanation alone cannot constrain later edits. A split or
                // removed net has no single final metric to attribute to this route.
                let enforce = check.constraints.fixed()
                    || !check.labels.is_empty()
                    || check.limits.is_some()
                    || check.strict_labels.is_some()
                    || check.crossing_cap.is_some();
                let Some(def) = project.circuit(check.owner) else {
                    if enforce {
                        subjects = BTreeSet::from([0]);
                        return Err(check.error("circuit", "Constrained sheet was removed."));
                    }
                    check.record(&mut change.value, None, &BTreeMap::new());
                    return Ok(());
                };
                let c = &def.circuit;
                let (ports, metrics, wires, junctions) =
                    sheets.entry(check.owner).or_insert_with(|| {
                        let topology = c.connectivity();
                        let ports = topology
                            .terminals
                            .iter()
                            .map(|t| ((t.component.id, t.index), t.net))
                            .collect::<BTreeMap<_, _>>();
                        let wires = c
                            .wires
                            .iter()
                            .zip(topology.wire_nets)
                            .map(|(w, n)| (w.id, n))
                            .collect::<BTreeMap<_, _>>();
                        let mut junctions = BTreeMap::<usize, Vec<_>>::new();
                        let mut points = c.junctions().into_iter().collect::<BTreeSet<_>>();
                        for wire in &c.wires {
                            for p in [wire.a, wire.b] {
                                if points.remove(&p) {
                                    junctions.entry(wires[&wire.id]).or_default().push(point(p));
                                }
                            }
                        }
                        for points in junctions.values_mut() {
                            points.sort_unstable();
                        }
                        (ports, c.route_measurements(), wires, junctions)
                    });
                for (id, label) in &check.labels {
                    if !c
                        .component(*id)
                        .is_some_and(|t| t.kind == slew_core::Kind::Tunnel && t.label == *label)
                    {
                        subjects.clear();
                        subjects.insert(*id);
                        let mut e = check.error("name", "An exact tunnel was removed or renamed.");
                        e.details["reason"] = "altered_tunnel".into();
                        e.details["component_id"] = (*id).into();
                        e.details["name"] = label.clone().into();
                        return Err(e);
                    }
                }
                check.verify_spine(c, &mut subjects)?;
                let Some(&net) = ports
                    .get(&check.ports[0])
                    .filter(|net| check.ports.iter().all(|p| ports.get(p) == Some(*net)))
                else {
                    if enforce {
                        return Err(
                            check.error("endpoints", "Requested ports are no longer on one net.")
                        );
                    }
                    check.record(&mut change.value, None, wires);
                    return Ok(());
                };
                let metric = &metrics.top_longest_nets[net];
                if let Some(points) = junctions.get(&net) {
                    check.evidence["junctions"] = json!(points);
                }
                if !check.constraints.taps.is_empty() {
                    check.verify_contacts(c, &mut subjects)?;
                }
                for (k, &(_, at)) in check.constraints.taps.iter().enumerate() {
                    if !c
                        .wires
                        .iter()
                        .any(|w| wires[&w.id] == net && (w.a == at || w.b == at))
                    {
                        let mut e = check.error(
                            &format!("taps[{k}].at"),
                            "The exact junction did not survive normalization.",
                        );
                        e.details["position"] = json!(point(at));
                        return Err(e);
                    }
                }
                if let Some((mode, soft)) = check.strict_labels {
                    use crate::project::inspection::LabelMode;
                    let measured = mode == LabelAvoidance::Measured;
                    let key = (check.owner, measured, soft);
                    if let std::collections::btree_map::Entry::Vacant(entry) =
                        label_checks.entry(key)
                    {
                        let source = if measured {
                            LabelMode::Measured
                        } else {
                            LabelMode::Estimated
                        };
                        entry.insert(
                            source
                                .geometry(&change.fonts)
                                .unrelated_hits(c, soft, ports, wires)?,
                        );
                    }
                    if let Some(hit) = label_checks[&key].get(&net) {
                        let mut e = check.error(
                            "forbid_unrelated_label_hits",
                            "Final physical net intersects unrelated text.",
                        );
                        e.details["label_hit"] = hit.clone();
                        e.details["reason"] = "unrelated_label_hit".into();
                        subjects.extend(hit["wire_id"].as_u64());
                        subjects.extend(hit["owner"]["id"].as_u64());
                        return Err(e);
                    }
                }
                let limits = check.limits.unwrap_or_default();
                for (field, limit, actual) in [
                    (
                        "max_crossings",
                        limits
                            .max_crossings
                            .into_iter()
                            .chain(check.crossing_cap)
                            .min(),
                        metric.crossings as u64,
                    ),
                    ("max_wire_span", limits.max_wire_span, metric.span),
                    (
                        "max_wire_length",
                        limits.max_wire_length,
                        metric.wire_length,
                    ),
                    (
                        "max_fanout_direct",
                        limits.max_fanout_direct,
                        metric.fanout as u64,
                    ),
                ] {
                    if let Some(limit) = limit
                        && actual > u64::from(limit)
                    {
                        let mut e = check.error(
                            &if field == "max_crossings" && check.crossing_cap == Some(limit) {
                                "policy.max_crossings".to_string()
                            } else {
                                format!("hard_limits.{field}")
                            },
                            "Final physical net exceeds the requested hard limit.",
                        );
                        subjects.clear();
                        if field == "max_crossings" {
                            for p in &metrics.layout.crossing_points {
                                if p.wires.iter().any(|id| wires[id] == net) {
                                    subjects.extend(p.wires.iter().copied());
                                }
                            }
                        } else {
                            subjects.extend(
                                wires.iter().filter(|(_, n)| **n == net).map(|(&id, _)| id),
                            );
                            if field == "max_fanout_direct" {
                                subjects.extend(
                                    ports.iter().filter(|(_, n)| **n == net).map(|(p, _)| p.0),
                                );
                            }
                        }
                        e.details["limit"] = limit.into();
                        e.details["actual"] = actual.into();
                        e.details["net_id"] = net.into();
                        e.details["crossing_points"] = metrics
                            .layout
                            .crossing_points
                            .iter()
                            .filter(|p| p.wires.iter().any(|id| wires[id] == net))
                            .take(16)
                            .map(|p| json!(p))
                            .collect();
                        e.details["segments"] = c
                            .wires
                            .iter()
                            .filter(|w| wires[&w.id] == net)
                            .take(16)
                            .map(|w| json!({"id":w.id,"from":point(w.a),"to":point(w.b)}))
                            .collect();
                        return Err(e);
                    }
                }
                check.record(&mut change.value, Some(metric), wires);
                Ok(())
            };
            validate().map_err(|mut e| {
                if let (Some(index), Some(source)) = (check.index, check.override_index) {
                    override_path(&mut e, index, source);
                }
                if let (Some(index), Some(lane)) = (check.index, check.lane) {
                    lane.attribute(&mut e, index);
                }
                journal.constraint(e, op, check.owner, &subjects)
            })?;
        }
    }
    Ok(())
}
