//! Measure the same document components used by placement, without editing a project.
use super::{catalog, edit, inspection::labels, instances, point};
use crate::{Error, LabelMode, Result, Service, plugins, unknown_session};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use slew_core::{Component, Facing, Kind, Point, Project};
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(
    untagged,
    deny_unknown_fields,
    expecting = "a built-in kind, wasm and tool, or session and circuit"
)]
pub enum GeometryRequest {
    Builtin {
        kind: String,
        #[serde(default)]
        properties: Map<String, Value>,
        #[serde(default, deserialize_with = "crate::supplied")]
        facing: Option<Facing>,
        #[serde(default)]
        labels: LabelMode,
    },
    Plugin {
        wasm: PathBuf,
        tool: String,
        #[serde(default)]
        properties: Map<String, Value>,
        #[serde(default, deserialize_with = "crate::supplied")]
        facing: Option<Facing>,
        #[serde(default)]
        labels: LabelMode,
    },
    Subcircuit {
        session: String,
        circuit: Value,
        #[serde(default, deserialize_with = "crate::supplied")]
        facing: Option<Facing>,
        #[serde(default)]
        labels: LabelMode,
    },
}

impl GeometryRequest {
    pub(crate) fn session(&self) -> Option<&str> {
        match self {
            Self::Subcircuit { session, .. } => Some(session),
            _ => None,
        }
    }

    pub(crate) fn measure(self, service: &Service) -> Result<Value> {
        let (c, labels) = match self {
            Self::Builtin {
                kind,
                mut properties,
                facing,
                labels,
            } => {
                let entry = catalog::placement(&kind)?;
                if entry.requires_circuit_id() {
                    return Err(Error::invalid(
                        "Use session and circuit to measure a subcircuit.",
                    ));
                }
                if let Some(facing) = facing
                    && properties.insert("facing".into(), json!(facing)).is_some()
                {
                    return Err(Error::invalid("Specify facing only once."));
                }
                let mut c = Component::new(entry.kind, Point::ZERO);
                edit::apply(&mut c, &properties)?;
                if c.position != Point::ZERO {
                    return Err(Error::invalid(
                        "Geometry is relative to the anchor at [0, 0].",
                    ));
                }
                edit::validate_component(&c, &Project::default())?;
                (c, labels)
            }
            Self::Plugin {
                wasm,
                tool,
                properties,
                facing,
                labels,
            } => {
                let path = service.resolve_path(&wasm)?;
                let library = plugins::library(&path, service.wasm.cache.as_deref())?;
                let mut c = instances::measure_tool(&library, &tool, properties)?;
                if let Some(facing) = facing {
                    c.facing = facing;
                }
                (c, labels)
            }
            Self::Subcircuit {
                session,
                circuit,
                facing,
                labels,
            } => {
                let doc = service.sessions.get(&session).ok_or_else(unknown_session)?;
                let id = doc.circuit_id(&circuit)?;
                let mut c = doc
                    .project
                    .instance(id, Point::ZERO)
                    .expect("resolved circuit");
                if let Some(facing) = facing {
                    c.facing = facing;
                }
                (c, labels)
            }
        };
        let (min, max) = c.grid_bounds();
        let mut data = json!({
            "kind": c.kind.name(), "facing": c.facing,
            "bounds": [point(min), point(max)], "size": point(max - min),
            "anchor_offset": point(Point::ZERO - min), "ports": ports(&c, "offset")
        });
        annotation(c.kind, &mut data);
        let geometry = labels.geometry(&service.cache.fonts);
        data["label_source"] = geometry.source().into();
        let visual_size = write_visual_bounds((min, max), geometry.label_bounds(&c)?, &mut data);
        data["visual_size"] = json!(point(visual_size));
        if let Some(plugin) = &c.plugin {
            data["plugin"] = json!({"id":plugin.plugin,"version":plugin.version,
                "tool":plugin.tool.id,"name":plugin.tool.name});
        }
        if let Kind::Subcircuit(id) = c.kind {
            data["circuit_id"] = id.into();
            data["circuit_name"] = c.interface.name.into();
        }
        Ok(data)
    }
}

pub(super) fn annotation(kind: Kind, data: &mut Value) {
    if kind.is_annotation() {
        data["category"] = "Base".into();
        data["annotation"] = true.into();
        data["rotatable"] = kind.rotatable().into();
        data["opaque"] = (kind != Kind::Frame).into();
    }
}

pub(super) fn placed(c: &Component, data: &mut Value) {
    annotation(c.kind, data);
    let (min, max) = c.grid_bounds();
    data["bounds"] = json!([point(min), point(max)]);
    write_visual_bounds((min, max), c.label_bounds(), data);
    data["ports"] = ports(c, "position");
}

pub(super) fn visual_bounds(body: (Point, Point), label: Option<(Point, Point)>) -> (Point, Point) {
    label.map_or(body, |bounds| labels::union(body, bounds))
}

fn write_visual_bounds(
    body: (Point, Point),
    label: Option<(Point, Point)>,
    data: &mut Value,
) -> Point {
    let (min, max) = visual_bounds(body, label);
    data["label_bounds"] = json!(label.map(|(a, b)| [point(a), point(b)]));
    data["visual_bounds"] = json!([point(min), point(max)]);
    max - min
}

pub(super) fn ports(c: &Component, coordinate: &str) -> Value {
    c.ports()
        .into_iter()
        .enumerate()
        .map(|(index, p)| {
            json!({
                "index": index, "name": c.port_name(index), (coordinate): point(p),
                "bits": c.port_width(index), "role": c.port_role(index), "side": c.port_side(index)
            })
        })
        .collect()
}
