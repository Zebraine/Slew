//! Measure the same document components used by placement, without editing a project.
use super::{catalog, edit, inspection::labels, instances, point};
use crate::{Error, LabelMode, Result, Service, plugins, unknown_session};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use slew_core::{Component, Facing, Kind, Point, Project, SplitAppearance};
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
        let (c, labels) = self.build(service)?;
        describe(&c, &labels.geometry(&service.cache.fonts))
    }

    fn build(self, service: &Service) -> Result<(Component, LabelMode)> {
        Ok(match self {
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
        })
    }
}

fn describe(c: &Component, geometry: &labels::Geometry) -> Result<Value> {
    let (min, max) = c.grid_bounds();
    let mut data = json!({
        "kind": c.kind.name(), "facing": c.facing,
        "bounds": [point(min), point(max)], "size": point(max - min),
        "anchor_offset": point(Point::ZERO - min), "ports": ports(c, "offset")
    });
    annotation(c.kind, &mut data);
    orientation(c, &mut data);
    if matches!(
        c.kind,
        Kind::Splitter
            | Kind::Frame
            | Kind::Callout
            | Kind::BitSlice
            | Kind::ReductionGate
            | Kind::Breakpoint
    ) {
        data["captions"] = geometry.captions(c)?.into();
    }
    data["label_source"] = geometry.source().into();
    let visual_size = write_visual_bounds((min, max), geometry.label_bounds(c)?, &mut data);
    data["visual_size"] = json!(point(visual_size));
    if let Some(plugin) = &c.plugin {
        data["plugin"] = json!({"id":plugin.plugin,"version":plugin.version,
                "tool":plugin.tool.id,"name":plugin.tool.name});
    }
    if let Kind::Subcircuit(id) = c.kind {
        data["circuit_id"] = id.into();
        data["circuit_name"] = json!(c.interface.name);
    }
    Ok(data)
}

pub(super) fn orientation(c: &Component, data: &mut Value) {
    if c.kind == Kind::Splitter {
        super::properties::describe_splitter(c, data);
        return;
    }
    for (name, _) in super::properties::fields(c.kind) {
        match name {
            "label_facing" => {
                data[name] = if c.label_center {
                    json!("center")
                } else {
                    json!(c.label_facing)
                }
            }
            "top_right" => data[name] = json!(c.plexing.top_right),
            _ => {}
        }
    }
}

pub(super) fn annotation(kind: Kind, data: &mut Value) {
    if kind.is_annotation() {
        data["category"] = "Base".into();
        data["annotation"] = true.into();
        data["rotatable"] = kind.rotatable().into();
        data["opaque"] = (kind == Kind::Text).into();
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
            let mut port = json!({
                "index": index, "name": c.port_name(index), (coordinate): point(p),
                "bits": c.port_width(index), "role": c.port_role(index), "side": c.port_side(index)
            });
            if c.kind == Kind::Splitter {
                port["source_bits"] = json!(if index == 0 {
                    (0..c.bits).collect()
                } else {
                    c.splitter.branch_bits(c.bits, (index - 1) as u8)
                });
            } else if matches!(c.kind, Kind::Subcircuit(_)) {
                port["pin"] = c.interface.ports[index].pin.into();
            }
            port
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Peer {
    port: usize,
    target: [i32; 2],
}

#[derive(Debug, Deserialize)]
pub struct Variants {
    #[serde(flatten)]
    pub(crate) component: GeometryRequest,
    #[serde(default)]
    locks: Vec<String>,
    #[serde(default)]
    peers: Vec<Peer>,
}

impl Variants {
    pub(crate) fn measure(self, service: &Service) -> Result<Value> {
        let (c, mode) = self.component.build(service)?;
        let ports = c.ports();
        if self.peers.len() > 128 || self.peers.iter().any(|p| p.port >= ports.len()) {
            return Err(Error::invalid(
                "Supply at most 128 peers using existing port indices.",
            ));
        }
        let fields = super::properties::fields(c.kind);
        let supports = |key: &str| {
            fields.iter().any(|(name, _)| *name == key) || (key == "facing" && c.kind.rotatable())
        };
        if self.locks.len() > 4
            || self.locks.iter().any(|k| {
                !matches!(
                    k.as_str(),
                    "facing" | "appearance" | "label_facing" | "top_right"
                ) || !supports(k)
            })
        {
            return Err(Error::invalid("Lock only available orientation fields."));
        }
        let vary = |key: &str| supports(key) && !self.locks.iter().any(|k| k == key);
        let geometry = mode.geometry(&service.cache.fonts);
        // Enumerate the current configuration first. Only Splitter has
        // appearance, only plexers have top_right. Bound the cross product.
        let mut candidates = vec![c.clone()];
        for key in ["facing", "appearance", "label_facing", "top_right"] {
            if !vary(key) {
                continue;
            }
            let n = candidates.len();
            for i in 0..n {
                let base = candidates[i].clone();
                let values = match key {
                    "appearance" => SplitAppearance::ALL.into_iter().map(|v| json!(v)).collect(),
                    "top_right" => vec![json!(false), json!(true)],
                    _ => Facing::ALL
                        .into_iter()
                        .map(|v| json!(v))
                        .collect::<Vec<_>>(),
                };
                for value in values {
                    let mut part = base.clone();
                    if key == "facing" {
                        part.facing = edit::decode(key, &value)?;
                    } else {
                        edit::apply(&mut part, &Map::from_iter([(key.to_owned(), value)]))?;
                    }
                    if part != base {
                        if candidates.len() >= 40 {
                            return Err(Error::invalid("Too many orientation variants."));
                        }
                        candidates.push(part);
                    }
                }
            }
        }
        let mut variants = Vec::new();
        for (index, part) in candidates.iter().enumerate() {
            let mut data = describe(part, &geometry)?;
            data["current"] = json!(index == 0);
            if part.kind == Kind::Pin {
                data["label_opposite_escape"] = json!(
                    part.port_side(0)
                        .is_some_and(|s| s.next().next() == part.label_facing)
                );
            }
            if !self.peers.is_empty() {
                let ps = part.ports();
                let mut distance = 0u64;
                let mut inversions = 0;
                for (i, a) in self.peers.iter().enumerate() {
                    let p = ps[a.port];
                    distance +=
                        u64::from(p.x.abs_diff(a.target[0])) + u64::from(p.y.abs_diff(a.target[1]));
                    for b in &self.peers[..i] {
                        let q = ps[b.port];
                        // Compare on the dominant separation axis for this
                        // pair, including control and combined terminals.
                        let (u, v, axis) = if p.x.abs_diff(q.x) > p.y.abs_diff(q.y) {
                            (p.x, q.x, 0)
                        } else {
                            (p.y, q.y, 1)
                        };
                        if u != v && u.cmp(&v) == b.target[axis].cmp(&a.target[axis]) {
                            inversions += 1;
                        }
                    }
                }
                data["peer_distance"] = distance.into();
                data["ordering_inversions"] = inversions.into();
            }
            variants.push(data);
        }
        Ok(json!({"variants":variants}))
    }
}
