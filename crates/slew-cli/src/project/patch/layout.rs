//! Resolve placement selectors on the current candidate, including prefix edits.
use super::{
    Aliases, BatchIds, Change, Reference, Role, Scope, circuit, connect::Endpoint, field_error,
};
use crate::{
    Error, Result,
    policy::{Avoidance, LabelAvoidance},
    project::{inspection::labels, point},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Circuit, Id, Point, Project, WireIndex,
    layout::{
        self, ConnectivitySource, FanoutMode, LayoutConfig, LayoutError, PartialColumn,
        SingleFanout, TextPolicy, WireAction, layout_with_report,
    },
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Column {
    index: usize,
    members: Vec<Reference>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Alignment {
    axis: layout::Axis,
    #[serde(default)]
    edge: layout::AlignEdge,
    members: Vec<Reference>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Distribution {
    axis: layout::Axis,
    #[serde(default)]
    mode: layout::DistributeMode,
    spacing: i32,
    members: Vec<Reference>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FanoutOptions {
    mode: FanoutMode,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    distance: Option<i32>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    offsets: Option<Vec<i32>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    rotate: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum Fanout {
    Mode(FanoutMode),
    Options(FanoutOptions),
}

impl Fanout {
    fn policy(&self) -> SingleFanout {
        let defaults = SingleFanout::default();
        match self {
            Self::Mode(mode) => SingleFanout {
                mode: *mode,
                ..defaults
            },
            Self::Options(o) => SingleFanout {
                mode: o.mode,
                distance: o.distance.unwrap_or(defaults.distance),
                offsets: o.offsets.clone().unwrap_or(defaults.offsets),
                rotate: o.rotate.unwrap_or(defaults.rotate),
            },
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    align: Vec<Alignment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    distribute: Vec<Distribution>,
    #[serde(flatten)]
    avoidance: Avoidance,
    #[serde(flatten)]
    scope: Scope,
    #[serde(default)]
    wire_action: WireAction,
    #[serde(default)]
    text: TextPolicy,
    #[serde(default)]
    pinned: Vec<Reference>,
    #[serde(default)]
    lock_x: Vec<Reference>,
    #[serde(default)]
    lock_y: Vec<Reference>,
    #[serde(default)]
    keep_facing: Vec<Reference>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    connectivity: Option<ConnectivitySource>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    nets: Option<Vec<Vec<Endpoint>>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    columns: Option<Vec<Vec<Reference>>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    partial_columns: Option<Vec<Column>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    single_fanout: Option<Fanout>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    origin: Option<[i32; 2]>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    column_gap: Option<i32>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    row_gap: Option<i32>,
}

fn failure(owner: Id, c: &Circuit, e: &LayoutError) -> Error {
    let mut err = field_error(&e.field_path, e.message);
    let bounds: Vec<_> = e
        .bounds
        .iter()
        .map(|&(a, b)| [point(a), point(b)])
        .collect();
    err.details["circuit"] = owner.into();
    err.details["component_ids"] = json!(e.component_ids);
    if e.field_path == "columns" && !e.component_ids.is_empty() {
        let parts: BTreeMap<_, _> = c.components.iter().map(|p| (p.id, p)).collect();
        err.details["omitted"] = e
            .component_ids
            .iter()
            .map(|id| {
                let p = parts[id];
                json!({"id":id, "kind":p.kind.name(), "label":p.label})
            })
            .collect();
        err.details["hint"] =
            "Include every unpinned component in columns, pin them, or use partial_columns.".into();
    }
    err.details["selector_paths"] = json!(e.selector_paths);
    err.details["axes"] = json!(e.axes);
    err.details["bounds"] = json!(bounds);
    err.details["layout_search"] = search(e.probes);
    if let Some(count) = e.wire_count {
        err.details["wire_count"] = count.into()
    }
    err
}

fn search(probes: usize) -> Value {
    json!({"probes":probes,"probe_limit":layout::SEARCH_LIMIT,"coordinate_limit":layout::COORD_LIMIT,
        "max_level":layout::MAX_LEVEL,"max_offsets":layout::MAX_OFFSETS})
}

fn rows(columns: &[Vec<Id>]) -> BTreeMap<Id, (usize, usize)> {
    columns
        .iter()
        .enumerate()
        .flat_map(|(col, ids)| {
            ids.iter()
                .enumerate()
                .map(move |(row, &id)| (id, (col, row)))
        })
        .collect()
}

// Index by point, not by every pair of coincident terminals. A terminal on
// a crossing can contact both interiors even though neither endpoint moved.
type Contacts = BTreeMap<Point, Vec<(Id, usize)>>;
fn terminals(c: &Circuit) -> Contacts {
    let mut contacts = Contacts::new();
    for part in &c.components {
        for (i, p) in part.ports().into_iter().enumerate() {
            contacts.entry(p).or_default().push((part.id, i));
        }
    }
    contacts
}

fn contact_changes(c: &Circuit, before: Contacts) -> Result<Value> {
    let after = terminals(c);
    let wires = WireIndex::new(&c.wires);
    let mut count = 0;
    let mut changes = Vec::new();
    for &p in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let old = before.get(&p).map_or(&[][..], Vec::as_slice);
        let new = after.get(&p).map_or(&[][..], Vec::as_slice);
        if old == new {
            continue;
        }
        let mut ids = vec![];
        wires.visit(p, |_, wire| ids.push(wire.id));
        if ids.is_empty() && old.len() < 2 && new.len() < 2 {
            continue;
        }
        ids.sort_unstable();
        count += old.len() + new.len() + ids.len();
        super::journal::bound(count, "contact_changes")?;
        changes.push(json!({"position":point(p),"wires":ids,"before":old,"after":new}));
    }
    Ok(Value::Array(changes))
}

impl Layout {
    pub(super) fn keeps_coordinates(&self) -> bool {
        self.wire_action == WireAction::KeepCoordinates
    }

    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        change: &mut Value,
        ids: &mut BatchIds,
        previous: &mut [Change],
        fonts: &super::FontCache,
    ) -> Result<()> {
        let owner = self.scope.required(project, aliases)?;
        let defaults = LayoutConfig::default();
        let mut config = LayoutConfig {
            wire_action: self.wire_action,
            connectivity: self.connectivity,
            text: self.text,
            single_fanout: self
                .single_fanout
                .as_ref()
                .map(Fanout::policy)
                .unwrap_or_default(),
            origin: self
                .origin
                .map(|[x, y]| Point::new(x, y))
                .unwrap_or(defaults.origin),
            column_gap: self.column_gap.unwrap_or(defaults.column_gap),
            row_gap: self.row_gap.unwrap_or(defaults.row_gap),
            ..defaults
        };
        let c = circuit(project, owner)?;
        config
            .source(c.wires.len(), self.nets.is_some())
            .map_err(|e| failure(owner, c, &e))?;
        // Provisionally routed prefix segments need document identities before
        // we freeze their geometry. Already labelled wires must remain intact.
        if self.keeps_coordinates()
            && c.wires
                .iter()
                .any(|w| !c.agent_ids.items.contains_key(&w.id))
        {
            super::remap(owner, previous, &ids.normalize_wires(owner, c)?)?;
        }
        let resolve = |targets: &[Reference], prefix: &str| {
            targets
                .iter()
                .enumerate()
                .map(|(i, target)| {
                    let path = format!("{prefix}[{i}]");
                    target
                        .resolve_in(project, AgentIdKind::Component, Some(owner), aliases)
                        .map(|(_, id)| {
                            aliases.resolved(owner, id, Role::Constraint, &path);
                            id
                        })
                        .map_err(|mut e| {
                            e.details["circuit"] = owner.into();
                            e.details["field_path"] = path.into();
                            e.details["selector"] = json!(target);
                            if let Reference::Id(id) = target {
                                e.details["component_ids"] = json!([id])
                            }
                            e
                        })
                })
                .collect::<Result<Vec<_>>>()
        };
        config.align = self
            .align
            .iter()
            .enumerate()
            .map(|(i, a)| {
                Ok(layout::AlignConstraint {
                    axis: a.axis,
                    edge: a.edge,
                    members: resolve(&a.members, &format!("align[{i}].members"))?,
                })
            })
            .collect::<Result<_>>()?;
        config.distribute = self
            .distribute
            .iter()
            .enumerate()
            .map(|(i, d)| {
                Ok(layout::DistributeConstraint {
                    axis: d.axis,
                    mode: d.mode,
                    spacing: d.spacing,
                    members: resolve(&d.members, &format!("distribute[{i}].members"))?,
                })
            })
            .collect::<Result<_>>()?;
        config.keepouts = self
            .avoidance
            .keepouts
            .iter()
            .flatten()
            .map(|&[[x, y], [u, v]]| (Point::new(x, y), Point::new(u, v)))
            .collect();
        config.pinned = resolve(&self.pinned, "pinned")?;
        config.lock_x = resolve(&self.lock_x, "lock_x")?;
        config.lock_y = resolve(&self.lock_y, "lock_y")?;
        config.keep_facing = resolve(&self.keep_facing, "keep_facing")?;
        config.columns = self
            .columns
            .as_ref()
            .map(|columns| {
                columns
                    .iter()
                    .enumerate()
                    .map(|(i, col)| resolve(col, &format!("columns[{i}]")))
                    .collect::<Result<_>>()
            })
            .transpose()?;
        config.partial_columns = self
            .partial_columns
            .as_ref()
            .map(|columns| {
                columns
                    .iter()
                    .enumerate()
                    .map(|(i, col)| {
                        Ok(PartialColumn {
                            index: col.index,
                            members: resolve(
                                &col.members,
                                &format!("partial_columns[{i}].members"),
                            )?,
                        })
                    })
                    .collect::<Result<_>>()
            })
            .transpose()?;
        let nets = self
            .nets
            .as_ref()
            .map(|nets| {
                nets.iter()
                    .enumerate()
                    .map(|(i, net)| {
                        net.iter()
                            .enumerate()
                            .map(|(j, e)| {
                                let path = format!("nets[{i}][{j}]");
                                e.resolve(project, owner, aliases)
                                    .inspect(|p| aliases.resolved(owner, p.0, Role::Read, &path))
                                    .map_err(|mut err| {
                                        err.details["field_path"] = path.into();
                                        err.details["circuit"] = owner.into();
                                        err.details["endpoint"] = json!(e);
                                        err
                                    })
                            })
                            .collect::<Result<Vec<_>>>()
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        let c = circuit(project, owner)?;
        match self.avoidance.avoid_labels.unwrap_or_default() {
            LabelAvoidance::None => {}
            LabelAvoidance::Estimated => config.avoid_labels = true,
            LabelAvoidance::Measured => {
                let geometry = labels::LabelMode::Measured.geometry(fonts);
                for part in &c.components {
                    let mut local = part.clone();
                    local.position = Point::ZERO;
                    let extent = |p: &slew_core::Component| -> Result<_> {
                        let body = p.grid_bounds();
                        Ok(geometry
                            .label_bounds(p)?
                            .map_or(body, |b| labels::union(body, b)))
                    };
                    config.visual_extents.insert(part.id, extent(&local)?);
                    if config.single_fanout.mode != FanoutMode::Flow
                        && config.single_fanout.rotate
                        && matches!(
                            part.kind,
                            slew_core::Kind::Constant
                                | slew_core::Kind::Ground
                                | slew_core::Kind::Power
                        )
                    {
                        for facing in slew_core::Facing::ALL {
                            local.facing = facing;
                            config
                                .rotated_extents
                                .entry(part.id)
                                .or_default()
                                .push((facing, extent(&local)?));
                        }
                    }
                }
            }
        }
        let before = c.wires.len();
        let contacts = self.keeps_coordinates().then(|| terminals(c));
        let original: BTreeMap<_, _> = c
            .components
            .iter()
            .map(|p| (p.id, (p.position, p.facing)))
            .collect();
        let report =
            layout_with_report(c, &config, nets.as_deref()).map_err(|e| failure(owner, c, &e))?;
        let inferred = rows(&report.inferred_columns);
        let assigned = rows(&report.columns);
        change["circuit"] = owner.into();
        change["connectivity"] = json!(report.connectivity);
        change["origin"] = json!(point(config.origin));
        change["column_gap"] = config.column_gap.into();
        change["row_gap"] = config.row_gap.into();
        change["single_fanout"] = json!(config.single_fanout);
        change["layout_search"] = search(report.probes);
        change["tie_break"] =
            json!({"sweeps":4,"order":["barycenter","component_id"],"nearby_order":"component_id"});
        change["ordered_columns"] = json!(report.columns);
        change["inferred_columns"] = json!(report.inferred_columns);
        change["empty_levels"] = json!(
            report
                .columns
                .iter()
                .enumerate()
                .filter_map(|(i, col)| col.is_empty().then_some(i))
                .collect::<Vec<_>>()
        );
        change["displaced_edges"] = json!(report.displaced_edges);
        change["placements"] = c
            .components
            .iter()
            .map(|part| {
                let (previous, facing) = original[&part.id];
                let p = &report.placements[&part.id];
                json!({
                    "id":part.id,"position":point(p.position),"facing":p.facing,
                    "bounds":[point(p.bounds.0),point(p.bounds.1)],
                    "previous_position":point(previous),"previous_facing":facing,
                    "rotated":p.facing!=facing,"column":assigned.get(&part.id).map(|r|r.0),
                    "row":assigned.get(&part.id).map(|r|r.1),
                    "inferred_column":inferred.get(&part.id).map(|r|r.0),
                    "inferred_row":inferred.get(&part.id).map(|r|r.1),
                    "reason":p.reason,"pinned":p.pinned,"keep_facing":p.keep_facing,
                    "lock_x":p.lock_x,"lock_y":p.lock_y,"selector_paths":p.selector_paths,
                    "obstacle":p.obstacle,"fallback_reason":p.fallback_reason,
                    "nearby_target":p.nearby_target,"nearby_offset":p.nearby_offset,
                })
            })
            .collect();
        if let Some(contacts) = contacts {
            change["contact_changes"] = contact_changes(c, contacts)?;
            change["wire_warning"] =
                "Wire coordinates are fixed. Moved terminals can detach or make new contacts."
                    .into();
        }
        change["moved_components"] = report.moved.into();
        change["cleared_wires"] = (before - c.wires.len()).into();
        Ok(())
    }
}
