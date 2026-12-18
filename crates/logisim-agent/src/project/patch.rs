//! A batch operates on one disposable clone. Existing core edit policies own all ID allocation and routing.
mod appearance;
mod connect;
use super::{
    Session, edit,
    ids::BatchIds,
    instances::{Manifests, NewPlugin, PluginUpdate},
    reference::{self, Aliases, Reference, Scope},
};
use crate::paths::Root;
use crate::{Error, Result};
use logisim_core::{AgentIdKind, Circuit, Component, Id, Kind, Point, Project};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashSet};

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectOp {
    AddComponent {
        #[serde(
            default,
            deserialize_with = "crate::supplied",
            skip_serializing_if = "Option::is_none"
        )]
        alias: Option<String>,
        #[serde(flatten)]
        scope: Scope,
        kind: String,
        #[serde(
            default,
            deserialize_with = "crate::supplied",
            skip_serializing_if = "Option::is_none"
        )]
        circuit_id: Option<Id>,
        #[serde(
            default,
            deserialize_with = "crate::supplied",
            skip_serializing_if = "Option::is_none"
        )]
        circuit_agent_id: Option<String>,
        #[serde(
            default,
            deserialize_with = "crate::supplied",
            skip_serializing_if = "Option::is_none"
        )]
        circuit_target_alias: Option<String>,
        position: [i32; 2],
        #[serde(default)]
        properties: Map<String, Value>,
    },
    AddPlugin(Box<NewPlugin>),
    UpdatePlugin(Box<PluginUpdate>),
    MoveComponent {
        #[serde(flatten)]
        scope: Scope,
        #[serde(flatten)]
        target: Reference,
        position: [i32; 2],
    },
    UpdateComponent {
        #[serde(flatten)]
        scope: Scope,
        #[serde(flatten)]
        target: Reference,
        properties: Map<String, Value>,
    },
    RemoveComponent {
        #[serde(flatten)]
        scope: Scope,
        #[serde(flatten)]
        target: Reference,
    },
    AddWire {
        #[serde(flatten)]
        scope: Scope,
        from: [i32; 2],
        to: [i32; 2],
    },
    ConnectPorts {
        #[serde(flatten)]
        scope: Scope,
        from: connect::Endpoint,
        to: connect::Endpoint,
        #[serde(flatten)]
        options: connect::Options,
    },
    ConnectNet {
        #[serde(flatten)]
        scope: Scope,
        endpoints: Vec<connect::Endpoint>,
        #[serde(flatten)]
        options: connect::Options,
    },
    RemoveWire {
        #[serde(flatten)]
        scope: Scope,
        #[serde(flatten)]
        target: Reference,
    },
    AddCircuit {
        #[serde(
            default,
            deserialize_with = "crate::supplied",
            skip_serializing_if = "Option::is_none"
        )]
        alias: Option<String>,
        name: String,
    },
    RenameCircuit {
        #[serde(skip_serializing_if = "Option::is_none")]
        circuit: Option<Id>,
        #[serde(flatten)]
        target: Reference,
        name: String,
    },
    RemoveCircuit {
        #[serde(skip_serializing_if = "Option::is_none")]
        circuit: Option<Id>,
        #[serde(flatten)]
        target: Reference,
    },
    SetAppearance(appearance::Layout),
    ResetAppearance {
        #[serde(flatten)]
        target: appearance::Target,
    },
    SetMainCircuit {
        #[serde(skip_serializing_if = "Option::is_none")]
        circuit: Option<Id>,
        #[serde(flatten)]
        target: Reference,
    },
}

fn invalid(message: impl ToString) -> Error {
    Error::new("invalid_edit", message)
}
pub(crate) fn indexed(mut error: Error, index: usize) -> Error {
    error.details["op_index"] = index.into();
    error
}
pub(super) fn point([x, y]: [i32; 2]) -> Result<Point> {
    use super::schema::COORD_LIMIT;
    if [x, y]
        .into_iter()
        .any(|n| !(-COORD_LIMIT..=COORD_LIMIT).contains(&n))
    {
        return Err(invalid("Coordinate outside the supported circuit bounds."));
    }
    Ok(Point::new(x, y))
}
fn new_component(
    project: &Project,
    owner: Id,
    name: &str,
    target: Option<Id>,
    persistent_target: Option<&str>,
    at: Point,
) -> Result<Component> {
    let entry = super::catalog::placement(name)?;
    if entry.requires_circuit_id() {
        let target = match (target, persistent_target) {
            (Some(id), None) => id,
            (None, Some(text)) => reference::by_agent_id(project, AgentIdKind::Circuit, text)?.1,
            _ => {
                return Err(Error::invalid(
                    "A subcircuit instance requires exactly one of circuit_id, circuit_agent_id and circuit_target_alias.",
                ));
            }
        };
        if !project.can_instantiate(owner, target) {
            return Err(invalid(format!(
                "Cannot instantiate circuit {target} in {owner}: missing circuit or recursive reference."
            )));
        }
        return Ok(project
            .instance(target, at)
            .expect("validated target circuit"));
    }
    if target.is_some() || persistent_target.is_some() {
        return Err(invalid(
            "Only a subcircuit instance accepts circuit_id, circuit_agent_id or circuit_target_alias.",
        ));
    }
    Ok(Component::new(entry.kind, at))
}
fn circuit(project: &mut Project, id: Id) -> Result<&mut Circuit> {
    project
        .circuit_mut(id)
        .map(|d| &mut d.circuit)
        .ok_or_else(|| invalid(format!("Unknown circuit {id}.")))
}
fn apply_properties(
    c: &mut Component,
    properties: &Map<String, Value>,
    change: &mut Value,
) -> Result<()> {
    let old_dimensions = c.pla.dimensions();
    edit::apply(c, properties)?;
    if c.kind == Kind::PlaRom && c.pla.dimensions() != old_dimensions {
        super::pla::describe(&c.pla, &mut change["properties"]);
    }
    Ok(())
}

struct Change {
    value: Value,
    // Final wire IDs and coordinates are only known after batch normalization.
    routed: Vec<Id>,
}

impl ProjectOp {
    fn is_appearance(&self) -> bool {
        matches!(self, Self::SetAppearance(_) | Self::ResetAppearance { .. })
    }

    fn apply(
        &self,
        project: &mut Project,
        manifests: &mut Manifests,
        root: Option<&Root>,
        ids: &mut BatchIds,
        aliases: &mut Aliases,
    ) -> Result<Change> {
        use ProjectOp::*;
        let mut routed = Vec::new();
        let mut change = serde_json::to_value(self).expect("JSON edit");
        let mut pin_edit = false;
        match self {
            AddComponent {
                scope,
                alias,
                circuit_target_alias,
                kind: name,
                circuit_id,
                circuit_agent_id,
                position,
                properties,
            } => {
                let cid = scope.required(project, aliases)?;
                change["circuit"] = cid.into();
                let target = if let Some(name) = circuit_target_alias {
                    if circuit_id.is_some() || circuit_agent_id.is_some() {
                        return Err(Error::invalid("Supply only one subcircuit target."));
                    }
                    let id = aliases.circuit(project, name)?;
                    change["circuit_id"] = id.into();
                    Some(id)
                } else {
                    *circuit_id
                };
                let at = point(*position)?;
                let mut c =
                    new_component(project, cid, name, target, circuit_agent_id.as_deref(), at)?;
                apply_properties(&mut c, properties, &mut change)?;
                if c.position != at {
                    return Err(invalid("Conflicting component positions in add_component."));
                }
                logisim_file::validate_component(&c, project).map_err(invalid)?;
                pin_edit = c.kind == Kind::Pin;
                let circuit = circuit(project, cid)?;
                let id = circuit.add_component(c);
                ids.add_item(circuit, AgentIdKind::Component, id, &mut change);
                aliases.bind(alias.as_deref(), AgentIdKind::Component, cid, id)?;
            }
            AddPlugin(add) => {
                let cid = add.scope.required(project, aliases)?;
                change["circuit"] = cid.into();
                let c = add.build(project, manifests, root)?;
                logisim_file::validate_component(&c, project).map_err(invalid)?;
                let circuit = circuit(project, cid)?;
                let id = circuit.add_component(c);
                ids.add_item(circuit, AgentIdKind::Component, id, &mut change);
                aliases.bind(add.alias.as_deref(), AgentIdKind::Component, cid, id)?;
            }
            UpdatePlugin(update) => {
                let (cid, id) = update.target.resolve_in(
                    project,
                    AgentIdKind::Component,
                    update.scope.resolve(project, aliases)?,
                    aliases,
                )?;
                change["id"] = id.into();
                let old = project
                    .circuit(cid)
                    .expect("resolved circuit")
                    .circuit
                    .component(id)
                    .expect("resolved component");
                let c = update.build(old, project, manifests)?;
                logisim_file::validate_component(&c, project).map_err(invalid)?;
                circuit(project, cid)?.replace_component(c);
                change["circuit"] = cid.into();
            }
            MoveComponent { scope, target, .. }
            | UpdateComponent { scope, target, .. }
            | RemoveComponent { scope, target } => {
                let (cid, id) = target.resolve_in(
                    project,
                    AgentIdKind::Component,
                    scope.resolve(project, aliases)?,
                    aliases,
                )?;
                change["id"] = id.into();
                change["circuit"] = cid.into();
                let old = project
                    .circuit(cid)
                    .and_then(|d| d.circuit.component(id))
                    .expect("resolved component");
                pin_edit = old.kind == Kind::Pin;
                match self {
                    MoveComponent { position, .. } => {
                        let delta = point(*position)? - old.position;
                        circuit(project, cid)?.move_selection(&BTreeSet::from([id]), delta);
                    }
                    UpdateComponent { properties, .. } => {
                        let mut c = old.clone();
                        apply_properties(&mut c, properties, &mut change)?;
                        logisim_file::validate_component(&c, project).map_err(invalid)?;
                        let delta = c.position - old.position;
                        let circuit = circuit(project, cid)?;
                        if delta != Point::ZERO {
                            circuit.move_selection(&BTreeSet::from([id]), delta);
                        }
                        circuit.replace_component(c);
                    }
                    RemoveComponent { .. } => circuit(project, cid)?.remove(&BTreeSet::from([id])),
                    _ => unreachable!(),
                }
            }
            AddWire { scope, from, to } => {
                let cid = scope.required(project, aliases)?;
                change["circuit"] = cid.into();
                let circuit = circuit(project, cid)?;
                let id = circuit
                    .add_wire(point(*from)?, point(*to)?)
                    .ok_or_else(|| invalid("A wire requires distinct orthogonal endpoints."))?;
                ids.add_item(circuit, AgentIdKind::Wire, id, &mut change);
                // The owner itself may be removed before final normalization.
                change["wire_ids"] = json!([]);
                change["wire_agent_ids"] = json!([]);
            }
            ConnectPorts {
                scope,
                from,
                to,
                options,
            } => {
                routed = options.apply(
                    project,
                    scope,
                    [from, to].into_iter(),
                    aliases,
                    ids,
                    &mut change,
                )?;
            }
            ConnectNet {
                scope,
                endpoints,
                options,
            } => {
                routed =
                    options.apply(project, scope, endpoints.iter(), aliases, ids, &mut change)?;
            }
            RemoveWire { scope, target } => {
                let (cid, id) = target.resolve_in(
                    project,
                    AgentIdKind::Wire,
                    scope.resolve(project, aliases)?,
                    aliases,
                )?;
                change["id"] = id.into();
                change["circuit"] = cid.into();
                circuit(project, cid)?.remove(&BTreeSet::from([id]));
            }
            AddCircuit { name, alias } => {
                let id = project.add(name.clone()).map_err(invalid)?;
                change["id"] = id.into();
                aliases.bind(alias.as_deref(), AgentIdKind::Circuit, id, id)?;
                let tag = ids.allocate(&change);
                circuit(project, id)?.agent_ids.circuit = Some(tag);
                change["agent_id"] = AgentIdKind::Circuit.encode(tag).into();
            }
            SetAppearance(layout) => {
                layout
                    .target
                    .apply(project, aliases, Some(layout), &mut change)?
            }
            ResetAppearance { target } => target.apply(project, aliases, None, &mut change)?,
            RenameCircuit {
                target, circuit, ..
            }
            | RemoveCircuit { target, circuit }
            | SetMainCircuit { target, circuit } => {
                let (_, id) =
                    target.resolve_in(project, AgentIdKind::Circuit, *circuit, aliases)?;
                change["id"] = id.into();
                match self {
                    RenameCircuit { name, .. } => {
                        project.rename(id, name.clone()).map_err(invalid)?
                    }
                    RemoveCircuit { .. } => project.remove(id).map_err(invalid)?,
                    SetMainCircuit { .. } => project.main = id,
                    _ => unreachable!(),
                }
            }
        }
        if pin_edit {
            project.refresh_interfaces(true);
        }
        let mut total = 0;
        for def in &project.circuits {
            let count = def.circuit.components.len() + def.circuit.wires.len();
            if count > logisim_file::MAX_CIRCUIT_ITEMS {
                return Err(invalid("Circuit item limit exceeded."));
            }
            total += count;
        }
        if total > logisim_file::MAX_ITEMS {
            return Err(invalid("Project item limit exceeded."));
        }
        Ok(Change {
            value: change,
            routed,
        })
    }
}

struct Preview {
    encoded: usize,
    project: std::sync::Arc<Project>,
    changes: Vec<Value>,
    allocated: HashSet<u128>,
}

/// Normalize after the complete edit, as in the desktop editor. For a wire split at
/// terminals, return every surviving segment; for a merge, return the retained ID.
fn preview(
    session: &Session,
    session_id: &str,
    ops: &[ProjectOp],
    root: Option<&Root>,
) -> Result<Preview> {
    let original = &session.project;
    let mut edited = original.clone();
    let candidate = std::sync::Arc::make_mut(&mut edited);
    let mut manifests = Manifests::new(&session.path, session.wasm_cache.as_deref());
    let mut changes = Vec::with_capacity(ops.len());
    let mut ids = BatchIds::new(
        session.id_seed.as_deref().unwrap_or(session_id),
        &session.issued,
    );
    let mut aliases = Aliases::default();
    for (index, op) in ops.iter().enumerate() {
        changes.push(
            op.apply(candidate, &mut manifests, root, &mut ids, &mut aliases)
                .map_err(|e| indexed(e, index))?,
        );
    }
    for def in &mut candidate.circuits {
        // Appearance-only refreshes can move a port onto or off a wire interior.
        // Even normalization would change that parent's segment coordinates and IDs.
        let unchanged = original.circuit(def.id).is_some_and(|old| {
            old.circuit == def.circuit
                || (old.circuit.wires == def.circuit.wires
                    && ops.iter().any(ProjectOp::is_appearance)
                    && !ops
                        .iter()
                        .zip(&changes)
                        .any(|(op, c)| !op.is_appearance() && c.value["circuit"] == def.id))
        });
        let mapped = if unchanged {
            Default::default()
        } else {
            ids.normalize_wires(def.id, &mut def.circuit)
        };
        for (
            op,
            Change {
                value: change,
                routed,
            },
        ) in ops.iter().zip(&mut changes)
        {
            if !routed.is_empty() && change["circuit"] == def.id {
                let survivors: BTreeSet<_> = routed
                    .iter()
                    .flat_map(|id| mapped.get(id).into_iter().flatten().copied())
                    .collect();
                change["wires"] = def
                    .circuit
                    .wires
                    .iter()
                    .filter(|w| survivors.contains(&w.id))
                    .map(|w| super::wire_summary(w, &def.circuit.agent_ids))
                    .collect();
            }
            if let ProjectOp::AddWire { .. } = op
                && change["circuit"] == def.id
            {
                let id = change["id"].as_u64().expect("added wire ID");
                let segments = if let Some(survivors) = mapped.get(&id) {
                    survivors.iter().copied().collect::<Vec<_>>()
                } else if unchanged && def.circuit.agent_ids.items.contains_key(&id) {
                    vec![id]
                } else {
                    Vec::new()
                };
                let tags: Vec<_> = segments
                    .iter()
                    .map(|id| AgentIdKind::Wire.encode(def.circuit.agent_ids.items[id]))
                    .collect();
                if let (Some(id), Some(tag)) = (segments.first(), tags.first()) {
                    change["id"] = (*id).into();
                    change["agent_id"] = tag.as_str().into();
                }
                change["wire_ids"] = json!(segments);
                change["wire_agent_ids"] = json!(tags);
            }
        }
    }
    let encoded = super::saveable(candidate, &session.path)?.len();
    Ok(Preview {
        encoded,
        project: edited,
        changes: changes.into_iter().map(|c| c.value).collect(),
        allocated: ids.fresh,
    })
}
impl Session {
    pub fn patch(
        &mut self,
        id: &str,
        expected: Option<&str>,
        dry_run: bool,
        ops: &[ProjectOp],
        root: Option<&Root>,
    ) -> Result<Value> {
        self.check_editable(expected)?;
        let previewed = match preview(self, id, ops, root) {
            Ok(result) => result,
            Err(mut failure) if !ops.is_empty() && failure.details.get("op_index").is_none() => {
                // Aggregate codec or topology limits can surface only after normalization.
                // Locate a failing prefix without reserializing after every successful edit.
                let (mut good, mut bad) = (0, ops.len());
                while bad - good > 1 {
                    let mid = good + (bad - good) / 2;
                    match preview(self, id, &ops[..mid], root) {
                        Ok(_) => good = mid,
                        Err(e) => {
                            bad = mid;
                            failure = e;
                        }
                    }
                }
                return Err(indexed(failure, bad - 1));
            }
            Err(e) => return Err(e),
        };
        let changed = previewed.project != self.project;
        if !dry_run {
            if changed {
                self.source = super::cache::source_lease(
                    &self.source.governor,
                    &previewed.project,
                    previewed.encoded,
                )?;
                self.project = previewed.project;
                self.checkpoints.clear();
                self.simulation = None;
            }
            self.issued.commit(previewed.allocated);
        }
        Ok(
            json!({"session_id":id,"source_sha256":self.sha256,"dry_run":dry_run,"changed":changed,"changes":previewed.changes}),
        )
    }
}
