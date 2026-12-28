//! Numeric, persistent and transaction-local references share scope and existence checks.
use super::journal::Role;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use slew_core::{AgentIdKind, Id, Project};

#[derive(Debug, Deserialize, Serialize)]
#[serde(try_from = "Fields", rename_all = "snake_case")]
pub enum Reference {
    Id(Id),
    AgentId(String),
    Alias(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    #[serde(default, deserialize_with = "crate::supplied")]
    id: Option<Id>,
    #[serde(default, deserialize_with = "crate::supplied")]
    agent_id: Option<String>,
    #[serde(default, deserialize_with = "crate::supplied")]
    alias: Option<String>,
}

impl TryFrom<Fields> for Reference {
    type Error = &'static str;

    fn try_from(fields: Fields) -> std::result::Result<Self, Self::Error> {
        match (fields.id, fields.agent_id, fields.alias) {
            (Some(id), None, None) => Ok(Self::Id(id)),
            (None, Some(id), None) => Ok(Self::AgentId(id)),
            (None, None, Some(alias)) => Ok(Self::Alias(alias)),
            _ => Err("Supply exactly one of id, agent_id and alias."),
        }
    }
}

impl Reference {
    pub(crate) fn from_ids(
        id: Option<Id>,
        agent_id: Option<String>,
    ) -> std::result::Result<Self, &'static str> {
        match (id, agent_id) {
            (Some(id), None) => Ok(Self::Id(id)),
            (None, Some(id)) => Ok(Self::AgentId(id)),
            _ => Err("Supply exactly one of id and agent_id."),
        }
    }

    /// The pair is (owner circuit, target). A circuit is its own scope.
    pub(crate) fn resolve(
        &self,
        project: &Project,
        kind: AgentIdKind,
        scope: Option<Id>,
    ) -> Result<(Id, Id)> {
        self.resolve_in(project, kind, scope, &Aliases::default())
    }

    pub(super) fn resolve_in(
        &self,
        project: &Project,
        kind: AgentIdKind,
        scope: Option<Id>,
        aliases: &Aliases,
    ) -> Result<(Id, Id)> {
        match self {
            Self::Alias(name) => aliases.lookup(project, name, kind, scope),
            Self::Id(id) => by_numeric(project, kind, scope, *id),
            Self::AgentId(text) => {
                let (owner, id) = by_agent_id(project, kind, text)?;
                if scope.is_some_and(|cid| cid != owner) {
                    return Err(Error::new(
                        "invalid_edit",
                        format!("{text} belongs to circuit {owner}."),
                    ));
                }
                Ok((owner, id))
            }
        }
    }
}

fn by_numeric(project: &Project, kind: AgentIdKind, scope: Option<Id>, id: Id) -> Result<(Id, Id)> {
    let mut owners = project
        .circuits
        .iter()
        .filter(|def| scope.is_none_or(|cid| cid == def.id))
        .filter(|def| match kind {
            AgentIdKind::Circuit => def.id == id,
            AgentIdKind::Component => def.circuit.component(id).is_some(),
            AgentIdKind::Wire => def.circuit.wires.iter().any(|w| w.id == id),
        });
    let owner = owners
        .next()
        .ok_or_else(|| Error::new("invalid_edit", format!("No such {kind:?} {id} in scope.")))?;
    if owners.next().is_some() {
        return Err(Error::new(
            "ambiguous_id",
            format!("Specify circuit for item {id}."),
        ));
    }
    Ok((owner.id, id))
}

pub(super) fn by_agent_id(project: &Project, kind: AgentIdKind, text: &str) -> Result<(Id, Id)> {
    let tag = kind
        .decode(text)
        .ok_or_else(|| Error::invalid(format!("Invalid {kind:?} agent_id: {text}.")))?;
    let mut found = None;
    let mut record = |owner, id| {
        if found.replace((owner, id)).is_some() {
            return Err(Error::new(
                "ambiguous_id",
                format!("Duplicate agent_id {text}."),
            ));
        }
        Ok(())
    };
    for def in &project.circuits {
        let circuit = &def.circuit;
        let ids = &circuit.agent_ids;
        match kind {
            AgentIdKind::Circuit => {
                if ids.circuit == Some(tag) {
                    record(def.id, def.id)?;
                }
            }
            AgentIdKind::Component => {
                for c in &circuit.components {
                    if ids.items.get(&c.id) == Some(&tag) {
                        record(def.id, c.id)?;
                    }
                }
            }
            AgentIdKind::Wire => {
                for w in &circuit.wires {
                    if ids.items.get(&w.id) == Some(&tag) {
                        record(def.id, w.id)?;
                    }
                }
            }
        }
    }
    found.ok_or_else(|| Error::new("invalid_edit", format!("Unknown agent_id {text}.")))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Scope {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    circuit: Option<Id>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    circuit_alias: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    owner_agent_id: Option<String>,
}

impl Scope {
    pub(super) fn resolve(&self, project: &Project, aliases: &Aliases) -> Result<Option<Id>> {
        if let Some(tag) = &self.owner_agent_id {
            if self.circuit.is_some() || self.circuit_alias.is_some() {
                return Err(Error::invalid(
                    "Supply only one of circuit, circuit_alias and owner_agent_id.",
                ));
            }
            return by_agent_id(project, AgentIdKind::Circuit, tag).map(|(_, id)| Some(id));
        }
        match (self.circuit, self.circuit_alias.as_deref()) {
            (None, Some(name)) => aliases.circuit(project, name).map(Some),
            (id, None) => Ok(id),
            _ => Err(Error::invalid(
                "Supply only one of circuit and circuit_alias.",
            )),
        }
    }

    pub(super) fn required(&self, project: &Project, aliases: &Aliases) -> Result<Id> {
        self.resolve(project, aliases)?
            .ok_or_else(|| Error::invalid("Supply circuit, circuit_alias or owner_agent_id."))
    }
}

struct Binding {
    kind: AgentIdKind,
    owner: Id,
    id: Id,
}

/// Owned by one preview. A retired binding stays reserved until the batch ends.
#[derive(Default)]
pub(super) struct Aliases {
    bindings: std::collections::HashMap<String, Binding>,
    resolutions: std::cell::RefCell<Vec<Resolution>>,
    pub(super) prefix: String,
}
type Resolution = (Id, Id, Role, String);

impl Aliases {
    pub(super) fn resolved(&self, owner: Id, id: Id, role: Role, path: &str) {
        let mut buffer = self.resolutions.borrow_mut();
        if buffer.len() <= super::journal::LIMIT {
            buffer.push((owner, id, role, format!("{}{path}", self.prefix)));
        }
    }
    pub(super) fn take_resolutions(&mut self) -> Vec<Resolution> {
        self.resolutions.take()
    }
    pub(super) fn identity_bindings(&self) -> impl Iterator<Item = (&str, Id, Id)> {
        self.bindings.iter().map(|(name, b)| {
            (
                name.as_str(),
                b.owner,
                if b.kind == AgentIdKind::Circuit {
                    0
                } else {
                    b.id
                },
            )
        })
    }

    pub(super) fn bindings(&self) -> std::collections::BTreeMap<&str, (Id, Id)> {
        self.bindings
            .iter()
            .map(|(k, v)| (k.as_str(), (v.owner, v.id)))
            .collect()
    }
    pub(super) fn bind(
        &mut self,
        name: Option<&str>,
        kind: AgentIdKind,
        owner: Id,
        id: Id,
    ) -> Result<()> {
        let Some(name) = name else { return Ok(()) };
        if !(1..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return Err(Error::new(
                "invalid_edit",
                "An alias needs 1 to 64 ASCII letters, digits, dots, underscores or hyphens.",
            ));
        }
        if self
            .bindings
            .insert(name.into(), Binding { kind, owner, id })
            .is_some()
        {
            return Err(Error::new(
                "invalid_edit",
                format!("Duplicate alias {name}."),
            ));
        }
        Ok(())
    }

    fn lookup(
        &self,
        project: &Project,
        name: &str,
        kind: AgentIdKind,
        scope: Option<Id>,
    ) -> Result<(Id, Id)> {
        let binding = self
            .bindings
            .get(name)
            .filter(|b| b.kind == kind && scope.is_none_or(|s| s == b.owner))
            .ok_or_else(|| {
                Error::new(
                    "invalid_edit",
                    format!("No {kind:?} alias {name} in scope."),
                )
            })?;
        by_numeric(project, kind, Some(binding.owner), binding.id)
    }

    pub(super) fn circuit(&self, project: &Project, name: &str) -> Result<Id> {
        self.lookup(project, name, AgentIdKind::Circuit, None)
            .map(|(_, id)| id)
    }
}
