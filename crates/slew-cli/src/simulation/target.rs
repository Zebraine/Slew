//! Resolve instance and port identities while the session's topology is fixed.
use super::{Signal, suggestions, tone, value};
use crate::{Error, Result, supplied};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_core::{AgentIdKind, CircuitDefinition, Component, Id, Kind, Project};
use slew_sim::ProjectSimulator;

pub(crate) const MAX_WATCH: usize = 256;
pub(crate) const MAX_DEPTH: usize = 32;

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(try_from = "Fields")]
pub struct Identity {
    #[serde(flatten)]
    key: Key,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Key {
    Id(Id),
    AgentId(String),
    Label(String),
}

#[derive(Deserialize)]
struct Fields {
    #[serde(default, deserialize_with = "supplied")]
    id: Option<Id>,
    #[serde(default, deserialize_with = "supplied")]
    agent_id: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    label: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    kind: Option<String>,
}

impl TryFrom<Fields> for Identity {
    type Error = String;

    fn try_from(fields: Fields) -> std::result::Result<Self, Self::Error> {
        let key = match (fields.id, fields.agent_id, fields.label) {
            (Some(id), None, None) => Key::Id(id),
            (None, Some(text), None) => Key::AgentId(text),
            (None, None, Some(label)) => Key::Label(label.trim().into()),
            _ => return Err("Supply exactly one of id, agent_id or label.".into()),
        };
        let kind = fields
            .kind
            .map(|name| {
                crate::project::catalog::kind_name(&name)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("Unknown component kind {name}."))
            })
            .transpose()?;
        Ok(Self { key, kind })
    }
}

impl Identity {
    fn named(name: &str) -> Self {
        let name = name.trim();
        let key = if AgentIdKind::Component.decode(name).is_some() {
            Key::AgentId(name.into())
        } else {
            Key::Label(name.into())
        };
        Self { key, kind: None }
    }

    fn short(item: &Value, code: &'static str) -> Result<Self> {
        item.as_u64()
            .map(|id| Self {
                key: Key::Id(id),
                kind: None,
            })
            .or_else(|| item.as_str().map(Self::named))
            .ok_or_else(|| Error::new(code, "Expected a numeric ID, component agent_id or label."))
    }

    pub(super) fn input_id(&self, scope: &Scope<'_>) -> Result<Id> {
        // Retain the control's invalid_input error for an unknown numeric ID.
        match &self.key {
            Key::Id(id) if self.kind.is_none() => Ok(*id),
            _ => Ok(scope.component(self)?.id),
        }
    }

    fn resolve<'p>(&self, def: &'p CircuitDefinition, instance: bool) -> Result<&'p Component> {
        let code = if instance {
            "invalid_path"
        } else {
            "invalid_target"
        };
        let tag = match &self.key {
            Key::AgentId(text) => Some(
                AgentIdKind::Component
                    .decode(text)
                    .ok_or_else(|| Error::new(code, "Invalid component agent_id."))?,
            ),
            Key::Label(label) if label.is_empty() => {
                return Err(Error::new(
                    code,
                    "An empty label cannot identify a component.",
                ));
            }
            _ => None,
        };
        let mut matches = def.circuit.components.iter().filter(|c| {
            if (instance && !matches!(c.kind, Kind::Subcircuit(_)))
                || self
                    .kind
                    .as_deref()
                    .is_some_and(|kind| c.kind.name() != kind)
            {
                return false;
            }
            match &self.key {
                Key::Id(id) => *id == c.id,
                Key::AgentId(_) => def.circuit.agent_ids.items.get(&c.id) == tag.as_ref(),
                Key::Label(name) => {
                    c.label.trim() == name || (instance && c.interface.name.trim() == name)
                }
            }
        });
        let Some(first) = matches.next() else {
            let mut error = Error::new(
                code,
                if instance {
                    "No matching subcircuit instance."
                } else {
                    "No matching component."
                },
            );
            error.details = json!({"circuit":def.id,"target":self});
            return Err(error);
        };
        if let Some(second) = matches.next() {
            let mut error = Error::new(
                "ambiguous_target",
                "Multiple matches. Use a numeric ID or agent_id.",
            );
            let candidates: Vec<_> = [first, second]
                .into_iter()
                .chain(matches)
                .map(|c| identity(def, c))
                .collect();
            error.details = json!({"circuit":def.id, "candidates":candidates});
            return Err(error);
        }
        Ok(first)
    }
}

fn identity(def: &CircuitDefinition, c: &Component) -> Value {
    json!({"id":c.id,"agent_id":AgentIdKind::Component.encode(def.circuit.agent_ids.items[&c.id]),
        "label":c.label,"kind":c.kind.name()})
}

#[derive(Clone)]
pub(super) struct Scope<'p> {
    project: &'p Project,
    pub path: Vec<Id>,
    pub(super) chain: Vec<(&'p CircuitDefinition, &'p Component)>,
    pub def: &'p CircuitDefinition,
}

impl<'p> Scope<'p> {
    pub fn root(project: &'p Project, sim: &ProjectSimulator) -> Self {
        Self {
            project,
            path: vec![],
            chain: vec![],
            def: project.circuit(sim.root()).expect("selected circuit"),
        }
    }

    pub fn resolve(project: &'p Project, sim: &ProjectSimulator, path: &[Value]) -> Result<Self> {
        if path.len() > MAX_DEPTH {
            return Err(Error::new(
                "invalid_path",
                "Instance path exceeds 32 levels.",
            ));
        }
        let mut scope = Self::root(project, sim);
        for (index, segment) in path.iter().enumerate() {
            let component = Identity::short(segment, "invalid_path")
                .and_then(|id| id.resolve(scope.def, true))
                .map_err(|mut e| {
                    e.details["path_index"] = index.into();
                    e
                })?;
            let Kind::Subcircuit(child) = component.kind else {
                unreachable!()
            };
            scope.path.push(component.id);
            scope.chain.push((scope.def, component));
            scope.def = project
                .circuit(child)
                .ok_or_else(|| Error::new("invalid_path", "Missing subcircuit definition."))?;
        }
        if sim.view(&scope.path).is_none() {
            return Err(Error::new(
                "invalid_path",
                "Instance is unavailable in this simulation.",
            ));
        }
        Ok(scope)
    }

    pub fn component(&self, target: &Identity) -> Result<&'p Component> {
        target.resolve(self.def, false).map_err(|mut error| {
            if error.code == "invalid_target"
                && let Key::Label(label) = &target.key
                && !label.is_empty()
            {
                error.details["suggestions"] =
                    suggestions::find(self.project, self, label, target.kind.as_deref()).into();
            }
            error
        })
    }

    pub fn describe(&self, data: &mut Value) {
        data["path"] = self.chain.iter().map(|(def, c)| identity(def, c)).collect();
        data["circuit"] = json!({"id":self.def.id,"name":self.def.name,
            "agent_id":self.def.circuit.agent_ids.circuit.map(|id| AgentIdKind::Circuit.encode(id))});
    }

    pub fn describe_component(&self, c: &Component) -> Value {
        let mut data = identity(self.def, c);
        self.describe(&mut data);
        data
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    #[serde(flatten)]
    identity: Identity,
    #[serde(default, deserialize_with = "supplied")]
    path: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "supplied")]
    port: Option<crate::project::patch::connect::Port>,
}

pub(crate) fn component_target(item: &Value) -> Result<(Identity, Vec<Value>)> {
    let target = Target::parse(item)?;
    if target.port.is_some() {
        return Err(Error::invalid(
            "A component target cannot specify a signal port.",
        ));
    }
    Ok((target.identity, target.path.unwrap_or_default()))
}

impl Target {
    fn parse(item: &Value) -> Result<Self> {
        if item.is_object() {
            return Self::deserialize(item).map_err(Error::invalid);
        }
        if let Some(text) = item.as_str()
            && let Some((prefix, name)) = text.rsplit_once('/')
        {
            let path: Vec<_> = prefix
                .split('/')
                .take(MAX_DEPTH + 1)
                .map(Value::from)
                .collect();
            return Ok(Self {
                identity: Identity::named(name),
                path: Some(path),
                port: None,
            });
        }
        Ok(Self {
            identity: Identity::short(item, "invalid_target")?,
            path: None,
            port: None,
        })
    }
}

fn default_port(circuit: Id, component: &Component) -> Result<usize> {
    let count = component.local_ports().len();
    if count == 0 {
        return Err(Error::new(
            "invalid_target",
            "Component has no signal ports.",
        ));
    }
    if count == 1 {
        return Ok(0);
    }
    let mut outputs = (0..count).filter(|&i| component.drives_port(i));
    if !matches!(component.kind, Kind::Ram | Kind::Splitter)
        && let Some(index) = outputs.next()
        && outputs.next().is_none()
    {
        return Ok(index);
    }
    let candidates: Vec<_> = (0..count)
        .map(|index| {
            json!({
                "index":index, "name":component.port_name(index),
                "role":component.port_role(index), "bits":component.port_width(index),
            })
        })
        .collect();
    let mut error = Error::new(
        "ambiguous_target",
        "Specify a signal port by name or index.",
    );
    error.details = json!({"circuit":circuit,"component":component.id,"candidates":candidates});
    Err(error)
}

pub(super) struct Port<'p> {
    pub(super) scope: Scope<'p>,
    pub(super) component: &'p Component,
    pub(super) port: usize,
}

impl<'p> Port<'p> {
    pub fn resolve(
        project: &'p Project,
        sim: &ProjectSimulator,
        default: &Scope<'p>,
        item: &Value,
    ) -> Result<Self> {
        let target = Target::parse(item)?;
        let scope = match target.path {
            Some(path) => Scope::resolve(project, sim, &path)?,
            None => default.clone(),
        };
        let component = scope.component(&target.identity)?;
        let port = match target.port {
            Some(crate::project::patch::connect::Port::Index(index)) => {
                usize::try_from(index).map_err(Error::invalid)?
            }
            Some(name) => {
                name.resolve(component)
                    .map_err(|mut e| {
                        e.code = "invalid_target";
                        e
                    })?
                    .1
            }
            None => default_port(scope.def.id, component)?,
        };
        if sim
            .view(&scope.path)
            .and_then(|v| v.port_value(component.id, port))
            .is_none()
        {
            return Err(Error::new(
                "invalid_target",
                format!("Component {} has no signal at port {port}.", component.id),
            ));
        }
        Ok(Self {
            scope,
            component,
            port,
        })
    }

    pub(super) fn resolved(&self) -> Value {
        json!({"component":self.scope.describe_component(self.component), "port":self.port,
            "port_name":self.component.port_name(self.port)})
    }

    pub fn read(&self, sim: &ProjectSimulator) -> Signal {
        sim.view(&self.scope.path)
            .and_then(|v| v.port_value(self.component.id, self.port))
            .expect("resolved port is valid until the next project edit")
    }

    pub fn project(&self, sim: &ProjectSimulator) -> Value {
        let view = sim.view(&self.scope.path).expect("resolved instance");
        let id = self.component.id;
        let v = self.read(sim);
        let mut data = self.scope.describe_component(self.component);
        data["port"] = self.port.into();
        data["bits"] = v.width().into();
        data["binary"] = v.binary().into();
        data["number"] = json!(v.number());
        data["tone"] = tone(Some(v), view.port_mismatch(id, self.port)).into();
        if let Some(stored) = view.stored_value(id) {
            data["stored"] = value(stored);
        }
        data
    }
}

pub(crate) fn validate_selector(item: &Value, path: &str) -> Result<()> {
    Target::parse(item).map(|_| ()).map_err(|mut error| {
        error.details["field_path"] = path.into();
        error
    })
}

pub(super) fn validate_watch(items: &[Value]) -> Result<()> {
    if items.len() > MAX_WATCH {
        return Err(Error::invalid("watch accepts at most 256 targets."));
    }
    for (i, item) in items.iter().enumerate() {
        Target::parse(item).map_err(|mut e| {
            e.details["watch_index"] = i.into();
            e
        })?;
    }
    Ok(())
}

pub(super) fn resolve_watch<'p>(
    project: &'p Project,
    sim: &ProjectSimulator,
    scope: &Scope<'p>,
    watch: &[Value],
) -> Result<Vec<Port<'p>>> {
    if watch.len() > MAX_WATCH {
        return Err(Error::invalid("watch accepts at most 256 targets."));
    }
    watch
        .iter()
        .enumerate()
        .map(|(i, item)| {
            Port::resolve(project, sim, scope, item).map_err(|mut e| {
                e.details["watch_index"] = i.into();
                e
            })
        })
        .collect()
}
