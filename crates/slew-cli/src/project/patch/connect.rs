//! Semantic port addressing and application of a complete core wiring plan.
mod constraints;
use super::{Aliases, BatchIds, Reference, Scope, circuit, invalid};
use crate::{
    Error, Result,
    policy::{Intent, RoutingPolicy, RoutingPreset, TunnelPolicy},
    project::point,
};
pub use constraints::Controls;
use constraints::Order;
pub(in crate::project::patch) use constraints::{Verification, verify};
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

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum RouteFallback {
    #[default]
    Error,
    Tunnel,
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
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
#[derive(Debug, Deserialize, Serialize)]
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
        strict: bool,
    ) -> Result<Option<RouteGuide>> {
        if !matches!(self.trunk, Some(GuideInput::Invalid(_)))
            && !self
                .waypoints
                .iter()
                .flatten()
                .any(|p| matches!(p, GuideInput::Invalid(_)))
        {
            return self.resolve(owner, ports, strict);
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
            .resolve(owner, ports, strict)
    }

    fn constraint(&self, strict: bool) -> Option<&'static str> {
        if self.waypoints.as_ref().is_some_and(|w| !w.is_empty()) {
            Some("waypoints")
        } else if self.trunk.is_some() {
            Some("trunk")
        } else if self.route_mode.is_some() {
            Some("route_mode")
        } else if self
            .corner
            .is_some_and(|c| !strict || c != RouteCorner::Auto)
        {
            Some("corner")
        } else {
            None
        }
    }

    fn resolve(
        &self,
        owner: Id,
        ports: &[(Id, usize)],
        strict: bool,
    ) -> Result<Option<RouteGuide>> {
        let inputs = self.waypoints.as_deref().unwrap_or_default();
        if self.constraint(strict).is_none() {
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
    intent: Option<Intent>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    policy: Option<RoutingPolicy>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    fallback: Option<RouteFallback>,
    #[serde(default)]
    style: Style,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    #[serde(alias = "name")]
    tunnel_name: Option<String>,
}

fn field_error(path: &str, message: &str) -> Error {
    let mut error = super::field_error(path, message);
    error.details["phase"] = "route".into();
    error
}

impl Options {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply<'a>(
        &self,
        project: &mut Project,
        scope: &Scope,
        endpoints: impl ExactSizeIterator<Item = &'a Endpoint> + Clone,
        guide: &GuideOptions,
        controls: &Controls,
        pair: bool,
        aliases: &Aliases,
        ids: &mut BatchIds,
    ) -> Result<Routed> {
        let owner = scope.required(project, aliases)?;
        if !(2..=64).contains(&endpoints.len()) {
            return Err(invalid("connect_net requires 2 to 64 endpoints."));
        }
        let default_policy = RoutingPolicy::default();
        let policy = self.policy.as_ref().unwrap_or(&default_policy);
        policy.validate_intent(self.intent, "policy")?;
        let strict = policy.strict(self.intent);
        let constraint = guide.constraint(strict);
        let wire = self.style == Style::Wire || constraint.is_some();
        let fallback = self.fallback.unwrap_or_else(|| {
            if !wire && policy.allows_fallback() {
                RouteFallback::Tunnel
            } else {
                RouteFallback::Error
            }
        });
        if strict {
            if self.style == Style::Tunnel
                && let Some(field) = constraint
            {
                return Err(field_error(field, "A tunnel cannot have a wire guide."));
            }
            if wire && fallback == RouteFallback::Tunnel {
                return Err(field_error(
                    "fallback",
                    "Wire routes and guides cannot fall back to tunnels.",
                ));
            }
            if (self.style == Style::Tunnel || fallback == RouteFallback::Tunnel)
                && policy.preset == RoutingPreset::ZeroTunnel
            {
                return Err(field_error(
                    "policy.preset",
                    "The zero_tunnel preset forbids tunnels.",
                ));
            }
            if self.tunnel_name.is_some()
                && self.style != Style::Tunnel
                && (wire || fallback != RouteFallback::Tunnel)
            {
                return Err(field_error(
                    "tunnel_name",
                    "Supply a name only for an explicit or permitted tunnel.",
                ));
            }
        } else if !(controls.exact_tunnel() && self.style == Style::Tunnel)
            && self.tunnel_name.is_some()
            && fallback != RouteFallback::Tunnel
            && guide.trunk.is_none()
        {
            return Err(invalid("tunnel_name requires fallback \"tunnel\"."));
        }
        let mut ports = endpoints
            .clone()
            .enumerate()
            .map(|(index, e)| {
                e.resolve(project, owner, aliases)
                    .inspect(|p| {
                        let path = if pair {
                            ["from", "to"][index].to_owned()
                        } else {
                            format!("endpoints[{index}]")
                        };
                        aliases.resolved(owner, p.0, super::Role::Read, &path);
                    })
                    .map_err(|error| endpoint_error(error, index, owner))
            })
            .collect::<Result<Vec<_>>>()?;
        let style = if self.style == Style::Tunnel {
            RouteStyle::Tunnel
        } else if self.style == Style::Wire {
            RouteStyle::Wire
        } else {
            fallback.style()
        };
        let mut axes = super::axes::Axes::new(project, owner, aliases);
        let guide = guide.resolved(&mut axes, owner, &ports, strict)?;
        let constraints = controls.resolve(
            project,
            owner,
            aliases,
            &mut axes,
            &mut ports,
            guide.as_ref(),
            style,
            self.tunnel_name.as_deref(),
        )?;
        if constraints.fixed() && self.fallback == Some(RouteFallback::Tunnel) {
            return Err(field_error(
                "fallback",
                "A fixed root or tap requires a wire.",
            ));
        }
        let alignment = axes.reports;
        let mut routed = if constraints.fixed() {
            let plan = routing::route_fixed(
                circuit(project, owner)?,
                &ports,
                guide.as_ref(),
                &constraints,
            )
            .map_err(|err| {
                let mut e = route_error(err, owner, &ports, guide.as_ref());
                controls.attribute_tap(&mut e, project, owner, aliases, endpoints);
                e
            })?;
            apply_plan(project, owner, plan, ids)?
        } else {
            route(
                project,
                owner,
                &ports,
                style,
                self.tunnel_name.as_deref(),
                guide.as_ref(),
                ids,
            )?
        };
        if constraints.exact_name && !routed.tunnels.is_empty() && self.tunnel_name.is_none() {
            return Err(field_error(
                "tunnel_name",
                "An exact tunnel requires a name.",
            ));
        }
        routed.alignment = alignment;
        if self.explain == Some(true) || controls.checked() {
            let mut evidence = routing::NetRoute::single();
            if !routed.tunnels.is_empty() {
                evidence.tunnel_trigger = Some(if style == RouteStyle::Tunnel {
                    "explicit"
                } else {
                    "blocked"
                });
            }
            routed.check = Some(Verification::new(
                ids,
                owner,
                None,
                &ports,
                &constraints,
                guide.as_ref(),
                controls.hard_limits,
                &evidence,
                &routed.wires,
            ));
        }
        Ok(routed)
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

impl RouteFallback {
    pub(super) fn style(self) -> RouteStyle {
        match self {
            Self::Tunnel => RouteStyle::WireOrTunnel,
            Self::Error => RouteStyle::Wire,
        }
    }
}

pub(super) struct Routed {
    check: Option<Verification>,
    owner: Id,
    alignment: Vec<Value>,
    pub wires: Vec<Id>,
    pub tunnels: Vec<Value>,
}

impl Routed {
    pub(super) fn record(self, change: &mut super::Change) {
        if let Some(check) = self.check {
            change.checks.push(check);
        }
        if !self.alignment.is_empty() {
            change.value["alignment"] = self.alignment.into();
        }
        change.value["circuit"] = self.owner.into();
        change.value["mode"] = if !self.tunnels.is_empty() {
            "tunnel"
        } else if self.wires.is_empty() {
            "already_connected"
        } else {
            "wire"
        }
        .into();
        change.value["tunnels"] = Value::Array(self.tunnels);
        change.value["wires"] = json!([]);
        change.routed.insert(self.owner, self.wires);
    }
}

pub(super) fn route(
    project: &mut Project,
    owner: Id,
    ports: &[(Id, usize)],
    style: RouteStyle,
    name: Option<&str>,
    guide: Option<&RouteGuide>,
    ids: &mut BatchIds,
) -> Result<Routed> {
    let plan = routing::route_with_guide(circuit(project, owner)?, ports, style, name, guide)
        .map_err(|error| route_error(error, owner, ports, guide))?;
    apply_plan(project, owner, plan, ids)
}

fn blocker(b: &routing::Blocker) -> Value {
    json!({"reason":b.reason,"point":point(b.point),"component_id":b.component,"wire_id":b.wire,
    "foreign_net":b.foreign_net,"bounds":b.bounds.map(|(a,b)|[point(a),point(b)]),
    "segment":[point(b.segment.0),point(b.segment.1)]})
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
            "tunnel_name",
            "Use a fresh, nonblank tunnel label of at most 64 characters.",
        ),
        RouteError::InvalidGuide {
            off_grid,
            reason,
            waypoint,
            point: conflict,
        } => {
            let mut e = if guide.is_some_and(|g| g.trunk.is_some()) {
                invalid(reason)
            } else {
                Error::new("invalid_route", reason)
            };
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
            e.details["reason"] = f.reason.into();
            e.details["blockers"] = f.blockers.iter().map(blocker).collect();
            e.details["leg"] = json!({"from":f.start.map(point),"to":f.destination.map(point)});
            e.details["search"] = json!({"window":[point(f.window.0),point(f.window.1)],"pops_used":f.pops_used,"pop_limit":f.pop_limit});
            if let Some(i) = f.waypoint {
                e.details["waypoint_index"] = i.into();
            }
            e
        }
        RouteError::StubFailed { start, blockers } => {
            let mut e = Error::new("route_blocked", "No clear tunnel stub.");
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
            if let Some(path) = e.details["field_path"].as_str() {
                e.details["field_path"] = format!("nets[{index}].{path}").into();
            }
            if e.code == "route_blocked" {
                e.details["blocked_nets"] = json!(blocked_nets);
            }
            return e;
        }
    };
    e.details["phase"] = "route".into();
    e.details["circuit"] = owner.into();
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
) -> Result<Routed> {
    for t in &plan.tunnels {
        slew_file::validate_component(t, project).map_err(invalid)?;
    }
    let c = circuit(project, owner)?;
    let mut tunnels = Vec::new();
    for t in plan.tunnels {
        let mut item = json!({"label":t.label,"position":point(t.position),"bits":t.bits});
        let id = c.add_component(t);
        ids.add_item(
            owner,
            c,
            AgentIdKind::Component,
            id,
            &mut item,
            &format!("tunnels[{}].id", tunnels.len()),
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
    Ok(Routed {
        check: None,
        alignment: vec![],
        owner,
        wires,
        tunnels,
    })
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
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
    nets: Vec<Net>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    intent: Option<Intent>,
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
    style: NetStyle,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum NetStyle {
    #[default]
    Auto,
    Wire,
    Tunnel,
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
        self.policy.validate_intent(self.intent, "policy")?;
        if self.nets.is_empty() {
            return Err(invalid("Supply at least one net."));
        }
        let requests = self
            .nets
            .iter()
            .enumerate()
            .map(|(index, net)| {
                let strict = self.policy.strict(self.intent);
                let in_net = |mut error: Error| {
                    error.details["net_index"] = index.into();
                    if let Some(path) = error.details["field_path"].as_str()
                        && !path.starts_with("policy.")
                    {
                        error.details["field_path"] = format!("nets[{index}].{path}").into();
                    }
                    error
                };
                if strict && matches!(net.style, NetStyle::Tunnel) {
                    if let Some(field) = net.guide.constraint(strict) {
                        return Err(in_net(field_error(
                            field,
                            "A tunnel cannot have a wire guide.",
                        )));
                    }
                    if self.policy.preset == RoutingPreset::ZeroTunnel {
                        return Err(in_net(field_error(
                            "policy.preset",
                            "The zero_tunnel preset forbids tunnels.",
                        )));
                    }
                    if self.policy.tunnel_policy == TunnelPolicy::Never {
                        return Err(in_net(field_error(
                            "policy.tunnel_policy",
                            "The never policy forbids batch tunnels.",
                        )));
                    }
                }
                let mut endpoints = net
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
                                    &format!("nets[{index}].endpoints[{i}]"),
                                );
                            })
                            .map_err(|e| in_net(endpoint_error(e, i, owner)))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let mut axes = super::axes::Axes::new(project, owner, aliases);
                axes.prefix = format!("nets[{index}].");
                let guide = net
                    .guide
                    .resolved(&mut axes, owner, &endpoints, strict)
                    .map_err(in_net)?;
                let style = match net.style {
                    NetStyle::Auto => None,
                    NetStyle::Wire => Some(RouteStyle::Wire),
                    NetStyle::Tunnel => Some(RouteStyle::Tunnel),
                };
                let constraints = net
                    .controls
                    .resolve(
                        project,
                        owner,
                        aliases,
                        &mut axes,
                        &mut endpoints,
                        guide.as_ref(),
                        style.unwrap_or(RouteStyle::WireOrTunnel),
                        net.name.as_deref(),
                    )
                    .map_err(in_net)?;
                if constraints.exact_name
                    && style == Some(RouteStyle::Tunnel)
                    && (self.policy.tunnel_policy == TunnelPolicy::Never
                        || self.policy.preset == RoutingPreset::ZeroTunnel)
                {
                    return Err(in_net(field_error(
                        "style",
                        "The selected policy forbids this exact tunnel.",
                    )));
                }
                if !axes.reports.is_empty() {
                    change.value["alignment"][index.to_string()] = axes.reports.into();
                }
                Ok(routing::NetRequest {
                    constraints,
                    endpoints,
                    style,
                    name: net.name.clone(),
                    guide,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        change.value["circuit"] = owner.into();
        change.value["wires"] = json!([]);
        change.value["tunnels"] = json!([]);
        let (outcomes, summary) = plan_batch(
            project,
            owner,
            &requests,
            &self.policy,
            ids,
            change,
            Some(self),
        )
        .map_err(|mut e| {
            if let Some(i) = e.details["net_index"].as_u64() {
                let net = &self.nets[i as usize];
                net.controls
                    .attribute_tap(&mut e, project, owner, aliases, net.endpoints.iter());
            }
            e
        })?;
        change.value["nets"] = outcomes;
        change.value["summary"] = summary;
        Ok(())
    }
}

pub(super) fn batch(
    project: &mut Project,
    owner: Id,
    requests: &[routing::NetRequest],
    policy: &crate::policy::RoutingPolicy,
    ids: &mut BatchIds,
    change: &mut super::Change,
) -> Result<(Value, Value)> {
    plan_batch(project, owner, requests, policy, ids, change, None)
}

fn plan_batch(
    project: &mut Project,
    owner: Id,
    requests: &[routing::NetRequest],
    policy: &RoutingPolicy,
    ids: &mut BatchIds,
    change: &mut super::Change,
    batch: Option<&Batch>,
) -> Result<(Value, Value)> {
    let ordered = batch.is_some_and(|b| matches!(b.order, Some(Order::Request)));
    let plan =
        routing::route_batch_ordered(circuit(project, owner)?, requests, &policy.into(), ordered)
            .map_err(|e| {
            let (ports, guide) = match &e {
                RouteError::InNet { index, .. } => {
                    let request = &requests[*index];
                    (request.endpoints.as_slice(), request.guide.as_ref())
                }
                _ => (&[][..], None),
            };
            let mut error = route_error(e, owner, ports, guide);
            if let Some(index) = error.details["net_index"].as_u64() {
                let request = &requests[index as usize];
                if request.constraints.exact_name
                    && error.details["field_path"] == format!("nets[{index}].tunnel_name")
                {
                    error.details["field_path"] = format!("nets[{index}].name").into();
                    error.details["name"] = json!(request.name);
                }
                if !request.constraints.taps.is_empty() && error.details.get("field_path").is_none()
                {
                    error.details["field_path"] = format!("nets[{index}].taps").into();
                }
            }
            error
        })?;
    let mut outcomes = Vec::new();
    let (mut wired, mut tunneled, mut already) = (0, 0, 0);
    let (mut wires, mut tunnels) = (0, 0);
    if batch.is_some_and(|b| b.explain == Some(true)) {
        let mut order: Vec<_> = (0..plan.nets.len()).collect();
        order.sort_by_key(|i| (plan.nets[*i].pass, plan.nets[*i].trial_index));
        change.value["routing_order"] = json!(order);
    }
    for (index, (request, mut net)) in requests.iter().zip(plan.nets).enumerate() {
        let route = apply_plan(project, owner, std::mem::take(&mut net.route), ids)?;
        if let Some(batch) = batch
            && (batch.explain == Some(true) || batch.nets[index].controls.checked())
        {
            change.checks.push(Verification::new(
                ids,
                owner,
                Some(index),
                &request.endpoints,
                &request.constraints,
                request.guide.as_ref(),
                batch.nets[index].controls.hard_limits,
                &net,
                &route.wires,
            ));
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
            "crossings":net.crossings,"span":net.span,"tunnel_label":route.tunnels.first().map(|t|&t["label"])}));
        change.routed.entry(owner).or_default().extend(route.wires);
        for mut item in route.tunnels {
            item["circuit"] = owner.into();
            change.value["tunnels"].as_array_mut().unwrap().push(item);
        }
    }
    super::check_limits(project)?;
    Ok((
        Value::Array(outcomes),
        json!({"routed_wire":wired,"routed_tunnel":tunneled,"already_connected":already,
        "total_wires_added":wires,"total_tunnels_added":tunnels,"total_crossings":plan.total_crossings}),
    ))
}
