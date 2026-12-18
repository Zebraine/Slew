//! Semantic port addressing and application of a complete core wiring plan.
use super::{Aliases, BatchIds, Reference, Scope, circuit, invalid};
use crate::{Error, Result, project::point};
use logisim_core::{
    AgentIdKind, Component, Id, Project,
    routing::{self, RouteError, RouteStyle},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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
    fn resolve(&self, project: &Project, owner: Id, aliases: &Aliases) -> Result<(Id, usize)> {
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
                    c.label == *label && (!pins_only || c.kind == logisim_core::Kind::Pin)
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

#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum RouteFallback {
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
    ) -> Result<Vec<Id>> {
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
        let style = match (&self.style, &self.fallback) {
            (Style::Tunnel, _) => RouteStyle::Tunnel,
            (_, RouteFallback::Tunnel) => RouteStyle::WireOrTunnel,
            _ => RouteStyle::Wire,
        };
        let c = circuit(project, owner)?;
        let plan =
            routing::route(c, &ports, style, self.tunnel_name.as_deref()).map_err(|error| {
                match error {
                    RouteError::WidthMismatch(widths) => {
                        let mut e = Error::new(
                            "width_mismatch",
                            "The selected ports have incompatible bit widths.",
                        );
                        e.details["widths"] = json!(widths);
                        e
                    }
                    RouteError::InvalidEndpoint => invalid("Invalid routing endpoint."),
                    RouteError::InvalidTunnelName => {
                        invalid("Use a fresh, nonblank tunnel label of at most 64 characters.")
                    }
                    RouteError::Blocked => {
                        let mut e = Error::new(
                            "route_blocked",
                            "No clear route within the grid search limits.",
                        );
                        e.details["circuit"] = owner.into();
                        e.details["ports"] = json!(ports);
                        e
                    }
                }
            })?;
        let mode = if !plan.tunnels.is_empty() {
            "tunnel"
        } else if plan.wires.is_empty() {
            "already_connected"
        } else {
            "wire"
        };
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
        change["circuit"] = owner.into();
        change["mode"] = mode.into();
        change["tunnels"] = Value::Array(tunnels);
        change["wires"] = json!([]);
        Ok(wires)
    }
}
