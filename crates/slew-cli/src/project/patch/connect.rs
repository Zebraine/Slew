//! Semantic port addressing and application of a complete core wiring plan.
use super::{Aliases, BatchIds, Reference, Scope, circuit, invalid};
use crate::{Error, Result, project::point};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Component, Id, Project,
    routing::{self, RouteError, RouteStyle},
};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    #[serde(flatten)]
    target: Target,
    port: Port,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Target {
    Id(Id),
    AgentId(String),
    Alias(String),
    Label(String),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum Port {
    Index(u64),
    Name(String),
}

impl Endpoint {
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
    fn resolve(&self, c: &Component) -> Result<(Id, usize)> {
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
    Tunnel,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Options {
    #[serde(default)]
    fallback: RouteFallback,
    #[serde(default)]
    style: Style,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    tunnel_name: Option<String>,
}

impl Options {
    pub(super) fn apply<'a>(
        &self,
        project: &mut Project,
        scope: &Scope,
        endpoints: impl ExactSizeIterator<Item = &'a Endpoint>,
        aliases: &Aliases,
        ids: &mut BatchIds,
        change: &mut Value,
    ) -> Result<(Id, Vec<Id>)> {
        let owner = scope.required(project, aliases)?;
        if !(2..=64).contains(&endpoints.len()) {
            return Err(invalid("connect_net requires 2 to 64 endpoints."));
        }
        if self.tunnel_name.is_some() && self.fallback != RouteFallback::Tunnel {
            return Err(invalid("tunnel_name requires fallback \"tunnel\"."));
        }
        let ports = endpoints
            .map(|e| e.resolve(project, owner, aliases))
            .collect::<Result<Vec<_>>>()?;
        let style = if self.style == Style::Tunnel {
            RouteStyle::Tunnel
        } else {
            self.fallback.style()
        };
        let route = route(
            project,
            owner,
            &ports,
            style,
            self.tunnel_name.as_deref(),
            ids,
        )?;
        change["circuit"] = owner.into();
        change["mode"] = if !route.tunnels.is_empty() {
            "tunnel"
        } else if route.wires.is_empty() {
            "already_connected"
        } else {
            "wire"
        }
        .into();
        change["tunnels"] = Value::Array(route.tunnels);
        change["wires"] = json!([]);
        Ok((owner, route.wires))
    }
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
    pub wires: Vec<Id>,
    pub tunnels: Vec<Value>,
}

pub(super) fn route(
    project: &mut Project,
    owner: Id,
    ports: &[(Id, usize)],
    style: RouteStyle,
    name: Option<&str>,
    ids: &mut BatchIds,
) -> Result<Routed> {
    let plan = routing::route(circuit(project, owner)?, ports, style, name)
        .map_err(|error| route_error(error, owner, ports))?;
    apply_plan(project, owner, plan, ids)
}

fn route_error(error: RouteError, owner: Id, ports: &[(Id, usize)]) -> Error {
    let mut e = match error {
        RouteError::WidthMismatch(widths) => {
            let mut e = Error::new(
                "width_mismatch",
                "The selected ports have incompatible bit widths.",
            );
            e.details["widths"] = json!(widths);
            return e;
        }
        RouteError::InvalidEndpoint => return invalid("Invalid routing endpoint."),
        RouteError::InvalidTunnelName => {
            return invalid("Use a fresh, nonblank tunnel label of at most 64 characters.");
        }
        RouteError::InvalidGuide {
            reason,
            waypoint,
            point: conflict,
        } => {
            let mut e = Error::new("invalid_route", reason);
            if let Some(i) = waypoint {
                e.details["waypoint_index"] = i.into();
            }
            if let Some(p) = conflict {
                e.details["conflict_point"] = json!(point(p));
            }
            e
        }
        RouteError::BlockedAt { point: p, waypoint } => {
            let mut e = Error::new(
                "route_blocked",
                "The requested wire path is blocked or exceeds the search limits.",
            );
            e.details["conflict_point"] = json!(point(p));
            if let Some(i) = waypoint {
                e.details["waypoint_index"] = i.into();
            }
            e
        }
        RouteError::Blocked => Error::new(
            "route_blocked",
            "No clear route within the grid search limits.",
        ),
        RouteError::InNet { index, error } => {
            let mut e = route_error(*error, owner, ports);
            e.details["net_index"] = index.into();
            return e;
        }
    };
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
        ids.add_item(c, AgentIdKind::Component, id, &mut item);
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
    Ok(Routed { wires, tunnels })
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    #[serde(flatten)]
    scope: Scope,
    nets: Vec<Net>,
    #[serde(default)]
    policy: crate::policy::RoutingPolicy,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Net {
    endpoints: Vec<Endpoint>,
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
        if self.nets.is_empty() {
            return Err(invalid("Supply at least one net."));
        }
        let requests = self
            .nets
            .iter()
            .map(|net| {
                let endpoints = net
                    .endpoints
                    .iter()
                    .map(|p| p.resolve(project, owner, aliases))
                    .collect::<Result<_>>()?;
                let style = match net.style {
                    NetStyle::Auto => None,
                    NetStyle::Wire => Some(RouteStyle::Wire),
                    NetStyle::Tunnel => Some(RouteStyle::Tunnel),
                };
                Ok(routing::NetRequest {
                    endpoints,
                    style,
                    name: net.name.clone(),
                    guide: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        change.value["circuit"] = owner.into();
        change.value["wires"] = json!([]);
        change.value["tunnels"] = json!([]);
        let (outcomes, summary) = batch(project, owner, &requests, &self.policy, ids, change)?;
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
    let plan =
        routing::route_batch(circuit(project, owner)?, requests, &policy.into()).map_err(|e| {
            let ports = match &e {
                RouteError::InNet { index, .. } => requests[*index].endpoints.as_slice(),
                _ => &[],
            };
            route_error(e, owner, ports)
        })?;
    let mut outcomes = Vec::new();
    let (mut wired, mut tunneled, mut already) = (0, 0, 0);
    let (mut wires, mut tunnels) = (0, 0);
    for (request, net) in requests.iter().zip(plan.nets) {
        let route = apply_plan(project, owner, net.route, ids)?;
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
