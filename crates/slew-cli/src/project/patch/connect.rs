//! Semantic port addressing and application of a complete core wiring plan.
pub(crate) mod bundle;
use bundle::{Bundle, Lane};
mod constraints;
mod dangling;
mod selective;
use super::{Aliases, BatchIds, Reference, Scope, circuit, invalid};
use crate::{
    Error, Result,
    policy::{
        LabelAvoidance, LabelPolicy, RouteOptions, RoutingPolicy, RoutingPreset, TunnelPolicy,
    },
    project::point,
};
pub use constraints::Controls;
pub use constraints::Order;
pub(in crate::project::patch) use constraints::{Verification, verify};
pub use selective::{Disconnect, Reroute};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Component, Id, Project,
    routing::{
        self, RouteCorner, RouteError, RouteGuide, RouteMode, RouteStyle, RouteTrunk, RouteWaypoint,
    },
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    #[serde(flatten)]
    target: Target,
    port: Port,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Target {
    Id(Id),
    AgentId(String),
    Alias(String),
    Label(String),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum Port {
    Index(u64),
    Name(String),
}

impl Endpoint {
    pub(crate) fn resolve_persistent(&self, project: &Project, owner: Id) -> Result<(Id, usize)> {
        if !matches!(self.target, Target::Id(_) | Target::AgentId(_)) {
            return Err(Error::invalid("Use a component id or agent_id and a port."));
        }
        self.resolve(project, owner, &Aliases::default())
    }

    pub(super) fn local((id, index): (Id, usize)) -> Self {
        Self {
            target: Target::Id(id),
            port: Port::Index(index as u64),
        }
    }

    pub(super) fn resolve(
        &self,
        project: &Project,
        owner: Id,
        aliases: &Aliases,
    ) -> Result<(Id, usize)> {
        self.port
            .resolve(self.target.component(project, owner, aliases, false)?)
    }
}

impl Target {
    pub(super) fn component<'a>(
        &self,
        project: &'a Project,
        owner: Id,
        aliases: &Aliases,
        pins_only: bool,
    ) -> Result<&'a Component> {
        let circuit = &project
            .circuit(owner)
            .ok_or_else(|| invalid(format!("Unknown circuit {owner}.")))?
            .circuit;
        let reference = match self {
            Target::Id(id) => Reference::Id(*id),
            Target::AgentId(id) => Reference::AgentId(id.clone()),
            Target::Alias(alias) => Reference::Alias(alias.clone()),
            Target::Label(label) => {
                if label.is_empty() {
                    return Err(invalid("An endpoint label cannot be empty."));
                }
                let mut matches = circuit.components.iter().filter(|c| {
                    c.label == *label && (!pins_only || c.kind == slew_core::Kind::Pin)
                });
                let c = matches.next().ok_or_else(|| {
                    invalid(format!(
                        "No component labeled {label:?} in circuit {owner}."
                    ))
                })?;
                if matches.next().is_some() {
                    return Err(Error::new(
                        "ambiguous_target",
                        format!("Multiple components labeled {label:?} in circuit {owner}."),
                    ));
                }
                return Ok(c);
            }
        };
        let (_, id) =
            reference.resolve_in(project, AgentIdKind::Component, Some(owner), aliases)?;
        Ok(circuit.component(id).expect("resolved component"))
    }
}

impl Port {
    pub(crate) fn resolve(&self, c: &Component) -> Result<(Id, usize)> {
        let count = c.ports().len();
        if let Self::Index(index) = self
            && *index < count as u64
        {
            return Ok((c.id, *index as usize));
        }
        let names: Vec<_> = (0..count)
            .map(|i| c.port_name(i).expect("named port"))
            .collect();
        if let Self::Name(name) = self
            && !name.is_empty()
        {
            // The legacy single digit uses "in", extended displays use "value".
            if c.kind == slew_core::Kind::HexDisplay
                && (name.eq_ignore_ascii_case("in") || name.eq_ignore_ascii_case("value"))
            {
                return Ok((c.id, 0));
            }
            if let Some(index) = names.iter().position(|n| n == name) {
                return Ok((c.id, index));
            }
            let mut matched = names
                .iter()
                .enumerate()
                .filter(|(_, n)| n.eq_ignore_ascii_case(name));
            if let Some((index, _)) = matched.next()
                && matched.next().is_none()
            {
                return Ok((c.id, index));
            }
        }
        let mut error = invalid(format!(
            "Unknown or ambiguous port {} on component {}. Available ports are {names:?}.",
            json!(self),
            c.id
        ));
        error.details["available_ports"] = json!(names);
        Err(error)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Style {
    #[default]
    Auto,
    Wire,
    Tunnel,
}

// Retain a malformed element until the operation can report its array index
// and resolved ports. Never pass it to the router or apply a partial guide.
#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum GuideInput<T> {
    Valid(T),
    Invalid(Value),
}

/// Preserve omission in patch previews. In particular an ordinary automatic
/// net must not acquire a guide merely by decoding its implicit defaults.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct GuideOptions {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    waypoints: Option<Vec<GuideInput<RouteWaypoint>>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    trunk: Option<GuideInput<RouteTrunk>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    route_mode: Option<RouteMode>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    corner: Option<RouteCorner>,
}

impl GuideOptions {
    fn resolved(
        &self,
        axes: &mut super::axes::Axes<'_>,
        owner: Id,
        ports: &[(Id, usize)],
    ) -> Result<Option<RouteGuide>> {
        if !matches!(self.trunk, Some(GuideInput::Invalid(_)))
            && !self
                .waypoints
                .iter()
                .flatten()
                .any(|p| matches!(p, GuideInput::Invalid(_)))
        {
            return self.resolve(owner, ports);
        }
        // Preserve the existing router's validation, field paths and error attribution.
        let mut data = json!(self);
        let mut resolve = |v: &mut Value, field: &str, index: Option<usize>| {
            axes.guide(v, field).map_err(|mut error| {
                error.details["phase"] = "route".into();
                error.details["ports"] = json!(ports);
                if let Some(i) = index {
                    error.details["waypoint_index"] = i.into();
                }
                error
            })
        };
        for key in ["waypoints", "trunk"] {
            if let Some(points) = data.get_mut(key).and_then(Value::as_array_mut) {
                for (i, p) in points.iter_mut().enumerate() {
                    if key != "trunk"
                        || p.is_array()
                        || p.get("x").is_some() && p.get("y").is_some()
                    {
                        resolve(p, &format!("{key}[{i}]"), Some(i))?;
                    }
                }
            } else if let Some(v) = data.get_mut(key) {
                resolve(v, key, None)?;
            }
        }
        Self::deserialize(data)
            .map_err(Error::invalid)?
            .resolve(owner, ports)
    }

    fn constraint(&self) -> Option<&'static str> {
        if self.waypoints.as_ref().is_some_and(|w| !w.is_empty()) {
            Some("waypoints")
        } else if self.trunk.is_some() {
            Some("trunk")
        } else if self.route_mode.is_some() {
            Some("route_mode")
        } else if self.corner.is_some_and(|c| c != RouteCorner::Auto) {
            Some("corner")
        } else {
            None
        }
    }

    fn resolve(&self, owner: Id, ports: &[(Id, usize)]) -> Result<Option<RouteGuide>> {
        let inputs = self.waypoints.as_deref().unwrap_or_default();
        if self.constraint().is_none() {
            return Ok(None);
        }
        let trunk = match &self.trunk {
            Some(GuideInput::Valid(trunk)) => Some(trunk.clone()),
            Some(GuideInput::Invalid(value)) => {
                let mut error = invalid(
                    r#"Use {"x":x}, {"y":y} or an array of [x,y] points with integer coordinates for trunk."#,
                );
                if let Some(index) = value.as_array().and_then(|points| {
                    points
                        .iter()
                        .position(|p| <[i32; 2]>::deserialize(p).is_err())
                }) {
                    error.details["waypoint_index"] = index.into();
                    error.details["field_path"] = format!("trunk[{index}]").into();
                } else {
                    error.details["field_path"] = "trunk".into();
                }
                error.details["phase"] = "route".into();
                error.details["circuit"] = owner.into();
                error.details["ports"] = json!(ports);
                return Err(error);
            }
            None => None,
        };
        let mut waypoints = Vec::with_capacity(inputs.len());
        for (index, input) in inputs.iter().enumerate() {
            let GuideInput::Valid(waypoint) = input else {
                let mut error = Error::invalid(
                    r#"Use [x,y], {"x":x} or {"y":y} with integer coordinates for each waypoint."#,
                );
                error.details["waypoint_index"] = index.into();
                error.details["field_path"] = format!("waypoints[{index}]").into();
                error.details["phase"] = "route".into();
                error.details["circuit"] = owner.into();
                error.details["ports"] = json!(ports);
                return Err(error);
            };
            waypoints.push(*waypoint);
        }
        Ok(Some(RouteGuide {
            waypoints,
            trunk,
            mode: self.route_mode.unwrap_or_default(),
            corner: self.corner.unwrap_or_default(),
        }))
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Options {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    explain: Option<bool>,

    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    policy: Option<RoutingPolicy>,
    #[serde(default)]
    style: Style,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    name: Option<String>,
}

fn field_error(path: &str, message: &str) -> Error {
    let mut error = super::field_error(path, message);
    error.details["phase"] = "route".into();
    error
}

/// Shared input for pairs, individual trees and batch members.
struct Input<'a> {
    endpoints: Vec<&'a Endpoint>,
    guide: &'a GuideOptions,
    controls: &'a Controls,
    style: Style,
    name: Option<&'a str>,
    pair: bool,
    lane: Option<Lane>,
}

struct Resolved {
    request: routing::NetRequest,
    original: Vec<(Id, usize)>,
}

impl Input<'_> {
    fn indexed(&self, error: Error, index: Option<usize>) -> Error {
        let mut e = indexed(error, index);
        if let (Some(lane), Some(i)) = (self.lane, index) {
            lane.attribute(&mut e, i);
        }
        e
    }

    fn field(&self, i: usize) -> String {
        if self.pair {
            ["from", "to"][i].into()
        } else {
            format!("endpoints[{i}]")
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve(
        &self,
        project: &Project,
        owner: Id,
        aliases: &Aliases,
        policy: &RoutingPolicy,
        index: Option<usize>,
        change: &mut Value,
    ) -> Result<Resolved> {
        let prefix = self.lane.map_or_else(
            || index.map_or_else(String::new, |i| format!("nets[{i}].")),
            |l| format!("{}.", l.path()),
        );
        let lane_guide = self
            .lane
            .map(|l| l.guide(self.guide, self.style, self.name))
            .transpose()?;
        let mut endpoints = self
            .endpoints
            .iter()
            .enumerate()
            .map(|(i, p)| {
                p.resolve(project, owner, aliases)
                    .inspect(|p| {
                        aliases.resolved(
                            owner,
                            p.0,
                            super::Role::Read,
                            &format!("{prefix}{}", self.field(i)),
                        )
                    })
                    .map_err(|e| endpoint_error(e, i, owner))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut axes = super::axes::Axes::new(project, owner, aliases);
        axes.prefix = prefix;
        let resolved = self.guide.resolved(&mut axes, owner, &endpoints)?;
        let (guide, approach) = if let Some(lane) = lane_guide {
            (
                Some(lane),
                resolved.map(|g| g.waypoints).unwrap_or_default(),
            )
        } else {
            (resolved, vec![])
        };
        let style = match self.style {
            Style::Auto => None,
            Style::Wire => Some(RouteStyle::Wire),
            Style::Tunnel => Some(RouteStyle::Tunnel),
        };
        if self.style == Style::Tunnel {
            if let Some(field) = self.guide.constraint() {
                return Err(field_error(field, "A tunnel cannot have a wire guide."));
            }
            if policy.preset == RoutingPreset::ZeroTunnel || policy.zero_tunnel {
                return Err(field_error(
                    if policy.zero_tunnel {
                        "policy.zero_tunnel"
                    } else {
                        "policy.preset"
                    },
                    "Zero tunnel routing forbids tunnels.",
                ));
            }
            if matches!(
                policy.tunnel_policy,
                TunnelPolicy::Never | TunnelPolicy::Blocked
            ) {
                return Err(field_error(
                    "policy.tunnel_policy",
                    "This policy forbids explicit tunnels.",
                ));
            }
        }
        let original = endpoints.clone();
        let mut constraints = self.controls.resolve(
            project,
            owner,
            aliases,
            &mut axes,
            &mut endpoints,
            guide.as_ref(),
            style.unwrap_or(RouteStyle::WireOrTunnel),
            self.name,
        )?;
        constraints.approach = approach;
        let wire_only = self.style == Style::Wire
            || guide.is_some()
            || constraints.fixed()
            || policy.tunnel_policy == TunnelPolicy::Never
            || (self.style == Style::Auto
                && (policy.tunnel_policy == TunnelPolicy::Explicit
                    || (policy.tunnel_policy == TunnelPolicy::GlobalOnly
                        && endpoints
                            .iter()
                            .collect::<std::collections::BTreeSet<_>>()
                            .len()
                            < policy.max_fanout_direct.unwrap_or(8) as usize)));
        if wire_only && self.name.is_some() {
            return Err(field_error(
                "name",
                "A wire-only path cannot request a tunnel name.",
            ));
        }
        if !axes.reports.is_empty() {
            if let Some(i) = index {
                change["alignment"][i.to_string()] = axes.reports.into();
            } else {
                axes.record(change);
            }
        }
        Ok(Resolved {
            original,
            request: routing::NetRequest {
                endpoints,
                style,
                guide,
                constraints,
                name: self.name.map(str::to_owned),
            },
        })
    }

    fn attribute(
        &self,
        e: &mut Error,
        project: &Project,
        owner: Id,
        aliases: &Aliases,
        request: &routing::NetRequest,
    ) {
        self.controls
            .attribute_tap(e, project, owner, aliases, self.endpoints.iter().copied());
        if e.details["tap_index"].is_number() {
            return;
        }
        let port = e.details["endpoint_index"]
            .as_u64()
            .and_then(|i| request.endpoints.get(i as usize))
            .copied();
        let start = &e.details["leg"]["from"];
        let original = self.endpoints.iter().position(|endpoint| {
            let Ok(p) = endpoint.resolve(project, owner, aliases) else {
                return false;
            };
            if let Some(port) = port {
                return p == port;
            }
            project
                .circuit(owner)
                .unwrap()
                .circuit
                .component(p.0)
                .is_some_and(|c| *start == json!(point(c.ports()[p.1])))
        });
        if let Some(i) = original {
            e.details["endpoint_index"] = i.into();
            if e.details["field_path"].is_null() || e.details["field_path"] == "endpoints" {
                e.details["field_path"] = self.field(i).into();
            }
        }
    }
}

impl Options {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply<'a>(
        &self,
        project: &mut Project,
        scope: &Scope,
        endpoints: impl Iterator<Item = &'a Endpoint>,
        guide: &GuideOptions,
        controls: &Controls,
        avoidance: &RouteOptions,
        pair: bool,
        aliases: &Aliases,
        ids: &mut BatchIds,
        change: &mut super::Change,
    ) -> Result<()> {
        let owner = scope.required(project, aliases)?;
        let policy = avoidance.resolve(self.policy.clone().unwrap_or_default());
        let input = Input {
            endpoints: endpoints.collect(),
            guide,
            controls,
            style: self.style,
            name: self.name.as_deref(),
            pair,
            lane: None,
        };
        apply_inputs(
            project,
            owner,
            aliases,
            ids,
            change,
            &policy,
            &[input],
            None,
            false,
            true,
            self.explain == Some(true),
        )
    }
}

fn endpoint_error(mut error: Error, index: usize, owner: Id) -> Error {
    error.details["phase"] = "route".into();
    error.details["endpoint_index"] = index.into();
    error.details["circuit"] = owner.into();
    let suffix = if error.details.get("available_ports").is_some() {
        ".port"
    } else {
        ""
    };
    error.details["field_path"] = format!("endpoints[{index}]{suffix}").into();
    error
}

struct Routed {
    wires: Vec<Id>,
    tunnels: Vec<Value>,
}

fn blocker(b: &routing::Blocker) -> Value {
    json!({"reason":b.reason,"point":point(b.point),"component_id":b.component,"wire_id":b.wire,
    "foreign_net":b.foreign_net,"bounds":b.bounds.map(|(a,b)|[point(a),point(b)]),
    "segment":[point(b.segment.0),point(b.segment.1)]})
}

fn guide_field(guide: Option<&RouteGuide>, waypoint: Option<usize>) -> String {
    let field = match guide {
        Some(g) if g.trunk.is_some() => "trunk",
        Some(g) if !g.waypoints.is_empty() => "waypoints",
        Some(g) if g.mode == RouteMode::Direct => "route_mode",
        _ => "endpoints",
    };
    waypoint.map_or_else(|| field.into(), |i| format!("{field}[{i}]"))
}

pub(super) fn evidence(value: &mut Value, trace: &routing::Attempts) {
    let samples: Vec<_> = trace
        .samples
        .iter()
        .map(|a| {
            json!({"kind":a.kind,"pass_index":a.pass,"reversed":a.reversed,
        "bounds":[point(a.bounds.0),point(a.bounds.1)],"pops_used":a.pops,"rejected":a.rejection})
        })
        .collect();
    value["windows"] = samples
        .iter()
        .filter(|v| v["kind"] == "search")
        .cloned()
        .collect();
    value["rejected_alternatives"] = samples
        .iter()
        .filter(|v| v["rejected"].is_string())
        .cloned()
        .collect();
    value["attempts"] = samples.into();
    if value["blockers"].is_null() || !trace.blockers.is_empty() {
        value["blockers"] = trace.blockers.iter().map(blocker).collect();
    }
    if value["contact_proof"].is_null() {
        value["contact_proof"] = json!([]);
    }
    let count = value["blockers"].as_array().unwrap().len();
    value["candidate_count"] = trace.count.max(usize::from(count > 0)).into();
    value["blocker_count"] = trace.blocker_count.max(count).into();
    value["pops_used"] = trace.pops.into();
    value["truncated"] = (trace.count > trace.samples.len()
        || trace.blocker_count > count
        || value["contact_count"].as_u64().unwrap_or(0) > 64)
        .into();
}

pub(super) fn route_error(
    error: RouteError,
    owner: Id,
    ports: &[(Id, usize)],
    guide: Option<&RouteGuide>,
) -> Error {
    let mut e = match error {
        RouteError::WidthMismatch(widths) => {
            let mut e = Error::new(
                "width_mismatch",
                "The selected ports have incompatible bit widths.",
            );
            e.details["widths"] = json!(widths);
            e
        }
        RouteError::Bypass { ref path } | RouteError::TapExhausted { ref path } => {
            let exhausted = matches!(error, RouteError::TapExhausted { .. });
            let mut e = Error::new(
                if exhausted {
                    "route_blocked"
                } else {
                    "invalid_route"
                },
                "The candidate reached another spine contact before the requested tap.",
            );
            e.details["reason"] = if exhausted {
                "tap_search_exhausted"
            } else {
                "candidate_bypass"
            }
            .into();
            e.details["conflict_point"] = json!(path.last().copied().map(point));
            e.details["contact_proof"] = path
                .iter()
                .copied()
                .take(64)
                .map(|p| json!(point(p)))
                .collect();
            e.details["contact_count"] = path.len().into();
            e
        }
        RouteError::AtTap {
            index,
            port,
            at,
            error,
        } => {
            let mut e = route_error(*error, owner, ports, guide);
            e.details["field_path"] = format!("taps[{index}].at").into();
            e.details["tap_index"] = index.into();
            e.details["endpoint"] = json!({"id":port.0, "port":port.1});
            e.details["tap_at"] = json!(point(at));
            return e;
        }
        RouteError::InvalidEndpoint => invalid("Invalid routing endpoint."),
        RouteError::InvalidTunnelName => field_error(
            "name",
            "Use a fresh, nonblank tunnel label of at most 64 characters.",
        ),
        RouteError::InvalidGuide {
            off_grid,
            reason,
            waypoint,
            point: conflict,
        } => {
            let mut e = Error::new("invalid_route", reason);
            let field = guide_field(guide, waypoint);
            e.details["field_path"] = field.into();
            e.details["reason"] = "invalid_guide".into();
            if let Some(i) = waypoint {
                e.details["waypoint_index"] = i.into();
            }
            if off_grid {
                e.details["reason"] = "off_grid".into();
                let corridor = guide.and_then(|g| match &g.trunk {
                    Some(RouteTrunk::X(x)) => Some(("x", *x)),
                    Some(RouteTrunk::Y(y)) => Some(("y", *y)),
                    _ => match g.waypoints.get(waypoint?)? {
                        RouteWaypoint::X(x) => Some(("x", *x)),
                        RouteWaypoint::Y(y) => Some(("y", *y)),
                        _ => None,
                    },
                });
                if let Some((axis, value)) =
                    corridor.or_else(|| conflict.map(super::axes::invalid_axis))
                {
                    super::axes::limits(&mut e, axis, i64::from(value) * 2);
                }
                let field = if guide.is_some_and(|g| g.trunk.is_some()) {
                    "trunk"
                } else {
                    "waypoints"
                };
                e.details["field_path"] = waypoint
                    .map_or_else(|| field.to_owned(), |i| format!("{field}[{i}]"))
                    .into();
            }
            if let Some(p) = conflict {
                e.details["conflict_point"] = json!(point(p));
            }
            e
        }
        RouteError::BlockedAt {
            blocker: b,
            waypoint,
        } => {
            let mut e = Error::new(
                "route_blocked",
                "The requested wire path is blocked or exceeds the search limits.",
            );
            e.details["field_path"] = guide_field(guide, waypoint).into();
            e.details["conflict_point"] = json!(point(b.point));
            e.details["reason"] = b.reason.into();
            e.details["blockers"] = json!([blocker(&b)]);
            e.details["leg"] = json!({"from":point(b.segment.0),"to":point(b.segment.1)});
            if let Some(i) = waypoint {
                e.details["waypoint_index"] = i.into();
            }
            e
        }
        RouteError::SearchFailed(f) => {
            let mut e = Error::new(
                "route_blocked",
                "No clear route within the grid search limits.",
            );
            e.details["field_path"] = guide_field(guide, f.waypoint).into();
            e.details["reason"] = f.reason.into();
            e.details["blockers"] = f.blockers.iter().map(blocker).collect();
            e.details["contact_count"] = f.contact_proof.len().into();
            e.details["contact_proof"] = f
                .contact_proof
                .iter()
                .take(64)
                .map(|&p| json!(point(p)))
                .collect();
            e.details["leg"] = json!({"from":f.start.map(point),"to":f.destination.map(point)});
            e.details["search"] = json!({"window":[point(f.window.0),point(f.window.1)],"pops_used":f.pops_used,"pop_limit":f.pop_limit});
            if let Some(i) = f.waypoint {
                e.details["waypoint_index"] = i.into();
            }
            e
        }
        RouteError::StubFailed { summary, blockers } => {
            let mut e = Error::new("route_blocked", "No clear tunnel stub.");
            let start = summary.point;
            let mut directions = json!({});
            let mut free = Vec::new();
            for (side, blocked) in summary.directions {
                directions[side.name().to_ascii_lowercase()] = if let Some(b) = blocked {
                    json!({"reason":b.reason,"component_id":b.component,"wire_id":b.wire,"point":point(b.point)})
                } else {
                    free.push(side);
                    "free".into()
                };
            }
            e.details["stub"] = json!({"component":summary.component,"port":summary.port,"point":point(start),
                "directions":directions,"free_directions":free});
            if let Some((side, offset)) = summary.escape {
                e.details["stub"]["min_clear_offset"] = offset.into();
                e.details["stub"]["clear_direction"] = json!(side);
            }
            e.details["endpoint_index"] = json!(
                ports
                    .iter()
                    .position(|&key| key == (summary.component, summary.port))
            );
            e.details["reason"] = blockers.first().map_or("off_grid", |b| b.reason).into();
            e.details["leg"] = json!({"from":point(start)});
            e.details["blockers"] = blockers.iter().map(blocker).collect();
            e
        }
        RouteError::OffGrid { port, point: p } => {
            let mut e = invalid("Routing endpoint is outside the supported grid.");
            e.details["reason"] = "off_grid".into();
            let (axis, value) = super::axes::invalid_axis(p);
            super::axes::limits(&mut e, axis, i64::from(value) * 2);
            e.details["endpoint_index"] = json!(ports.iter().position(|&v| v == port));
            e.details["position"] = json!(point(p));
            e
        }
        RouteError::Blocked => Error::new(
            "route_blocked",
            "No clear route within the grid search limits.",
        ),
        RouteError::InNet {
            attempts,
            trial_index,
            index,
            blocked_nets,
            error,
        } => {
            let mut e = route_error(*error, owner, ports, guide);
            if let Some(trial) = trial_index {
                e.details["trial_index"] = trial.into();
            }
            e.details["net_index"] = index.into();
            evidence(&mut e.details, &attempts);
            if e.code == "route_blocked" {
                e.details["blocked_nets"] = json!(blocked_nets);
            }
            return e;
        }
    };
    e.details["phase"] = "route".into();
    e.details["circuit"] = owner.into();
    if e.details["field_path"].is_null() {
        e.details["field_path"] = "endpoints".into();
    }
    if e.details["reason"].is_null() {
        e.details["reason"] = e.code.into();
    }
    evidence(&mut e.details, &Default::default());
    if !ports.is_empty() {
        e.details["ports"] = json!(ports);
    }
    e
}

fn apply_plan(
    project: &mut Project,
    owner: Id,
    plan: routing::Route,
    ids: &mut BatchIds,
    change: &Value,
) -> Result<Routed> {
    for t in &plan.tunnels {
        slew_file::validate_component(t, project).map_err(invalid)?;
    }
    let c = circuit(project, owner)?;
    let mut tunnels = Vec::new();
    let offset = change["tunnels"].as_array().unwrap().len();
    let prefix = change["group_index"]
        .as_u64()
        .map(|i| format!("groups[{i}]."))
        .unwrap_or_default();
    for t in plan.tunnels {
        let mut item = json!({"label":t.label,"position":point(t.position),"bits":t.bits});
        let id = c.add_component(t);
        ids.add_item(
            owner,
            c,
            AgentIdKind::Component,
            id,
            &mut item,
            &format!("{prefix}tunnels[{}].id", offset + tunnels.len()),
        );
        tunnels.push(item);
    }
    let wires = plan
        .wires
        .into_iter()
        .map(|(a, b)| {
            c.add_wire(a, b)
                .expect("distinct axis-aligned router segment")
        })
        .collect();
    ids.sync_wires(owner, c);
    Ok(Routed { wires, tunnels })
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    forbid_dangling: Option<bool>,
    #[serde(flatten)]
    avoidance: RouteOptions,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    order: Option<Order>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    explain: Option<bool>,

    #[serde(flatten)]
    scope: Scope,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    nets: Vec<Net>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bundles: Vec<Bundle>,
    #[serde(default)]
    policy: crate::policy::RoutingPolicy,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Net {
    #[serde(flatten)]
    controls: Controls,
    endpoints: Vec<Endpoint>,
    #[serde(flatten)]
    guide: GuideOptions,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    name: Option<String>,
    #[serde(default)]
    style: Style,
}

impl Net {
    fn input(&self, lane: Option<Lane>) -> Input<'_> {
        Input {
            endpoints: self.endpoints.iter().collect(),
            guide: &self.guide,
            controls: &self.controls,
            style: self.style,
            name: self.name.as_deref(),
            pair: false,
            lane,
        }
    }
}

impl Batch {
    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        ids: &mut BatchIds,
        change: &mut super::Change,
    ) -> Result<()> {
        let owner = self.scope.required(project, aliases)?;
        let mut inputs: Vec<_> = self.nets.iter().map(|n| n.input(None)).collect();
        for (b, bundle) in self.bundles.iter().enumerate() {
            bundle.append(b, &mut inputs)?;
        }
        if inputs.is_empty() {
            return Err(field_error("nets", "Supply at least one net."));
        }
        let mut policy = self.avoidance.resolve(self.policy.clone());
        if let Some(forbid) = self.forbid_dangling {
            policy.forbid_dangling = forbid;
        }
        apply_inputs(
            project,
            owner,
            aliases,
            ids,
            change,
            &policy,
            &inputs,
            None,
            true,
            !matches!(self.order, Some(Order::Optimized)),
            self.explain == Some(true),
        )
    }
}

fn indexed(mut e: Error, index: Option<usize>) -> Error {
    if let Some(i) = index {
        e.details["net_index"] = i.into();
        if let Some(path) = e.details["field_path"].as_str()
            && !path.starts_with("policy.")
        {
            e.details["field_path"] = format!("nets[{i}].{path}").into();
        }
    }
    e
}

// The batch index identifies a route outcome. Its caller-supplied controls
// can come from a sparse, differently ordered list of reroute overrides.
fn override_path(e: &mut Error, index: usize, source: usize) {
    if let Some(path) = e.details["field_path"].as_str()
        && let Some(field) = path.strip_prefix(&format!("nets[{index}]."))
        && !field.starts_with("endpoints")
    {
        e.details["field_path"] = format!("net_overrides[{source}].{field}").into();
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_inputs(
    project: &mut Project,
    owner: Id,
    aliases: &Aliases,
    ids: &mut BatchIds,
    change: &mut super::Change,
    policy: &RoutingPolicy,
    inputs: &[Input<'_>],
    before: Option<dangling::Before>,
    batch: bool,
    ordered: bool,
    explain: bool,
) -> Result<()> {
    policy.validate("policy")?;
    let (requests, mut original_ports): (Vec<_>, Vec<_>) = inputs
        .iter()
        .enumerate()
        .map(|(i, net)| {
            net.resolve(
                project,
                owner,
                aliases,
                policy,
                batch.then_some(i),
                &mut change.value,
            )
            .map(|resolved| (resolved.request, resolved.original))
            .map_err(|mut e| {
                e.details["circuit"] = owner.into();
                if let Ok(ports) = net
                    .endpoints
                    .iter()
                    .map(|p| p.resolve(project, owner, aliases))
                    .collect::<Result<Vec<_>>>()
                {
                    e.details["ports"] = json!(ports);
                }
                net.indexed(e, batch.then_some(i))
            })
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .unzip();
    change.value["circuit"] = owner.into();
    change.value["wires"] = json!([]);
    change.value["tunnels"] = json!([]);
    let (outcomes, summary) = plan_batch(
        project,
        owner,
        &requests,
        policy,
        ids,
        change,
        Some(inputs),
        before,
        batch,
        ordered,
        explain,
    )
    .map_err(|mut e| {
        if let Some(i) = e.details["net_index"].as_u64() {
            let i = i as usize;
            inputs[i].attribute(&mut e, project, owner, aliases, &requests[i]);
            e = inputs[i].indexed(e, batch.then_some(i));
        }
        e
    })?;
    for check in &mut change.checks {
        check.original_ports = std::mem::take(&mut original_ports[check.index.unwrap_or(0)]);
    }
    if batch {
        change.value["nets"] = outcomes;
        change.value["summary"] = summary;
    } else {
        change.value["mode"] = outcomes[0]["mode"].clone();
    }
    Ok(())
}

pub(super) fn batch(
    project: &mut Project,
    owner: Id,
    requests: &[routing::NetRequest],
    policy: &RoutingPolicy,
    ids: &mut BatchIds,
    change: &mut super::Change,
    ordered: bool,
) -> Result<(Value, Value)> {
    plan_batch(
        project, owner, requests, policy, ids, change, None, None, true, ordered, false,
    )
}

#[allow(clippy::too_many_arguments)]
fn plan_batch(
    project: &mut Project,
    owner: Id,
    requests: &[routing::NetRequest],
    policy: &RoutingPolicy,
    ids: &mut BatchIds,
    change: &mut super::Change,
    inputs: Option<&[Input<'_>]>,
    before: Option<dangling::Before>,
    batch: bool,
    ordered: bool,
    explain: bool,
) -> Result<(Value, Value)> {
    let mut config = routing::BatchConfig::from(policy);
    let circuit = circuit(project, owner)?;
    use crate::project::inspection::LabelMode;
    let labels = match policy.avoid_labels {
        LabelAvoidance::None => None,
        LabelAvoidance::Estimated => Some(LabelMode::Estimated),
        LabelAvoidance::Measured => Some(LabelMode::Measured),
    };
    let geometry = labels.map(|mode| mode.geometry(&change.fonts));
    if let Some(geometry) = &geometry {
        config.keepouts.extend(
            geometry.route_labels(circuit, policy.label_policy == Some(LabelPolicy::Soft))?,
        );
    }
    let measurement_error = std::cell::OnceCell::new();
    let plan = routing::route_batch_with_labels(circuit, requests, &config, ordered, &|t| {
        let Some(geometry) = &geometry else {
            return t.estimated_labels();
        };
        geometry
            .items(t, &mut Default::default())
            .unwrap_or_else(|e| {
                let _ = measurement_error.set(e);
                Vec::new()
            })
    });
    if let Some(e) = measurement_error.into_inner() {
        return Err(e);
    }
    let plan = plan.map_err(|e| {
        let (ports, guide) = match &e {
            RouteError::InNet { index, .. } => {
                let r = &requests[*index];
                (r.endpoints.as_slice(), r.guide.as_ref())
            }
            _ => (&[][..], None),
        };
        if let RouteError::InNet {
            attempts, error, ..
        } = &e
        {
            let (start, stub) = match error.as_ref() {
                RouteError::SearchFailed(f) => (f.start, false),
                RouteError::StubFailed { summary, .. } => (Some(summary.point), true),
                _ => (None, false),
            };
            let blocked = ports
                .iter()
                .copied()
                .filter(|&(id, port)| {
                    start.is_none_or(|p| {
                        circuit
                            .component(id)
                            .is_some_and(|c| c.ports().get(port) == Some(&p))
                    })
                })
                .collect::<Vec<_>>();
            let mut failure = route_error(e.clone(), owner, ports, guide);
            if failure.code == "route_blocked" {
                let reason = failure.details["reason"]
                    .as_str()
                    .unwrap_or("route_blocked");
                failure.details["blocker_summary"] =
                    json!(attempts.blocker_summary(circuit, &blocked, reason, stub));
            }
            failure
        } else {
            route_error(e, owner, ports, guide)
        }
    })?;
    let before = match before {
        Some(before) => before,
        None => dangling::Before::capture(circuit, owner, ids)?,
    };
    let mut ends = std::collections::BTreeMap::new();
    let mut outcomes = Vec::new();
    let (mut wired, mut tunneled, mut already) = (0, 0, 0);
    let (mut wires, mut tunnels) = (0, 0);
    if explain && batch {
        let mut order: Vec<_> = (0..plan.nets.len()).collect();
        order.sort_by_key(|i| (plan.nets[*i].pass, plan.nets[*i].trial_index));
        change.value["routing_order"] = json!(order);
    }
    for (index, (request, mut net)) in requests.iter().zip(plan.nets).enumerate() {
        for &(a, b) in &net.route.wires {
            ends.entry(a).or_insert(index);
            ends.entry(b).or_insert(index);
        }
        let spine = std::mem::take(&mut net.route.spine);
        let route = apply_plan(
            project,
            owner,
            std::mem::take(&mut net.route),
            ids,
            &change.value,
        )?;
        if let Some(inputs) = inputs
            && (explain
                || policy.forbid_unrelated_label_hits
                || !net.label_hits.is_empty()
                || (!policy.quality.legacy() && policy.max_crossings.is_some())
                || inputs[index].controls.checked()
                || request.constraints.exact_name && !route.tunnels.is_empty())
        {
            let mut check = Verification::new(
                ids,
                owner,
                batch.then_some(index),
                &request.endpoints,
                &request.constraints,
                request.guide.as_ref(),
                inputs[index].controls.hard_limits,
                &net,
                &route.wires,
            );
            check.lane = inputs[index].lane;
            check.capture(project, spine, &route.tunnels, policy, ordered, &net)?;

            change.checks.push(check);
        }
        let mode = if !route.tunnels.is_empty() {
            tunneled += 1;
            "tunnel"
        } else if route.wires.is_empty() {
            already += 1;
            "already_connected"
        } else {
            wired += 1;
            "wire"
        };
        wires += route.wires.len();
        tunnels += route.tunnels.len();
        outcomes.push(json!({"name":request.name,"mode":mode,"wires_added":route.wires.len(),"tunnels_added":route.tunnels.len(),
            "crossings":net.crossings,"span":net.span,"tunnel_label":route.tunnels.first().map(|t|&t["label"]),"tunnel_trigger":net.tunnel_trigger,"pass_index":net.pass,"trial_index":net.trial_index}));
        if net.recovered {
            outcomes[index]["recovered"] = true.into();
            outcomes[index]["recovery_strategy"] = net.recovery_strategy.into();
        }
        if let Some(lane) = inputs.and_then(|inputs| inputs[index].lane) {
            lane.record(outcomes.last_mut().unwrap());
        }
        change.routed.entry(owner).or_default().extend(route.wires);
        for mut item in route.tunnels {
            if batch {
                item["circuit"] = owner.into();
            }
            change.value["tunnels"].as_array_mut().unwrap().push(item);
        }
    }
    super::check_limits(project)?;
    let mut added = Vec::new();
    let c = &project.circuit(owner).unwrap().circuit;
    let mut by_net = vec![vec![]; outcomes.len()];
    let (normalized, additions) = before.additions(c, owner, ids)?;
    for end in additions {
        let [x, y] = end.point;
        if let Some(&i) = ends.get(&slew_core::Point::new(x, y)) {
            by_net[i].push(end.clone());
            added.push(end);
        }
    }
    for (i, new) in by_net.iter().enumerate() {
        let forbid = inputs
            .and_then(|inputs| inputs[i].controls.forbid_dangling)
            .unwrap_or(policy.forbid_dangling);
        if forbid && !new.is_empty() {
            return Err(dangling::blocked(&normalized, owner, i, &requests[i], new));
        }
        outcomes[i]["new_dangling_ends"] = json!(new);
        outcomes[i]["dangling_ends_added"] = new.len().into();
    }
    if inputs.is_some() {
        change.value["new_dangling_ends"] = json!(added);
        change.value["dangling_ends_added"] = added.len().into();
    }
    Ok((
        Value::Array(outcomes),
        json!({"dangling_ends_added":added.len(),"routed_wire":wired,"routed_tunnel":tunneled,"already_connected":already,
        "total_wires_added":wires,"total_tunnels_added":tunnels,"total_crossings":plan.total_crossings}),
    ))
}
