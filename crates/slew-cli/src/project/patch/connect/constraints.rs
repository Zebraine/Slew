//! Explicit route decisions are resolved once. Final caps are checked only after all edits.
use super::*;
use crate::policy::HardLimits;
use routing::RouteConstraints;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Order {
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

    pub(super) fn exact_tunnel(&self) -> bool {
        matches!(self.name_mode, Some(NameMode::Exact))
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
            exact_name: matches!(self.name_mode, Some(NameMode::Exact)),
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
        if result.exact_name
            && (name.is_some_and(|v| {
                v.trim() != v
                    || v.is_empty()
                    || v.chars().count() > 64
                    || v.chars().any(char::is_control)
            }) || style == RouteStyle::Tunnel && name.is_none())
        {
            return Err(field_error(
                "name",
                "Use an exact nonblank tunnel name of at most 64 characters.",
            ));
        }
        Ok(result)
    }
}

pub(in crate::project::patch) struct Verification {
    owner: Id,
    index: Option<usize>,
    ports: Vec<(Id, usize)>,
    constraints: RouteConstraints,
    limits: Option<HardLimits>,
    evidence: Value,
    original_wires: Vec<Id>,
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
            "allow_reverse":index.is_some()&&constraints.reversible()&&guide.is_none(),"root":{"id":root.0,"port":root.1},"taps":taps,"reversed":net.reversed,"guide":guide,
            "tunnel_trigger":net.tunnel_trigger,"hard_limits":limits});
        Self {
            owner,
            index,
            ports: ports.to_vec(),
            constraints: constraints.clone(),
            limits,
            evidence,
            original_wires: wires.to_vec(),
            wires: wires.to_vec(),
        }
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
    for (op, change) in changes.iter_mut().enumerate() {
        for mut check in change.checks.drain(..) {
            let mut subjects: BTreeSet<_> = check.ports.iter().map(|p| p.0).collect();
            subjects.extend(&check.wires);
            subjects.extend(&check.original_wires);
            let mut validate = || {
                // Explanation alone cannot constrain later edits. A split or
                // removed net has no single final metric to attribute to this route.
                let enforce = check.constraints.fixed()
                    || check.constraints.exact_name
                    || check.limits.is_some();
                let Some(def) = project.circuit(check.owner) else {
                    if enforce {
                        subjects = BTreeSet::from([0]);
                        return Err(check.error("circuit", "Constrained sheet was removed."));
                    }
                    check.record(&mut change.value, None, &BTreeMap::new());
                    return Ok(());
                };
                let c = &def.circuit;
                let (ports, metrics, wires) = sheets.entry(check.owner).or_insert_with(|| {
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
                    (ports, c.route_measurements(), wires)
                });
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
                let limits = check.limits.unwrap_or_default();
                for (field, limit, actual) in [
                    (
                        "max_crossings",
                        limits.max_crossings,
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
                            &format!("hard_limits.{field}"),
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
            validate().map_err(|e| journal.constraint(e, op, check.owner, &subjects))?;
        }
    }
    Ok(())
}
