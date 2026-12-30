//! One full ranking per sheet. Page only the net projections, never the
//! summary, crossing indices or layout diagnostics.
use super::{Inspection, LabelMode, labels};
use crate::{Error, Result, digest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, CircuitDefinition,
    routing::{NetMetrics, QualitySummary},
};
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
    Bends,
    Backtracks,
    ForwardBacktracks,
    NonNormalDepartures,
    DetourRatio,
    LengthOverSpan,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MetricsLabels {
    None,
    Estimated,
    Measured,
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TextScope {
    #[default]
    Document,
    Static,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsOptions {
    #[serde(default, deserialize_with = "crate::supplied")]
    pub circuit: Option<Value>,
    #[serde(flatten)]
    pub query: MetricsQuery,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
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
    pub labels: Option<MetricsLabels>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub quality: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub text_scope: Option<TextScope>,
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
        let mode = match query.labels {
            Some(MetricsLabels::Estimated) => Some(LabelMode::Estimated),
            Some(MetricsLabels::Measured) => Some(LabelMode::Measured),
            _ => None,
        };
        if mode.is_none() && query.text_scope.is_some() {
            return Err(Error::invalid(
                "text_scope requires estimated or measured labels.",
            ));
        }
        if !matches!(query.sort, NetSort::WireLength | NetSort::Span) {
            if query.quality == Some(false) {
                return Err(Error::invalid("Quality sorting requires quality metrics."));
            }
            query.quality = Some(true);
        }
        let labels = mode.map(|mode| mode.geometry(fonts));
        let mut summary = QualitySummary::default();
        for def in definitions {
            let mut item = self.sheet_metrics(def, &query, labels.as_ref(), &mut summary)?;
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
                "boundary_hugging_wires",
                "dangling_wire_ends",
                "unconnected_ports",
            ] {
                *totals.entry(field).or_default() += item["layout"][field]
                    .as_array()
                    .expect("layout diagnostic list")
                    .len() as u64;
            }
            if labels.is_some() {
                for field in ["wire_label_collisions", "label_overlaps"] {
                    *totals.entry(field).or_default() +=
                        item["layout"][field].as_array().unwrap().len() as u64;
                }
            }
            circuits.push(item);
        }
        totals.insert("circuits", circuits.len() as u64);
        let mut report = json!({"query":query,"totals":totals});
        if query.quality == Some(true) {
            report["totals"]
                .as_object_mut()
                .unwrap()
                .append(json!(summary).as_object_mut().unwrap());
        }
        report["circuits"] = Value::Array(circuits);
        Ok(report)
    }

    fn sheet_metrics(
        &self,
        def: &CircuitDefinition,
        query: &MetricsQuery,
        labels: Option<&labels::Geometry>,
        summary: &mut QualitySummary,
    ) -> Result<Value> {
        let c = &def.circuit;
        let by_length = query.sort == NetSort::WireLength;
        let mut metrics = if query.quality == Some(true) {
            let result = c.quality_metrics(by_length);
            summary.include(&result.quality.as_ref().unwrap().summary);
            result
        } else {
            c.ranked_metrics(true, by_length)
        };
        let mut ranked = std::mem::take(&mut metrics.top_longest_nets);
        if !matches!(query.sort, NetSort::WireLength | NetSort::Span) {
            ranked.sort_unstable_by(|a, b| {
                let (x, y) = (a.quality.as_ref().unwrap(), b.quality.as_ref().unwrap());
                match query.sort {
                    NetSort::Bends => y.counts.bends.cmp(&x.counts.bends),
                    NetSort::Backtracks => y.counts.backtracks.cmp(&x.counts.backtracks),
                    NetSort::ForwardBacktracks => y
                        .counts
                        .forward_backtracks
                        .cmp(&x.counts.forward_backtracks),
                    NetSort::NonNormalDepartures => y
                        .counts
                        .non_normal_departures
                        .cmp(&x.counts.non_normal_departures),
                    NetSort::DetourRatio => y.detour_ratio.cmp(&x.detour_ratio),
                    NetSort::LengthOverSpan => y.length_over_span.cmp(&x.length_over_span),
                    _ => unreachable!(),
                }
                .then(a.id.cmp(&b.id))
            });
        }
        if query.nets == NetSelection::Top10 {
            ranked.truncate(10);
        }
        // Bind continuation to the source and session revision, including
        // unsaved rankings. Unchanged files can be reopened by a new CLI process.
        let fingerprint = LazyCell::new(|| {
            let bytes = serde_json::to_vec(&(
                "metrics-v2",
                &self.session.sha256,
                self.revision,
                self.dirty.then_some(c.agent_ids.circuit),
                def.id,
                &def.name,
                query.nets,
                query.sort,
                query.labels,
                &ranked,
                &metrics.layout.crossing_points,
            ))
            .expect("serializable net ranking");
            if query.quality.is_some() || query.text_scope.is_some() {
                let mut bytes = bytes;
                bytes.extend(serde_json::to_vec(&(query.quality, query.text_scope)).unwrap());
                digest::sha256(&bytes)
            } else {
                digest::sha256(&bytes)
            }
        });
        let start = if let Some(token) = &query.net_cursor {
            digest::cursor_offset(&fingerprint, token)
                .filter(|&i| i < ranked.len())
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
            result["next_cursor"] = digest::cursor(&fingerprint, end).into();
        }
        let mut crossings = BTreeMap::<usize, Vec<usize>>::new();
        if labels.is_some() || !metrics.layout.crossing_points.is_empty() {
            let connectivity = c.connectivity();
            let nets: BTreeMap<_, _> = c
                .wires
                .iter()
                .zip(connectivity.wire_nets)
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
                let contacts = connectivity
                    .terminals
                    .iter()
                    .flat_map(|t| {
                        [
                            (t.component.id, None, t.net),
                            (t.component.id, Some(t.index), t.net),
                        ]
                    })
                    .collect();
                labels.report(
                    c,
                    &nets,
                    &contacts,
                    query.text_scope.unwrap_or_default(),
                    layout,
                )?;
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
