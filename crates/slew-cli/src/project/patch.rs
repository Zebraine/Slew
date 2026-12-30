//! A batch operates on one disposable clone. Existing core edit policies own all ID allocation and routing.
mod appearance;
mod axes;
pub(crate) mod connect;
mod data;
mod diff;
mod diff_fields;
mod extract;
mod geometry;
mod layout;
mod synthesis;
use super::{
    Session, edit,
    ids::BatchIds,
    instances::{Manifests, NewPlugin, PluginUpdate},
    journal::{self, Role},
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
    SetCircuitVisibility {
        #[serde(flatten)]
        scope: Scope,
        visibility: slew_core::CircuitVisibility,
    },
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
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        contacts: Vec<geometry::Contact>,
    },
    AddRawWire {
        #[serde(flatten)]
        scope: Scope,
        from: Value,
        to: Value,
    },
    AddPolyline {
        #[serde(flatten)]
        scope: Scope,
        points: Vec<Value>,
        #[serde(default)]
        corner: slew_core::routing::RouteCorner,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        contacts: Vec<geometry::Contact>,
    },
    AddRawPolyline {
        #[serde(flatten)]
        scope: Scope,
        points: Vec<Value>,
        #[serde(default)]
        corner: slew_core::routing::RouteCorner,
    },
    ConnectPorts {
        #[serde(flatten)]
        controls: Box<connect::Controls>,
        #[serde(flatten)]
        scope: Scope,
        from: connect::Endpoint,
        to: connect::Endpoint,
        #[serde(flatten)]
        options: connect::Options,
        #[serde(flatten)]
        avoidance: crate::policy::RouteOptions,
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
        avoidance: crate::policy::RouteOptions,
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
    SynthesizeCircuit(synthesis::Spec),
    ConnectNets(connect::Batch),
    RouteNets(connect::Batch),
    DisconnectNet(connect::Disconnect),
    RerouteNets(connect::Reroute),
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
pub(crate) fn missing_session() -> Error {
    journal::request(crate::unknown_session(), "precondition", "session")
}
pub(crate) fn decode_request(e: Error) -> Error {
    journal::request(e, "decode", "arguments")
}
pub(crate) fn indexed(mut error: Error, index: usize) -> Error {
    if error.details.get("phase").is_none() {
        error.details["phase"] = "decode".into();
    }
    if error.details.get("attribution").is_some() {
        return error;
    }
    error.details["attribution"] = "exact".into();
    error.details["op_indices"] = json!([index]);
    error = journal::request(error, "decode", "op");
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
    if error.details["phase"] == "route" && error.details["attempts"].is_null() {
        connect::evidence(&mut error.details, &Default::default());
    }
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

type FontCache = std::sync::Arc<std::sync::OnceLock<slew_render::text::Fonts>>;

#[derive(Default, Clone)]
struct Change {
    fonts: FontCache,
    groups: Vec<Change>,
    resolved: Option<Value>,
    checks: Vec<connect::Verification>,
    planning: bool,
    value: Value,
    preserves_wires: bool,
    // Reconciling a custom symbol can bring a new Pin onto a wire interior.
    fixed_parents: BTreeSet<Id>,
    // Final wire IDs and coordinates are only known after batch normalization.
    routed: BTreeMap<Id, Vec<Id>>,
}

impl ProjectOp {
    fn cut_approval(&self) -> Option<&extract::Approval> {
        match self {
            Self::ExtractSubcircuit(s) => s.approval.as_ref(),
            Self::AutoPartition(s) => s.approval(),
            _ => None,
        }
    }

    fn is_cut(&self) -> bool {
        matches!(self, Self::ExtractSubcircuit(_) | Self::AutoPartition(_))
    }

    fn is_selective(&self) -> bool {
        matches!(self, Self::DisconnectNet(_) | Self::RerouteNets(_))
    }

    fn preserves_wires(&self) -> bool {
        matches!(
            self,
            Self::WriteRom(_)
                | Self::EditPla(_)
                | Self::SetCircuitLabel(_)
                | Self::SetCircuitVisibility { .. }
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
        fonts: &FontCache,
        project: &mut Project,
        manifests: &mut Manifests,
        root: Option<&Root>,
        ids: &mut BatchIds,
        aliases: &mut Aliases,
        previous: &mut [Change],
        remaining: &mut usize,
    ) -> Result<Change> {
        use ProjectOp::*;

        let mut result = Change {
            fonts: fonts.clone(),
            groups: vec![],
            resolved: None,
            checks: vec![],
            planning,
            value: serde_json::to_value(self).expect("JSON edit"),
            preserves_wires: self.preserves_wires(),
            fixed_parents: BTreeSet::new(),
            routed: BTreeMap::new(),
        };
        let change = &mut result.value;
        let mut pin_edit = false;
        let mut branches = Vec::new();
        let mut branch = |owner, part, wire| {
            if branches.len() <= journal::LIMIT {
                branches.push((owner, part, wire));
            }
        };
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
                if let Kind::Subcircuit(child) = c.kind {
                    ids.journal.record(
                        child,
                        0,
                        Role::Read,
                        if circuit_agent_id.is_some() {
                            "circuit_agent_id"
                        } else if circuit_target_alias.is_some() {
                            "circuit_target_alias"
                        } else {
                            "circuit_id"
                        },
                        false,
                    );
                }
                apply_properties(&mut c, properties, change)?;
                let mut axes = axes::Axes::new(project, cid, aliases);
                let resolved = axes.point(position, Some(&c), "position")?;
                if properties.contains_key("position") && c.position != resolved {
                    return Err(invalid("Conflicting component positions in add_component."));
                }
                c.position = resolved;
                change["position"] = json!(super::point(resolved));
                axes.record(change);
                edit::validate_component(&c, project)?;
                result.preserves_wires = c.kind.is_annotation();
                super::geometry::placed(&c, change);
                let facing = c.facing;
                pin_edit = c.kind == Kind::Pin;
                let circuit = circuit(project, cid)?;
                let id = circuit.add_component(c);
                ids.add_item(cid, circuit, AgentIdKind::Component, id, change, "id");
                // Projection-only fields must not change seeded document IDs.
                change["facing"] = json!(facing);
                aliases.bind(alias.as_deref(), AgentIdKind::Component, cid, id)?;
            }
            WriteRom(op) => op.apply(project, aliases, root, change, &mut manifests.reads)?,
            EditPla(op) => op.apply(project, aliases, change)?,
            SetCircuitLabel(op) => op.apply(project, aliases, change)?,
            SetCircuitVisibility { scope, visibility } => {
                let owner = scope.required(project, aliases)?;
                let def = project
                    .circuit_mut(owner)
                    .ok_or_else(|| invalid(format!("Unknown circuit {owner}.")))?;
                def.visibility = *visibility;
                change["circuit"] = owner.into();
            }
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
                ids.add_item(cid, circuit, AgentIdKind::Component, id, change, "id");
                // Projection-only fields must not change seeded document IDs.
                change["facing"] = json!(facing);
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
                if old.ports() != c.ports() {
                    ids.journal.record(cid, id, Role::Write, "ports", true);
                }
                change["facing"] = json!(c.facing);
                slew_file::validate_component(&c, project).map_err(invalid)?;
                circuit(project, cid)?.replace_component_with(c, |w| branch(cid, id, w));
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
                result.preserves_wires = old.kind.is_annotation();
                match self {
                    MoveComponent { position, .. } => {
                        let mut axes = axes::Axes::new(project, cid, aliases);
                        let at = axes.point(position, Some(old), "position")?;
                        // Interactive moves clamp annotations. A patch must reach its requested anchor.
                        edit::validate_annotation_at(old, at)?;
                        axes.record(change);
                        change["position"] = json!(super::point(at));
                        let delta = at - old.position;
                        if delta != Point::ZERO {
                            ids.journal.record(cid, id, Role::Write, "position", true);
                        }
                        circuit(project, cid)?.move_selection_with(
                            &BTreeSet::from([id]),
                            delta,
                            |w| branch(cid, id, w),
                        );
                    }
                    UpdateComponent { properties, .. } => {
                        let mut c = old.clone();
                        apply_properties(&mut c, properties, change)?;
                        edit::validate_component(&c, project)?;
                        change["facing"] = json!(c.facing);
                        let delta = c.position - old.position;
                        if old.ports() != c.ports() {
                            ids.journal.record(cid, id, Role::Write, "properties", true);
                        }
                        if c.kind == Kind::Tunnel && c.label != old.label {
                            ids.journal
                                .record(cid, id, Role::Write, "properties.label", true);
                        }
                        let circuit = circuit(project, cid)?;
                        if delta != Point::ZERO {
                            circuit.move_selection_with(&BTreeSet::from([id]), delta, |w| {
                                branch(cid, id, w)
                            });
                        }
                        circuit.replace_component_with(c, |w| branch(cid, id, w));
                    }
                    RemoveComponent { .. } => circuit(project, cid)?.remove(&BTreeSet::from([id])),
                    _ => unreachable!(),
                }
            }
            AddWire { scope, .. }
            | AddRawWire { scope, .. }
            | AddPolyline { scope, .. }
            | AddRawPolyline { scope, .. } => {
                let owner = scope.required(project, aliases)?;
                geometry::apply(self, project, owner, aliases, ids, &mut result)?;
            }
            ConnectPorts {
                controls,
                scope,
                from,
                to,
                options,
                avoidance,
                guide,
            } => {
                options
                    .apply(
                        project,
                        scope,
                        [from, to].into_iter(),
                        guide,
                        controls,
                        avoidance,
                        true,
                        aliases,
                        ids,
                        &mut result,
                    )
                    .map_err(|mut e| {
                        if let Some(path) = e.details["field_path"].as_str() {
                            e.details["field_path"] = path
                                .replace("endpoints[0]", "from")
                                .replace("endpoints[1]", "to")
                                .into();
                        }
                        e
                    })?;
            }
            ConnectNet {
                controls,
                scope,
                endpoints,
                options,
                avoidance,
                guide,
            } => {
                options.apply(
                    project,
                    scope,
                    endpoints.iter(),
                    guide,
                    controls,
                    avoidance,
                    false,
                    aliases,
                    ids,
                    &mut result,
                )?;
            }
            LayoutCircuit(layout) => {
                layout.apply(project, aliases, change, ids, previous, fonts)?;
                pin_edit = true;
            }
            SynthesizeCircuit(spec) => spec.apply(project, aliases, ids, &mut result)?,
            ConnectNets(batch) | RouteNets(batch) => {
                batch.apply(project, aliases, ids, &mut result)?
            }
            DisconnectNet(op) => op.apply(project, aliases, ids, &mut result, previous)?,
            RerouteNets(op) => {
                pin_edit = op.apply(project, aliases, ids, &mut result, previous)?;
            }
            AutoPartition(spec) => {
                spec.apply(project, aliases, ids, &mut result, previous, remaining)?
            }
            ExtractSubcircuit(spec) => {
                spec.apply(project, aliases, ids, &mut result, previous, remaining)?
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
                let tag = ids.creation(change);
                circuit(project, id)?.agent_ids.circuit = Some(tag);
                ids.journal
                    .register(AgentIdKind::Circuit, id, id, tag, Some("id"));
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
            let effects = (!matches!(self, LayoutCircuit(_))).then(|| {
                appearance::Effects::capture(project, result.value["circuit"].as_u64().unwrap())
            });
            project.refresh_interfaces_with(!matches!(self, LayoutCircuit(_)), branch);
            if let Some(effects) = effects {
                effects.report(project, &mut result.value);
            }
        }
        if !branches.is_empty() {
            record_branches(project, ids, previous, branches)?;
        }
        let value = &result.value;
        let owner = value["circuit"].as_u64().unwrap_or(0);
        let id = value["id"].as_u64().unwrap_or(0);
        if pin_edit || self.is_appearance() {
            appearance::Effects::record(&mut ids.journal, owner, value);
        }
        let selector = if value.get("alias").is_some() {
            "alias"
        } else if value.get("agent_id").is_some() {
            "agent_id"
        } else {
            "id"
        };
        if owner != 0 {
            let path = if value.get("circuit_alias").is_some() {
                "circuit_alias"
            } else if value.get("owner_agent_id").is_some() {
                "owner_agent_id"
            } else if self.is_selective() && value.get("circuit_agent_id").is_some() {
                "circuit_agent_id"
            } else {
                "circuit"
            };
            ids.journal.record(owner, 0, Role::Write, path, false);
        }
        match self {
            RemoveCircuit { .. } => ids.journal.remove_owner(id),
            RemoveComponent { .. } | RemoveWire { .. } => {
                ids.journal.retire(owner, id, None, selector)
            }
            MoveComponent { .. } | UpdateComponent { .. } | UpdatePlugin(_) => {
                ids.journal.record(owner, id, Role::Write, selector, false);
                ids.sync_wires(owner, &project.circuit(owner).unwrap().circuit);
            }
            WriteRom(_) | EditPla(_) => ids.journal.record(owner, id, Role::Write, "target", false),
            RenameCircuit { .. } | SetMainCircuit { .. } => {
                ids.journal.record(id, 0, Role::Write, selector, false);
                if matches!(self, RenameCircuit { .. }) {
                    ids.journal.record(id, 0, Role::Write, "name", false);
                }
            }
            SetCircuitVisibility { .. } => {
                ids.journal
                    .record(owner, 0, Role::Write, "visibility", false)
            }
            SetCircuitLabel(_) => ids.journal.record(owner, 0, Role::Write, "label", false),
            SetAppearance(_) | UpdateAppearance(_) | ResetAppearance { .. } => {
                ids.journal
                    .record(owner, 0, Role::Write, "appearance", false)
            }
            LayoutCircuit(_) => {
                for (i, p) in value["placements"].as_array().unwrap().iter().enumerate() {
                    let changed = p["position"] != p["previous_position"] || p["rotated"] == true;
                    ids.journal.record(
                        owner,
                        p["id"].as_u64().unwrap(),
                        if changed { Role::Write } else { Role::Read },
                        &format!("placements[{i}]"),
                        changed,
                    );
                }
                ids.sync_wires(owner, &project.circuit(owner).unwrap().circuit);
            }
            _ => {}
        }
        if pin_edit
            || self.is_appearance()
            || matches!(
                self,
                SetCircuitLabel(_)
                    | AddComponent {
                        circuit_id: Some(_),
                        ..
                    }
                    | AddComponent {
                        circuit_agent_id: Some(_),
                        ..
                    }
                    | AddComponent {
                        circuit_target_alias: Some(_),
                        ..
                    }
                    | ExtractSubcircuit(_)
                    | SynthesizeCircuit(_)
                    | AutoPartition(_)
                    | RenameCircuit { .. }
            )
        {
            let custom_pin_edit = pin_edit
                && project
                    .circuit(owner)
                    .is_some_and(|d| d.circuit.appearance.is_some());
            for cid in ids.journal.changed_interfaces(project) {
                if custom_pin_edit || matches!(self, SynthesizeCircuit(_)) {
                    result.fixed_parents.insert(cid);
                }
                ids.sync_wires(cid, &project.circuit(cid).unwrap().circuit);
            }
        }
        ids.journal.resolutions(aliases);
        ids.journal.admit()?;
        check_limits(project)?;
        Ok(result)
    }
}

/// Rerouting can cut a wire before the next whole-sheet normalization.
/// Follow each generated leg back through any earlier cuts in this edit.
fn record_branches(
    project: &Project,
    ids: &mut BatchIds,
    previous: &mut [Change],
    branches: Vec<(Id, Id, slew_core::WireBranch)>,
) -> Result<()> {
    journal::bound(branches.len(), "wire_branches")?;
    let mut origins = BTreeMap::new();
    let mut owners = BTreeSet::new();
    for (owner, part, branch) in branches {
        let w = branch.segment;
        let tag = ids.allocate(("wire_origin", owner, w.id));
        ids.journal.wire(owner, w, tag, "wires");
        ids.journal.branch(owner, part, branch);
        let origin = origins
            .get(&(owner, branch.source))
            .copied()
            .unwrap_or(branch.source);
        origins.insert((owner, w.id), origin);
        owners.insert(owner);
    }
    for owner in owners {
        let c = &project.circuit(owner).unwrap().circuit;
        let mut mapped = BTreeMap::<Id, BTreeSet<Id>>::new();
        for w in &c.wires {
            let source = origins.get(&(owner, w.id)).copied().unwrap_or(w.id);
            mapped.entry(source).or_default().insert(w.id);
        }
        ids.compose(owner, &mapped)?;
        remap(owner, previous, &mapped)?;
        ids.sync_wires(owner, c);
    }
    ids.journal.admit()
}

fn validate_save(
    candidate: &Project,
    path: &std::path::Path,
    journal: &journal::Journal,
) -> Result<usize> {
    let mut context = slew_core::ValidationContext::default();
    let native = slew_file::ProjectFormat::binding(path) == slew_file::ProjectFormat::Lrs;
    if native {
        return slew_file::native::serialize_native_with(candidate, &mut context)
            .map(|bytes| bytes.len())
            .map_err(|e| {
                journal.failure(
                    Error::new("invalid_project", e),
                    if context.field == "items" {
                        "normalize"
                    } else {
                        "saveability"
                    },
                    &context,
                )
            });
    }
    candidate
        .validate_with(&mut context)
        .map_err(|e| journal.failure(Error::new("invalid_project", e), "validation", &context))?;
    let error = match super::saveable(candidate, path) {
        Ok(bytes) => return Ok(bytes.len()),
        Err(error) => error,
    };
    // The legacy codec identifies custom Pin bindings by position.
    for d in &candidate.circuits {
        if d.circuit.appearance.is_some() {
            let mut pins = BTreeMap::new();
            for p in d.circuit.components.iter().filter(|c| c.kind == Kind::Pin) {
                if let Some(first) = pins.insert(p.position, p.id) {
                    return Err(journal.collision(error, d.id, [first, p.id]));
                }
            }
        }
    }
    context.at(None, None, "legacy");
    Err(journal.failure(error, "saveability", &context))
}

fn check_limits(project: &Project) -> Result<()> {
    let mut total = 0;
    for def in &project.circuits {
        let count = def.circuit.components.len() + def.circuit.wires.len();
        if count > slew_file::MAX_CIRCUIT_ITEMS {
            let mut e = field_error("items", "Circuit item limit exceeded.");
            e.details["circuit"] = def.id.into();
            e.details["actual"] = count.into();
            e.details["limit"] = slew_file::MAX_CIRCUIT_ITEMS.into();
            return Err(e);
        }
        total += count;
    }
    if total > slew_file::MAX_ITEMS {
        let mut e = field_error("items", "Project item limit exceeded.");
        e.details["actual"] = total.into();
        e.details["limit"] = slew_file::MAX_ITEMS.into();
        return Err(e);
    }
    Ok(())
}

fn remap(owner: Id, changes: &mut [Change], mapped: &BTreeMap<Id, BTreeSet<Id>>) -> Result<()> {
    let mut count = 0;
    for change in changes {
        if !change.groups.is_empty() {
            remap(owner, &mut change.groups, mapped)?;
        }
        if let Some(wires) = change.routed.get_mut(&owner) {
            let survivors: BTreeSet<_> = wires
                .iter()
                .flat_map(|id| mapped.get(id).into_iter().flatten().copied())
                .collect();
            count += survivors.len();
            journal::bound(count, "wire_survivors")?;
            *wires = survivors.into_iter().collect();
            for check in &mut change.checks {
                check.remap_spine(mapped, &mut count)?;
                check.wires = check
                    .wires
                    .iter()
                    .flat_map(|id| mapped.get(id).into_iter().flatten().copied())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                count += check.wires.len();
                journal::bound(count, "wire_survivors")?;
            }
        }
    }
    Ok(())
}

fn append_wires(
    change: &mut Value,
    def: &slew_core::CircuitDefinition,
    segments: &[Id],
    scoped: bool,
) {
    let wires = change["wires"].as_array_mut().expect("routed wires");
    for w in &def.circuit.wires {
        if segments.binary_search(&w.id).is_ok() {
            let mut item = super::wire_summary(w, &def.circuit.agent_ids);
            if scoped {
                item["circuit"] = def.id.into();
            }
            wires.push(item);
        }
    }
}

fn validate_prefix(
    project: &Project,
    session: &Session,
    ids: &BatchIds,
    changes: &[Change],
    fixed: &BTreeMap<Id, Vec<slew_core::Wire>>,
) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut prefix = project.clone();
    let mut checks: Vec<_> = changes
        .iter()
        .map(|change| {
            if change.checks.is_empty() {
                Change::default()
            } else {
                change.clone()
            }
        })
        .collect();
    // Normalization can introduce untagged segments. Give them disposable
    // identities for codec validation, without advancing the real allocator.
    let mut scratch = BatchIds::new("prefix", &session.issued, session.seed_direction_case);
    scratch.fresh.clone_from(&ids.fresh);
    for def in &mut prefix.circuits {
        if fixed.get(&def.id) == Some(&def.circuit.wires)
            || session
                .project
                .circuit(def.id)
                .is_some_and(|d| d.circuit == def.circuit)
        {
            continue;
        }
        let report = def
            .circuit
            .normalize_with_evidence(
                ids.stops.get(&def.id).unwrap_or(&BTreeSet::new()),
                journal::LIMIT,
            )
            .map_err(|context| journal::admission(context, "normalization"))?;
        remap(def.id, &mut checks, &report.mapped)?;
        for w in &def.circuit.wires {
            def.circuit
                .agent_ids
                .items
                .entry(w.id)
                .or_insert_with(|| scratch.allocate((def.id, w.id)));
        }
    }
    connect::verify(&prefix, &mut checks, &ids.journal)?;
    check_limits(&prefix)?;
    hierarchy(&prefix, ids)?;
    validate_save(&prefix, &session.path, &ids.journal)?;
    Ok(())
}

fn hierarchy(candidate: &Project, ids: &BatchIds) -> Result<()> {
    // Expanded budgets include all segments created by final normalization.
    for def in &candidate.circuits {
        let mut context = Default::default();
        slew_sim::ProjectSimulator::check_hierarchy_with(candidate, def.id, &mut context).map_err(
            |message| {
                ids.journal
                    .hierarchy(invalid(message), candidate, def.id, &context)
            },
        )?;
    }
    Ok(())
}
struct Preview {
    resolved: Option<Value>,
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
    fonts: &FontCache,
) -> Result<Preview> {
    if options.metrics_options.is_some() && !options.inspect.iter().any(|k| k == "metrics") {
        return Err(journal::request(
            Error::invalid("metrics_options requires metrics in inspect."),
            "inspection",
            "metrics_options",
        ));
    }
    let original = &session.project;
    let mut edited = original.clone();
    let candidate = std::sync::Arc::make_mut(&mut edited);
    let mut manifests = Manifests::new(&session.path, &session.wasm);
    if options.planning && ops.last().is_some_and(ProjectOp::is_cut)
        || ops.iter().any(|op| op.cut_approval().is_some())
    {
        manifests.reads = Some(Vec::new());
    }
    let mut changes = Vec::with_capacity(ops.len());
    let mut ids = BatchIds::new(
        session.id_seed.as_deref().unwrap_or(session_id),
        &session.issued,
        session.seed_direction_case,
    );
    ids.journal.load(candidate)?;
    let mut aliases = Aliases::default();
    let mut remaining = 32768usize;
    let mut resolved = None;
    let mut fixed = BTreeMap::new();
    for (index, op) in ops.iter().enumerate() {
        ids.journal.op = index;
        let planning = options.planning && index + 1 == ops.len();
        let cut = op.is_cut();
        let approval = op.cut_approval();
        let binding = (cut && (planning || approval.is_some()))
            .then(|| {
                extract::Binding::new(session, session_id, &ops[..index], candidate, &manifests)
            })
            .transpose()
            .map_err(|e| indexed(e, index))?;
        if let Some(approval) = approval {
            binding
                .as_ref()
                .unwrap()
                .check(op, approval)
                .map_err(|e| indexed(journal::request(e, "precondition", "approval"), index))?;
        }
        if cut {
            validate_prefix(candidate, session, &ids, &changes, &fixed)?;
        }
        let mut change = op
            .apply(
                planning,
                fonts,
                candidate,
                &mut manifests,
                root,
                &mut ids,
                &mut aliases,
                &mut changes,
                &mut remaining,
            )
            .map_err(|e| applying(e, index))?;
        // Resolve aliases and agent IDs using the same operation result as the journal.
        // A removal can already have dropped the target from the candidate.
        let target = match op {
            ProjectOp::RenameCircuit { .. }
            | ProjectOp::RemoveCircuit { .. }
            | ProjectOp::SetMainCircuit { .. } => &change.value["id"],
            _ => &change.value["circuit"],
        };
        if target
            .as_u64()
            .and_then(|id| original.circuit(id))
            .is_some_and(|d| d.is_read_only())
        {
            return Err(applying(invalid(slew_editor::libraries::READ_ONLY), index));
        }
        if let Some(owner) = change.value["circuit"].as_u64() {
            if cut
                || op.is_selective()
                || matches!(op, ProjectOp::LayoutCircuit(l) if l.keeps_coordinates())
            {
                fixed.insert(owner, circuit(candidate, owner)?.wires.clone());
            } else if !change.preserves_wires {
                fixed.remove(&owner);
            }
        }
        if let Some(mut value) = change.resolved.take() {
            if let Some(binding) = binding {
                binding.bind(&mut value)?;
            }
            resolved = Some(value);
        }
        changes.push(change);
    }
    for def in &mut candidate.circuits {
        // Symbol and layout refreshes can move a parent port onto or off a wire interior.
        // Even normalization would change that parent's segment coordinates and IDs.
        let unchanged = def.is_read_only()
            || original.circuit(def.id).is_some_and(|old| {
                old.circuit == def.circuit
                    || (old.circuit.wires == def.circuit.wires
                        && ops.iter().zip(&changes).any(|(op, change)| {
                            change.preserves_wires
                                || matches!(op, ProjectOp::LayoutCircuit(_))
                                || change.fixed_parents.contains(&def.id)
                        })
                        && !changes
                            .iter()
                            .any(|c| !c.preserves_wires && c.value["circuit"] == def.id))
            });
        // A keep operation freezes its input segments even when earlier edits
        // touched this sheet. Filter retired prefix IDs without cutting interiors.
        if fixed.get(&def.id) == Some(&def.circuit.wires) {
            let survivors = def
                .circuit
                .wires
                .iter()
                .map(|w| (w.id, BTreeSet::from([w.id])))
                .collect();
            remap(def.id, &mut changes, &survivors)?;
            ids.compose(def.id, &survivors)?;
        } else if !unchanged {
            remap(
                def.id,
                &mut changes,
                &ids.normalize_wires(def.id, &mut def.circuit)?,
            )?;
        }
        for (op, result) in ops.iter().zip(&mut changes) {
            for group in &mut result.groups {
                if let Some(segments) = group.routed.get(&def.id) {
                    append_wires(&mut group.value, def, segments, true);
                }
            }
            let Some(segments) = result.routed.get(&def.id) else {
                continue;
            };
            let change = &mut result.value;
            if matches!(
                op,
                ProjectOp::AddWire { .. }
                    | ProjectOp::AddRawWire { .. }
                    | ProjectOp::AddPolyline { .. }
                    | ProjectOp::AddRawPolyline { .. }
            ) {
                let tags: Vec<_> = segments
                    .iter()
                    .map(|id| AgentIdKind::Wire.encode(def.circuit.agent_ids.items[id]))
                    .collect();
                change["wire_ids"] = json!(segments);
                change["wire_agent_ids"] = json!(tags);
            } else {
                append_wires(
                    change,
                    def,
                    segments,
                    matches!(op, ProjectOp::ExtractSubcircuit(_)),
                );
            }
        }
    }
    for (op, change) in ops.iter().zip(&mut changes) {
        if matches!(op, ProjectOp::AutoPartition(_)) {
            change.value["extracted"] = change.groups.drain(..).map(|g| g.value).collect();
        }
    }
    // A structural plan verified its prefix independently before moving terminals.
    if !options.planning || !ops.last().is_some_and(ProjectOp::is_cut) {
        connect::verify(candidate, &mut changes, &ids.journal)?;
    }
    if ops.iter().any(|op| {
        matches!(
            op,
            ProjectOp::ExtractSubcircuit(_)
                | ProjectOp::SynthesizeCircuit(_)
                | ProjectOp::AutoPartition(_)
                | ProjectOp::AddComponent {
                    circuit_id: Some(_),
                    ..
                }
                | ProjectOp::AddComponent {
                    circuit_agent_id: Some(_),
                    ..
                }
                | ProjectOp::AddComponent {
                    circuit_target_alias: Some(_),
                    ..
                }
        )
    }) {
        hierarchy(candidate, &ids)?;
    }
    let encoded = validate_save(candidate, &session.path, &ids.journal)?;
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
    let mut projection = diff::project(session, candidate, &aliases, &ids, options, fonts)
        .map_err(|e| journal::request(e, "inspection", "inspect"))?;
    if !options.planning {
        projection["identity"] = ids.journal.project(&aliases);
    }
    Ok(Preview {
        resolved,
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
    #[serde(default)]
    guard: super::Guard,
    #[serde(default)]
    inspect: Vec<String>,
    #[serde(default, deserialize_with = "crate::supplied")]
    metrics_options: Option<crate::MetricsOptions>,
}

impl Options {
    pub(crate) fn plan(
        guard: super::Guard,
        inspect: Vec<String>,
        metrics_options: Option<crate::MetricsOptions>,
    ) -> Self {
        Self {
            planning: true,
            guard,
            inspect,
            metrics_options,
            ..Default::default()
        }
    }
}

impl Session {
    pub fn plan(
        &self,
        id: &str,
        options: Options,
        ops: &[ProjectOp],
        root: Option<&Root>,
        fonts: &FontCache,
    ) -> Result<Value> {
        self.check_guard(&options.guard, false)
            .map_err(|e| journal::request(e, "precondition", "guard"))?;
        if options
            .inspect
            .iter()
            .any(|field| !matches!(field.as_str(), "check" | "metrics" | "diff" | "netlist"))
        {
            return Err(journal::request(
                Error::invalid("Plans support diff, check, metrics and netlist inspections."),
                "inspection",
                "inspect",
            ));
        }
        if !matches!(
            ops.last(),
            Some(
                ProjectOp::LayoutCircuit(_)
                    | ProjectOp::ConnectNets(_)
                    | ProjectOp::RouteNets(_)
                    | ProjectOp::ConnectPorts { .. }
                    | ProjectOp::ConnectNet { .. }
                    | ProjectOp::SynthesizeCircuit(_)
                    | ProjectOp::AutoPartition(_)
                    | ProjectOp::ExtractSubcircuit(_)
            )
        ) && !ops
            .last()
            .is_some_and(|op| op.is_appearance() || op.is_selective())
        {
            return Err(applying(
                field_error(
                    "op",
                    "Plan a layout, connection, routing, synthesis, extraction, partition, appearance, disconnect or reroute operation.",
                ),
                ops.len().saturating_sub(1),
            ));
        }
        let mut planned = preview(self, id, ops, root, &options, fonts)
            .map_err(|e| journal::request(e, "validation", "project"))?;
        let mut reply = planned.projection;
        reply["session_id"] = id.into();
        reply["base_revision"] = self.revision.into();
        reply["proposal"] = planned.changes.pop().expect("planned operation");
        if let Some(value) = planned.resolved {
            reply["resolved_op"] = value;
        }
        self.metadata(&mut reply);
        Ok(reply)
    }

    pub fn patch(
        &mut self,
        id: &str,
        options: Options,
        ops: &[ProjectOp],
        root: Option<&Root>,
        fonts: &FontCache,
    ) -> Result<Value> {
        let dry_run = options.dry_run;
        self.check_guard(&options.guard, false)
            .map_err(|e| journal::request(e, "precondition", "guard"))?;
        if options.inspect.iter().any(|k| {
            !matches!(
                k.as_str(),
                "diff" | "final" | "check" | "netlist" | "metrics"
            )
        }) {
            return Err(journal::request(
                Error::invalid("Unknown patch inspection."),
                "inspection",
                "inspect",
            ));
        }
        let previewed = preview(self, id, ops, root, &options, fonts)
            .map_err(|e| journal::request(e, "validation", "project"))?;
        let mut reply = previewed.projection;
        reply["changes"] = previewed.changes.into();
        self.finish_edit(
            id,
            dry_run,
            previewed.project,
            previewed.encoded,
            previewed.allocated,
            reply,
        )
    }

    /// Publish only after validation and memory admission. Previews never retire identities.
    pub(super) fn finish_edit(
        &mut self,
        id: &str,
        dry_run: bool,
        project: std::sync::Arc<Project>,
        encoded: usize,
        allocated: HashSet<u128>,
        mut reply: Value,
    ) -> Result<Value> {
        let changed = project != self.project;
        let base_revision = self.revision;
        let revision = if changed || !allocated.is_empty() {
            self.next_revision()
                .map_err(|e| journal::request(e, "precondition", "revision"))?
        } else {
            self.revision
        };
        let dirty = self.dirty || changed;
        if !dry_run {
            if changed {
                self.source = super::cache::source_lease(&self.source.governor, &project, encoded)
                    .map_err(|e| journal::request(e, "admission", "memory"))?;
                self.project = project;
                self.checkpoints.clear();
                self.simulation = None;
            }
            self.issued.commit(allocated);
            self.revision = revision;
            self.dirty = dirty;
        }
        reply["session_id"] = id.into();
        self.metadata(&mut reply);
        reply["dry_run"] = dry_run.into();
        reply["changed"] = changed.into();
        reply["base_revision"] = base_revision.into();
        if dry_run {
            reply["projected_revision"] = revision.into();
            reply["projected_dirty"] = dirty.into();
        }
        Ok(reply)
    }
}
