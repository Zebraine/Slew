//! One full ranking per sheet. Page only the net projections, never the
//! summary, crossing indices or layout diagnostics.
use super::{Inspection, LabelMode, labels};
use crate::{Error, Result, digest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{AgentIdKind, CircuitDefinition, routing::NetMetrics};
use slew_render::text::Fonts;
use std::{cell::LazyCell, collections::BTreeMap, sync::OnceLock};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NetSelection {
    #[default]
    All,
    Top10,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetSort {
    #[default]
    WireLength,
    Span,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsQuery {
    #[serde(default)]
    pub nets: NetSelection,
    #[serde(default)]
    pub sort: NetSort,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub labels: Option<LabelMode>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub net_limit: Option<usize>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub net_cursor: Option<String>,
}

impl Inspection<'_> {
    pub fn metrics(
        &self,
        circuit: Option<&Value>,
        mut query: MetricsQuery,
        fonts: &OnceLock<Fonts>,
    ) -> Result<Value> {
        if query.net_cursor.is_some() {
            if circuit.is_none() {
                return Err(Error::invalid(
                    "net_cursor requires a single circuit selector.",
                ));
            }
            query.net_limit.get_or_insert(4096);
        }
        if query.net_limit.is_some_and(|n| !(1..=4096).contains(&n)) {
            return Err(Error::invalid(
                "net_limit must be an integer from 1 to 4096.",
            ));
        }
        let mut circuits = Vec::new();
        let mut totals = BTreeMap::<&str, u64>::new();
        let definitions = self.definitions(circuit)?;
        let labels = query.labels.map(|mode| mode.geometry(fonts));
        for def in definitions {
            let mut item = self.sheet_metrics(def, &query, labels.as_ref())?;
            item["id"] = def.id.into();
            item["agent_id"] = json!(
                def.circuit
                    .agent_ids
                    .circuit
                    .map(|id| AgentIdKind::Circuit.encode(id))
            );
            item["name"] = json!(def.name);
            item["is_main"] = (def.id == self.project.main).into();
            for field in [
                "components",
                "non_tunnel_components",
                "tunnels",
                "wires",
                "junctions",
                "total_wire_length",
                "wire_crossings",
            ] {
                *totals.entry(field).or_default() +=
                    item[field].as_u64().expect("integer geometry metric");
            }
            for field in [
                "overlapping_components",
                "wire_body_collisions",
                "dangling_wire_ends",
                "unconnected_ports",
            ] {
                *totals.entry(field).or_default() += item["layout"][field]
                    .as_array()
                    .expect("layout diagnostic list")
                    .len() as u64;
            }
            circuits.push(item);
        }
        totals.insert("circuits", circuits.len() as u64);
        let mut report = json!({"query":query,"totals":totals});
        report["circuits"] = Value::Array(circuits);
        Ok(report)
    }

    fn sheet_metrics(
        &self,
        def: &CircuitDefinition,
        query: &MetricsQuery,
        labels: Option<&labels::Geometry>,
    ) -> Result<Value> {
        let c = &def.circuit;
        let mut metrics = c.ranked_metrics(true, query.sort == NetSort::WireLength);
        let mut ranked = std::mem::take(&mut metrics.top_longest_nets);
        if query.nets == NetSelection::Top10 {
            ranked.truncate(10);
        }
        // Bind continuation to the source and session revision, including
        // unsaved rankings. Unchanged files can be reopened by a new CLI process.
        let fingerprint = LazyCell::new(|| {
            let bytes = serde_json::to_vec(&(
                "metrics-v2",
                &self.session.sha256,
                self.session.revision,
                self.session.dirty.then_some(c.agent_ids.circuit),
                def.id,
                &def.name,
                query.nets,
                query.sort,
                query.labels,
                &ranked,
                &metrics.layout.crossing_points,
            ))
            .expect("serializable net ranking");
            digest::sha256(&bytes)
        });
        let cursor = |offset: usize| {
            let check = digest::sha256(format!("{}:{offset}", *fingerprint).as_bytes());
            format!("{offset:x}.{check}")
        };
        let start = if let Some(token) = &query.net_cursor {
            token
                .split_once('.')
                .filter(|(offset, check)| offset.len() <= 16 && check.len() == 64)
                .and_then(|(offset, _)| usize::from_str_radix(offset, 16).ok())
                .filter(|&i| i > 0 && i < ranked.len() && cursor(i) == *token)
                .ok_or_else(|| Error::invalid("Malformed, stale or mismatched net_cursor."))?
        } else {
            0
        };
        let end = query
            .net_limit
            .map_or(ranked.len(), |n| (start + n).min(ranked.len()));
        let mut result = json!(metrics);
        result["nets_total"] = ranked.len().into();
        if end < ranked.len() {
            result["next_cursor"] = cursor(end).into();
        }
        let mut crossings = BTreeMap::<usize, Vec<usize>>::new();
        if labels.is_some() || !metrics.layout.crossing_points.is_empty() {
            let nets: BTreeMap<_, _> = c
                .wires
                .iter()
                .zip(c.connectivity().wire_nets)
                .map(|(w, n)| (w.id, n))
                .collect();
            let layout = &mut result["layout"];
            for (index, crossing) in metrics.layout.crossing_points.iter().enumerate() {
                let point = &mut layout["crossing_points"][index];
                point["wire_ids"] = json!(crossing.wires);
                point["legs"] = crossing
                    .wires
                    .into_iter()
                    .map(|wire_id| {
                        let net_id = nets[&wire_id];
                        crossings.entry(net_id).or_default().push(index);
                        json!({"net_id":net_id,"wire_id":wire_id})
                    })
                    .collect();
            }
            if let Some(labels) = labels {
                labels.report(c, &nets, layout)?;
            }
        }
        let project = |net: &NetMetrics| {
            let mut item = json!(net);
            item["crossing_indices"] = json!(crossings.get(&net.id).map_or(&[][..], Vec::as_slice));
            item
        };
        result["top_longest_nets"] = ranked.iter().take(10).map(project).collect();
        result["nets"] = ranked[start..end].iter().map(project).collect();
        Ok(result)
    }
}
