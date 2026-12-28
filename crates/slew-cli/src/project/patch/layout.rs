//! Resolve layout inputs against the current batch, including newly bound aliases.
use super::{Aliases, Reference, Scope, circuit, connect::Endpoint, invalid, point};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Project,
    layout::{LayoutConfig, layout_with_report},
};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    #[serde(flatten)]
    scope: Scope,
    #[serde(default)]
    nets: Vec<Vec<Endpoint>>,
    #[serde(default)]
    pinned: Vec<Reference>,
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
    keep_facing: Option<Vec<Reference>>,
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
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    place_single_fanout_constants: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    clear_wires: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    wire_action: Option<WireAction>,
}

#[derive(Debug, Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum WireAction {
    Reject,
    KeepCoordinates,
    Clear,
}

impl Layout {
    pub(super) fn keeps_coordinates(&self) -> bool {
        matches!(self.wire_action, Some(WireAction::KeepCoordinates))
    }

    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        change: &mut Value,
    ) -> Result<()> {
        let owner = self.scope.required(project, aliases)?;
        let before = circuit(project, owner)?.wires.len();
        let clear = match (self.wire_action, self.clear_wires) {
            (Some(_), Some(_)) => {
                return Err(super::field_error(
                    "clear_wires",
                    "Supply wire_action or clear_wires, never both.",
                ));
            }
            (Some(WireAction::Reject), _) if before > 0 => {
                let mut error = super::field_error(
                    "wire_action",
                    "Layout rejected because the circuit already has wires.",
                );
                error.details["circuit"] = owner.into();
                error.details["wire_count"] = before.into();
                return Err(error);
            }
            (Some(WireAction::Clear), _) => true,
            (_, legacy) => legacy.unwrap_or(false),
        };
        let defaults = LayoutConfig::default();
        let mut config = LayoutConfig {
            origin: self
                .origin
                .map(point)
                .transpose()?
                .unwrap_or(defaults.origin),
            column_gap: self.column_gap.unwrap_or(defaults.column_gap),
            row_gap: self.row_gap.unwrap_or(defaults.row_gap),
            place_single_fanout_constants: self
                .place_single_fanout_constants
                .unwrap_or(defaults.place_single_fanout_constants),
            clear_wires: clear,
            ..defaults
        };
        for (i, target) in self.pinned.iter().enumerate() {
            let (_, id) =
                target.resolve_in(project, AgentIdKind::Component, Some(owner), aliases)?;
            aliases.resolved(owner, id, super::Role::Constraint, &format!("pinned[{i}]"));
            if !config.keep_pinned.insert(id) {
                return Err(invalid("Duplicate pinned component."));
            }
        }
        let resolve = |target: &Reference, field: &str| {
            target
                .resolve_in(project, AgentIdKind::Component, Some(owner), aliases)
                .map(|(_, id)| {
                    aliases.resolved(owner, id, super::Role::Constraint, field);
                    id
                })
                .map_err(|mut e| {
                    e.details["field_path"] = field.into();
                    e.details["selector"] = json!(target);
                    e
                })
        };
        for (i, target) in self.keep_facing.iter().flatten().enumerate() {
            if !config
                .keep_facing
                .insert(resolve(target, &format!("keep_facing[{i}]"))?)
            {
                return Err(super::field_error(
                    "keep_facing",
                    "Repeated facing constraint.",
                ));
            }
        }
        if let Some(columns) = &self.columns {
            config.columns = Some(
                columns
                    .iter()
                    .enumerate()
                    .map(|(i, col)| {
                        col.iter()
                            .enumerate()
                            .map(|(j, t)| resolve(t, &format!("columns[{i}][{j}]")))
                            .collect()
                    })
                    .collect::<Result<_>>()?,
            );
        }
        let nets = self
            .nets
            .iter()
            .enumerate()
            .map(|(i, net)| {
                if !(2..=64).contains(&net.len()) {
                    return Err(invalid("Layout nets require 2 to 64 endpoints."));
                }
                net.iter()
                    .enumerate()
                    .map(|(j, e)| {
                        e.resolve(project, owner, aliases).inspect(|p| {
                            aliases.resolved(
                                owner,
                                p.0,
                                super::Role::Read,
                                &format!("nets[{i}][{j}]"),
                            )
                        })
                    })
                    .collect::<Result<_>>()
            })
            .collect::<Result<Vec<_>>>()?;
        let c = circuit(project, owner)?;
        if matches!(self.wire_action, Some(WireAction::Clear)) {
            for wire in c.wires.drain(..) {
                c.agent_ids.items.remove(&wire.id);
            }
        } else if self.wire_action.is_none() {
            change["clear_wires"] = clear.into();
        }
        let original: std::collections::BTreeMap<_, _> = c
            .components
            .iter()
            .map(|part| (part.id, (part.position, part.facing)))
            .collect();
        let report = layout_with_report(c, &config, &nets).map_err(|s| {
            super::field_error(
                if self.columns.is_some() {
                    "columns"
                } else {
                    "layout"
                },
                s,
            )
        })?;
        let moved = report.moved;
        let rows: std::collections::BTreeMap<_, _> = report
            .columns
            .iter()
            .enumerate()
            .flat_map(|(column, ids)| {
                ids.iter()
                    .enumerate()
                    .map(move |(row, &id)| (id, (column, row)))
            })
            .collect();
        change["ordered_columns"] = json!(report.columns);
        change["placements"] = c.components.iter().map(|part| {
            let (previous, facing) = original[&part.id];
            let pinned = config.keep_pinned.contains(&part.id);
            json!({
                "id":part.id, "position":super::super::point(part.position), "facing":part.facing,
                "previous_position":super::super::point(previous), "previous_facing":facing,
                "rotated":part.facing != facing, "column":rows.get(&part.id).map(|r|r.0),
                "row":rows.get(&part.id).map(|r|r.1), "reason":report.reasons[&part.id],
                "pinned":pinned, "keep_facing":config.keep_facing.contains(&part.id) || pinned
            })
        }).collect();
        change["circuit"] = owner.into();
        change["moved_components"] = json!(moved);
        change["cleared_wires"] = json!(before - c.wires.len());
        Ok(())
    }
}
