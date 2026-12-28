//! A batch operates on one disposable clone. Existing core edit policies own all ID allocation and routing.
mod appearance;
mod axes;
pub(crate) mod connect;
mod data;
mod diff;
mod extract;
mod layout;
use super::{
    Session, edit,
    ids::BatchIds,
    instances::{Manifests, NewPlugin, PluginUpdate},
    reference::{self, Aliases, Reference, Scope},
};
use crate::paths::Root;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use slew_core::{AgentIdKind, Circuit, Component, Id, Kind, Point, Project};
use std::collections::{BTreeMap, BTreeSet, HashSet};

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
        position: Value,
        #[serde(default)]
        properties: Map<String, Value>,
    },
    WriteRom(data::Rom),
    EditPla(data::Pla),
    SetCircuitLabel(data::Label),
    AddPlugin(Box<NewPlugin>),
    UpdatePlugin(Box<PluginUpdate>),
    MoveComponent {
        #[serde(flatten)]
        scope: Scope,
        #[serde(flatten)]
        target: Reference,
        position: Value,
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
        from: Value,
        to: Value,
    },
    ConnectPorts {
        #[serde(flatten)]
        scope: Scope,
        from: connect::Endpoint,
        to: connect::Endpoint,
        #[serde(flatten)]
        options: connect::Options,
        #[serde(flatten)]
        guide: connect::GuideOptions,
    },
    ConnectNet {
        #[serde(flatten)]
        controls: Box<connect::Controls>,
        #[serde(flatten)]
        scope: Scope,
        endpoints: Vec<connect::Endpoint>,
        #[serde(flatten)]
        options: connect::Options,
        #[serde(flatten)]
        guide: connect::GuideOptions,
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
    LayoutCircuit(layout::Layout),
    RouteNets(connect::Batch),
    AutoPartition(extract::AutoPartition),
    ExtractSubcircuit(extract::Spec),
    SetAppearance(appearance::Layout),
    UpdateAppearance(appearance::Update),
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
fn field_error(path: &str, message: &str) -> Error {
    let mut e = invalid(message);
    e.details["field_path"] = path.into();
    e
}
pub(crate) fn indexed(mut error: Error, index: usize) -> Error {
    if error.details.get("phase").is_none() {
        error.details["phase"] = "decode".into();
    }
    error.details["attribution"] = "exact".into();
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
fn applying(mut error: Error, index: usize) -> Error {
    if error.details.get("phase").is_none() {
        error.details["phase"] = "apply".into();
    }
    indexed(error, index)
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
    checks: Vec<connect::Verification>,
    planning: bool,
    value: Value,
    // Final wire IDs and coordinates are only known after batch normalization.
    routed: BTreeMap<Id, Vec<Id>>,
}

impl ProjectOp {
    fn preserves_wires(&self) -> bool {
        matches!(
            self,
            Self::WriteRom(_) | Self::EditPla(_) | Self::SetCircuitLabel(_)
        ) || self.is_appearance()
            || matches!(self,Self::LayoutCircuit(l) if l.keeps_coordinates())
    }

    fn is_appearance(&self) -> bool {
        matches!(
            self,
            Self::SetAppearance(_) | Self::UpdateAppearance(_) | Self::ResetAppearance { .. }
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn apply(
        &self,
        planning: bool,
        project: &mut Project,
        manifests: &mut Manifests,
        root: Option<&Root>,
        ids: &mut BatchIds,
        aliases: &mut Aliases,
        previous: &mut [Change],
    ) -> Result<(Change, Option<extract::Reconnect>)> {
        use ProjectOp::*;

        let mut reconnect = None;
        let mut result = Change {
            checks: vec![],
            planning,
            value: serde_json::to_value(self).expect("JSON edit"),
            routed: BTreeMap::new(),
        };
        let change = &mut result.value;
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
                let at = Point::ZERO;
                let mut c =
                    new_component(project, cid, name, target, circuit_agent_id.as_deref(), at)?;
                apply_properties(&mut c, properties, change)?;
                let mut axes = axes::Axes::new(project, cid, aliases);
                let resolved = axes.point(position, Some(&c), "position")?;
                if properties.contains_key("position") && c.position != resolved {
                    return Err(invalid("Conflicting component positions in add_component."));
                }
                c.position = resolved;
                change["position"] = json!(super::point(resolved));
                axes.record(change);
                slew_file::validate_component(&c, project).map_err(invalid)?;
                super::geometry::placed(&c, change);
                let facing = c.facing;
                pin_edit = c.kind == Kind::Pin;
                let circuit = circuit(project, cid)?;
                let id = circuit.add_component(c);
                ids.add_item(circuit, AgentIdKind::Component, id, change);
                // Projection-only fields must not change seeded document IDs.
                change["facing_key"] = json!(facing);
                aliases.bind(alias.as_deref(), AgentIdKind::Component, cid, id)?;
            }
            WriteRom(op) => op.apply(project, aliases, root, change)?,
            EditPla(op) => op.apply(project, aliases, change)?,
            SetCircuitLabel(op) => op.apply(project, aliases, change)?,
            AddPlugin(add) => {
                let cid = add.scope.required(project, aliases)?;
                change["circuit"] = cid.into();
                let mut c = add.build(project, manifests, root)?;
                let mut axes = axes::Axes::new(project, cid, aliases);
                c.position = axes.point(&add.position, Some(&c), "position")?;
                change["position"] = json!(super::point(c.position));
                axes.record(change);
                slew_file::validate_component(&c, project).map_err(invalid)?;
                super::geometry::placed(&c, change);
                let facing = c.facing;
                let circuit = circuit(project, cid)?;
                let id = circuit.add_component(c);
                ids.add_item(circuit, AgentIdKind::Component, id, change);
                // Projection-only fields must not change seeded document IDs.
                change["facing_key"] = json!(facing);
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
                change["facing_key"] = json!(c.facing);
                slew_file::validate_component(&c, project).map_err(invalid)?;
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
                        let mut axes = axes::Axes::new(project, cid, aliases);
                        let at = axes.point(position, Some(old), "position")?;
                        axes.record(change);
                        change["position"] = json!(super::point(at));
                        let delta = at - old.position;
                        circuit(project, cid)?.move_selection(&BTreeSet::from([id]), delta);
                    }
                    UpdateComponent { properties, .. } => {
                        let mut c = old.clone();
                        apply_properties(&mut c, properties, change)?;
                        slew_file::validate_component(&c, project).map_err(invalid)?;
                        change["facing_key"] = json!(c.facing);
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
                let mut axes = axes::Axes::new(project, cid, aliases);
                let a = axes.point(from, None, "from")?;
                let b = axes.point(to, None, "to")?;
                axes.record(change);
                change["from"] = json!(super::point(a));
                change["to"] = json!(super::point(b));
                let circuit = circuit(project, cid)?;
                let id = circuit
                    .add_wire(a, b)
                    .ok_or_else(|| invalid("A wire requires distinct orthogonal endpoints."))?;
                ids.add_item(circuit, AgentIdKind::Wire, id, change);
                // The owner itself may be removed before final normalization.
                result.routed.insert(cid, vec![id]);
                change["wire_ids"] = json!([]);
                change["wire_agent_ids"] = json!([]);
            }
            ConnectPorts {
                scope,
                from,
                to,
                options,
                guide,
            } => {
                options
                    .apply(
                        project,
                        scope,
                        [from, to].into_iter(),
                        guide,
                        &Default::default(),
                        aliases,
                        ids,
                    )
                    .map_err(|mut e| {
                        if let Some(path) = e.details["field_path"].as_str() {
                            e.details["field_path"] = path
                                .replace("endpoints[0]", "from")
                                .replace("endpoints[1]", "to")
                                .into();
                        }
                        e
                    })?
                    .record(&mut result);
            }
            ConnectNet {
                controls,
                scope,
                endpoints,
                options,
                guide,
            } => {
                options
                    .apply(
                        project,
                        scope,
                        endpoints.iter(),
                        guide,
                        controls,
                        aliases,
                        ids,
                    )?
                    .record(&mut result);
            }
            LayoutCircuit(layout) => {
                layout.apply(project, aliases, change)?;
                pin_edit = true;
            }
            RouteNets(batch) => batch.apply(project, aliases, ids, &mut result)?,
            AutoPartition(spec) => spec.apply(project, aliases, ids, &mut result, previous)?,
            ExtractSubcircuit(spec) => {
                reconnect =
                    Some(spec.prepare(project, aliases, ids, &mut result, previous, None)?);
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
                let tag = ids.allocate(&*change);
                circuit(project, id)?.agent_ids.circuit = Some(tag);
                change["agent_id"] = AgentIdKind::Circuit.encode(tag).into();
            }
            SetAppearance(layout) => layout
                .target
                .apply(project, aliases, Some(layout), change)?,
            UpdateAppearance(update) => update.apply(project, aliases, change)?,
            ResetAppearance { target } => target.apply(project, aliases, None, change)?,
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
        if matches!(
            self,
            ConnectNet { .. } | ConnectPorts { .. } | ExtractSubcircuit(_)
        ) && result.value.get("fallback").is_none()
            && result.value.get("policy").is_none()
        {
            result.value["fallback"] = "error".into();
        }
        check_limits(project)?;
        Ok((result, reconnect))
    }
}

fn check_limits(project: &Project) -> Result<()> {
    let mut total = 0;
    for def in &project.circuits {
        let count = def.circuit.components.len() + def.circuit.wires.len();
        if count > slew_file::MAX_CIRCUIT_ITEMS {
            return Err(invalid("Circuit item limit exceeded."));
        }
        total += count;
    }
    if total > slew_file::MAX_ITEMS {
        return Err(invalid("Project item limit exceeded."));
    }
    Ok(())
}

fn remap(owner: Id, changes: &mut [Change], mapped: &BTreeMap<Id, BTreeSet<Id>>) {
    for change in changes {
        if let Some(wires) = change.routed.get_mut(&owner) {
            let survivors: BTreeSet<_> = wires
                .iter()
                .flat_map(|id| mapped.get(id).into_iter().flatten().copied())
                .collect();
            *wires = survivors.into_iter().collect();
            for check in &mut change.checks {
                check.wires = check
                    .wires
                    .iter()
                    .flat_map(|id| mapped.get(id).into_iter().flatten().copied())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
            }
        }
    }
}

struct Preview {
    projection: Value,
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
    options: &Options,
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
    let mut pending = None;
    for (index, op) in ops.iter().enumerate() {
        let (change, plan) = op
            .apply(
                options.planning && index + 1 == ops.len(),
                candidate,
                &mut manifests,
                root,
                &mut ids,
                &mut aliases,
                &mut changes,
            )
            .map_err(|e| applying(e, index))?;
        changes.push(change);
        if let Some(plan) = plan {
            pending = Some((index, plan));
        }
        // An immediately following symbol layout determines this new instance's
        // ports before the first parent route. Existing wires never follow a style edit.
        if !ops.get(index + 1).is_some_and(ProjectOp::is_appearance)
            && let Some((i, plan)) = pending.take()
        {
            plan.finish(candidate, &mut aliases, &mut ids, &mut changes[i], None)
                .and_then(|_| check_limits(candidate))
                .map_err(|e| applying(e, i))?;
        }
    }
    for def in &mut candidate.circuits {
        // Appearance-only refreshes can move a port onto or off a wire interior.
        // Even normalization would change that parent's segment coordinates and IDs.
        let unchanged = original.circuit(def.id).is_some_and(|old| {
            old.circuit == def.circuit
                || (old.circuit.wires == def.circuit.wires
                    && ops.iter().any(ProjectOp::preserves_wires)
                    && !ops
                        .iter()
                        .zip(&changes)
                        .any(|(op, c)| !op.preserves_wires() && c.value["circuit"] == def.id))
        });
        if !unchanged {
            remap(
                def.id,
                &mut changes,
                &ids.normalize_wires(def.id, &mut def.circuit),
            );
        }
        for (op, result) in ops.iter().zip(&mut changes) {
            let Some(segments) = result.routed.get(&def.id) else {
                continue;
            };
            let change = &mut result.value;
            if let ProjectOp::AddWire { .. } = op {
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
            } else {
                let wires = change["wires"].as_array_mut().expect("routed wires");
                for w in &def.circuit.wires {
                    if segments.binary_search(&w.id).is_ok() {
                        let mut item = super::wire_summary(w, &def.circuit.agent_ids);
                        if matches!(op, ProjectOp::ExtractSubcircuit(_)) {
                            item["circuit"] = def.id.into();
                        }
                        wires.push(item);
                    }
                }
            }
        }
    }
    // Cut proposals intentionally stop before routing. Other proposals
    // already have a complete candidate for validating prefix constraints.
    if !options.planning
        || !matches!(
            ops.last(),
            Some(ProjectOp::ExtractSubcircuit(_) | ProjectOp::AutoPartition(_))
        )
    {
        connect::verify(candidate, &mut changes)?;
    }
    if ops.iter().any(|op| {
        matches!(
            op,
            ProjectOp::ExtractSubcircuit(_) | ProjectOp::AutoPartition(_)
        )
    }) {
        // Expanded budgets include all segments created by final normalization.
        for def in &candidate.circuits {
            slew_sim::ProjectSimulator::check_hierarchy(candidate, def.id).map_err(invalid)?;
        }
    }
    let encoded = super::saveable(candidate, &session.path)?.len();
    // Extraction always creates a fresh child. Follow the resulting acyclic
    // chain to its final owner, omitting targets removed later in the batch.
    let moves = std::mem::take(&mut ids.moved);
    for (&source, &first) in &moves {
        let mut target = first;
        while let Some(&next) = moves.get(&target) {
            target = next;
        }
        if candidate
            .circuit(target.0)
            .and_then(|d| d.circuit.component(target.1))
            .is_some()
        {
            ids.moved.insert(source, target);
        }
    }
    let projection = diff::project(session, candidate, &aliases, &ids, options)?;
    Ok(Preview {
        projection,
        encoded,
        project: edited,
        changes: changes.into_iter().map(|c| c.value).collect(),
        allocated: ids.fresh,
    })
}
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    #[serde(skip)]
    planning: bool,
    #[serde(default)]
    dry_run: bool,
    expected_sha256: Option<String>,
    #[serde(default, deserialize_with = "crate::supplied")]
    expected_revision: Option<u64>,
    #[serde(default)]
    inspect: Vec<String>,
}

impl Session {
    pub fn plan(&self, id: &str, ops: &[ProjectOp], root: Option<&Root>) -> Result<Value> {
        self.check_editable(None)?;
        if !matches!(
            ops.last(),
            Some(
                ProjectOp::LayoutCircuit(_)
                    | ProjectOp::AutoPartition(_)
                    | ProjectOp::ExtractSubcircuit(_)
            )
        ) && !ops.last().is_some_and(ProjectOp::is_appearance)
        {
            return Err(applying(
                field_error(
                    "op",
                    "Plan a layout, extraction, partition or appearance operation.",
                ),
                ops.len().saturating_sub(1),
            ));
        }
        let mut planned = preview(
            self,
            id,
            ops,
            root,
            &Options {
                planning: true,
                ..Default::default()
            },
        )?;
        Ok(
            json!({"session_id":id,"base_revision":self.revision,"dirty":self.dirty,"proposal":planned.changes.pop()}),
        )
    }

    pub fn patch(
        &mut self,
        id: &str,
        options: Options,
        ops: &[ProjectOp],
        root: Option<&Root>,
    ) -> Result<Value> {
        let dry_run = options.dry_run;
        if let Some(expected) = options.expected_revision
            && expected != self.revision
        {
            let mut error = Error::new(
                "conflict",
                "Expected revision differs from the live session.",
            );
            error.details = json!({"expected_revision":expected,"actual_revision":self.revision});
            return Err(error);
        }
        if options.inspect.iter().any(|k| {
            !matches!(
                k.as_str(),
                "diff" | "final" | "check" | "netlist" | "metrics"
            )
        }) {
            return Err(Error::invalid("Unknown patch inspection."));
        }
        self.check_editable(options.expected_sha256.as_deref())?;
        let previewed = match preview(self, id, ops, root, &options) {
            Ok(result) => result,
            Err(mut failure) if !ops.is_empty() && failure.details.get("op_index").is_none() => {
                // Aggregate codec or topology limits can surface only after normalization.
                // Locate a failing prefix without reserializing after every successful edit.
                let (mut good, mut bad) = (0, ops.len());
                while bad - good > 1 {
                    let mid = good + (bad - good) / 2;
                    match preview(self, id, &ops[..mid], root, &Options::default()) {
                        Ok(_) => good = mid,
                        Err(_) => bad = mid,
                    }
                }
                failure.details["phase"] = "normalize".into();
                failure.details["op_index"] = (bad - 1).into();
                failure.details["attribution"] = "prefix_candidate".into();
                return Err(failure);
            }
            Err(e) => return Err(e),
        };
        let changed = previewed.project != self.project;
        let base_revision = self.revision;
        let revision = if changed || !previewed.allocated.is_empty() {
            self.next_revision()?
        } else {
            self.revision
        };
        let dirty = self.dirty || changed;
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
            self.revision = revision;
            self.dirty = dirty;
        }
        let mut reply = previewed.projection;
        reply["session_id"] = id.into();
        reply["source_sha256"] = json!(self.sha256);
        reply["dry_run"] = dry_run.into();
        reply["changed"] = changed.into();
        reply["base_revision"] = base_revision.into();
        reply["revision"] = revision.into();
        reply["dirty"] = dirty.into();
        reply["changes"] = previewed.changes.into();
        Ok(reply)
    }
}
