//! Versioned native document. Local IDs and derived interfaces never cross this boundary.
mod binary;
pub(crate) mod cbor;
mod component;
mod limits;
#[cfg(feature = "codec-study")]
pub mod study;
#[cfg(test)]
mod tests;
use self::component::Part;
use crate::{Error, MAX_BYTES, MAX_CIRCUIT_ITEMS, MAX_ITEMS, Result, valid_point};
use serde::{Deserialize, Serialize};
use slew_core::{
    AgentIdKind as Tag, Appearance, Artwork, Circuit, CircuitLabel, CircuitLibrarySource,
    CircuitOrigin, CircuitVisibility, Facing, Geometry, Id, MAX_CIRCUITS, Paint, Point, Project,
    plugin::PluginSource,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const MAGIC: &[u8; 4] = b"LRS\0";
const FORMAT: &str = "slew-project";
const VERSION_V1: u16 = 1;
const VERSION_V2: u16 = 2;
const VERSION_V3: u16 = 3;
const VERSION_V4: u16 = 4;

// Keep omitted v1 fields distinct from v2 defaults, including an explicit null origin.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    de: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(de).map(Some)
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct Native {
    format: String,
    version: u16,
    main: String,
    circuits: Vec<Definition>,
    plugin_sources: Vec<PluginSource>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    circuit_libraries: Option<Vec<CircuitLibrarySource>>,
}
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct Definition {
    display_order: usize,
    agent_id: String,
    name: String,
    label: CircuitLabel,
    appearance: Option<Package>,
    components: Vec<Part>,
    wires: Vec<Segment>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    visibility: Option<CircuitVisibility>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    library_origin: Option<Option<NativeOrigin>>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct NativeOrigin {
    library_id: String,
    source_circuit_agent_id: String,
    interface_hash: String,
    pin_map: BTreeMap<String, String>,
    transitive: bool,
}

impl NativeOrigin {
    fn encode(origin: &CircuitOrigin, pin_id: impl Fn(Id) -> Result<String>) -> Result<Self> {
        Ok(Self {
            library_id: origin.library_id.clone(),
            source_circuit_agent_id: origin.source_circuit_agent_id.clone(),
            interface_hash: origin.interface_hash.clone(),
            pin_map: origin
                .pin_map
                .iter()
                .map(|(&id, source)| Ok((pin_id(id)?, source.clone())))
                .collect::<Result<_>>()?,
            transitive: origin.transitive,
        })
    }

    fn decode(self, pins: &BTreeMap<String, Id>) -> Result<CircuitOrigin> {
        let mut pin_map = BTreeMap::new();
        for (pin, source) in self.pin_map {
            let id = pins
                .get(&pin)
                .ok_or_else(|| Error(format!("Unknown library Pin {pin}")))?;
            pin_map.insert(*id, source);
        }
        Ok(CircuitOrigin {
            library_id: self.library_id,
            source_circuit_agent_id: self.source_circuit_agent_id,
            interface_hash: self.interface_hash,
            pin_map,
            transitive: self.transitive,
        })
    }
}
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct Segment {
    agent_id: String,
    from: Point,
    to: Point,
}
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct Package {
    anchor: Point,
    facing: Facing,
    shapes: Vec<Shape>,
    ports: Vec<Binding>,
}
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct Shape {
    geometry: Geometry,
    paint: Paint,
}
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct Binding {
    pin: String,
    at: Point,
}

fn identity(kind: Tag, id: Option<u128>, context: impl std::fmt::Display) -> Result<String> {
    id.map(|id| kind.encode(id))
        .ok_or_else(|| Error(format!("{context}: missing agent_id")))
}
fn register(kind: Tag, id: &str, used: &mut BTreeSet<String>) -> Result<u128> {
    let value = kind
        .decode(id)
        .ok_or_else(|| Error(format!("Invalid {kind:?} agent_id: {id}")))?;
    if !used.insert(id.to_owned()) {
        return Err(Error(format!("Duplicate agent_id: {id}")));
    }
    Ok(value)
}
fn wire_valid(a: Point, b: Point) -> bool {
    valid_point(a) && valid_point(b) && a != b && (a.x == b.x || a.y == b.y)
}
fn budget(components: usize, wires: usize, total: &mut usize) -> Result<()> {
    *total += components + wires;
    if components + wires > MAX_CIRCUIT_ITEMS || *total > MAX_ITEMS {
        return Err(Error("Project or circuit item budget exceeded".into()));
    }
    Ok(())
}
impl Native {
    fn check_schema(&self, version: u16) -> Result<()> {
        if self.format != FORMAT || self.version != version {
            return Err(Error("Unsupported native payload format or version".into()));
        }
        for part in self.circuits.iter().flat_map(|d| &d.components) {
            part.check_schema(version)?;
        }
        let libraries = version >= VERSION_V2;
        if self.circuit_libraries.is_some() != libraries
            || self.circuits.iter().any(|d| {
                d.visibility.is_some() != libraries || d.library_origin.is_some() != libraries
            })
        {
            return Err(Error(format!(
                "Library fields do not match native version {version}"
            )));
        }
        Ok(())
    }

    fn encode(project: &Project) -> Result<Self> {
        Self::encode_with(project, &mut Default::default())
    }
    fn encode_with(project: &Project, context: &mut slew_core::ValidationContext) -> Result<Self> {
        project.validate_with(context).map_err(Error)?;
        let version = if project.has_v4_primitives() {
            VERSION_V4
        } else if project.has_frames() {
            VERSION_V3
        } else if project.uses_v2_features() {
            VERSION_V2
        } else {
            VERSION_V1
        };
        let libraries = version >= VERSION_V2;
        context.at(None, None, "circuits");
        let names: BTreeMap<_, _> = project
            .circuits
            .iter()
            .map(|d| {
                Ok((
                    d.id,
                    identity(Tag::Circuit, d.circuit.agent_ids.circuit, &d.name)?,
                ))
            })
            .collect::<Result<_>>()?;
        let mut circuits = Vec::new();
        let mut used = BTreeSet::new();
        let mut total = 0;
        for (display_order, d) in project.circuits.iter().enumerate() {
            let c = &d.circuit;
            context.at(Some(d.id), None, "items");
            let count = c.components.len() + c.wires.len();
            if count > MAX_CIRCUIT_ITEMS {
                context.limit("items", count, MAX_CIRCUIT_ITEMS);
            } else if total + count > MAX_ITEMS {
                context.circuit = None;
                context.limit("items", total + count, MAX_ITEMS);
            }
            budget(c.components.len(), c.wires.len(), &mut total)?;
            register(Tag::Circuit, &names[&d.id], &mut used)?;
            let tag = |kind, id| {
                identity(
                    kind,
                    c.agent_ids.items.get(&id).copied(),
                    format_args!("{} item {id}", d.name),
                )
            };
            let mut components = vec![];
            for part in &c.components {
                context.at(Some(d.id), Some(part.id), "properties");
                let id = tag(Tag::Component, part.id)?;
                register(Tag::Component, &id, &mut used)?;
                component::validate(part).map_err(|e| Error(format!("{} {id}: {e}", d.name)))?;
                components.push(Part::encode(part, id, &names)?);
            }
            let mut wires = vec![];
            let mut segments = BTreeSet::new();
            for w in &c.wires {
                context.at(Some(d.id), Some(w.id), "wire");
                let agent_id = tag(Tag::Wire, w.id)?;
                register(Tag::Wire, &agent_id, &mut used)?;
                if !wire_valid(w.a, w.b) || !segments.insert((w.a.min(w.b), w.a.max(w.b))) {
                    return Err(Error(format!("{agent_id}: invalid or duplicate wire")));
                }
                wires.push(Segment {
                    agent_id,
                    from: w.a,
                    to: w.b,
                });
            }
            context.at(Some(d.id), None, "appearance");
            let appearance = c
                .appearance
                .as_ref()
                .map(|a| -> Result<_> {
                    let mut ports = a
                        .ports
                        .iter()
                        .map(|(&id, &at)| {
                            Ok(Binding {
                                pin: tag(Tag::Component, id)?,
                                at,
                            })
                        })
                        .collect::<Result<Vec<_>>>()?;
                    ports.sort_by(|a, b| a.pin.cmp(&b.pin));
                    Ok(Package {
                        anchor: a.anchor,
                        facing: a.facing,
                        ports,
                        shapes: a
                            .shapes
                            .iter()
                            .map(|s| Shape {
                                geometry: s.geometry.clone(),
                                paint: s.paint.clone(),
                            })
                            .collect(),
                    })
                })
                .transpose()?;
            context.field = "label";
            validate_label(&c.label)?;
            context.field = "library_origin";
            let origin = d
                .library_origin
                .as_ref()
                .map(|o| NativeOrigin::encode(o, |id| tag(Tag::Component, id)))
                .transpose()?;
            circuits.push(Definition {
                display_order,
                agent_id: names[&d.id].clone(),
                name: d.name.clone(),
                label: c.label.clone(),
                appearance,
                components,
                wires,
                visibility: libraries.then_some(d.visibility),
                library_origin: libraries.then_some(origin),
            });
        }
        circuits.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));
        Ok(Self {
            format: FORMAT.into(),
            version,
            main: names[&project.main].clone(),
            circuits,
            plugin_sources: project.plugin_sources.clone(),
            circuit_libraries: libraries.then(|| project.circuit_libraries.clone()),
        })
    }
    fn decode(self) -> Result<Project> {
        if self.circuits.is_empty() || self.circuits.len() > MAX_CIRCUITS {
            return Err(Error("Invalid number of circuits".into()));
        }
        let mut total = 0;
        let mut used = BTreeSet::new();
        let mut names = BTreeMap::new();
        let mut p = Project::single(&self.circuits[0].name, Circuit::default());
        let mut order = vec![None; self.circuits.len()];
        for (i, d) in self.circuits.iter().enumerate() {
            budget(d.components.len(), d.wires.len(), &mut total)?;
            register(Tag::Circuit, &d.agent_id, &mut used)?;
            let id = if i == 0 {
                p.main
            } else {
                p.add(d.name.clone()).map_err(Error)?
            };
            let slot = order
                .get_mut(d.display_order)
                .ok_or_else(|| Error(format!("{}: invalid display_order", d.agent_id)))?;
            if slot.replace(id).is_some() {
                return Err(Error(format!("{}: duplicate display_order", d.agent_id)));
            }
            names.insert(d.agent_id.clone(), id);
        }
        p.main = *names
            .get(&self.main)
            .ok_or_else(|| Error(format!("Unknown main circuit {}", self.main)))?;
        p.plugin_sources = self.plugin_sources;
        p.circuit_libraries = self.circuit_libraries.unwrap_or_default();
        for d in self.circuits {
            let definition = p.circuit_mut(names[&d.agent_id]).unwrap();
            definition.visibility = d.visibility.unwrap_or_default();
            let c = &mut definition.circuit;
            c.agent_ids.circuit = Tag::Circuit.decode(&d.agent_id);
            validate_label(&d.label)?;
            c.label = d.label;
            let mut pins = BTreeMap::new();
            for part in d.components {
                let tag = register(Tag::Component, &part.agent_id, &mut used)?;
                let id = part.agent_id.clone();
                let value = part
                    .decode(&names)
                    .and_then(|c| {
                        component::validate(&c)?;
                        Ok(c)
                    })
                    .map_err(|e| Error(format!("{} {id}: {e}", d.name)))?;
                let pin = value.kind == slew_core::Kind::Pin;
                let local = c.add_component(value);
                if pin {
                    pins.insert(id, local);
                }
                c.agent_ids.items.insert(local, tag);
            }
            definition.library_origin = d
                .library_origin
                .flatten()
                .map(|o| o.decode(&pins))
                .transpose()?;
            for w in d.wires {
                let tag = register(Tag::Wire, &w.agent_id, &mut used)?;
                if !wire_valid(w.from, w.to) {
                    return Err(Error(format!("{}: invalid wire coordinates", w.agent_id)));
                }
                let id = c.add_wire(w.from, w.to).expect("checked wire geometry");
                if c.agent_ids.items.insert(id, tag).is_some() {
                    return Err(Error(format!("{}: duplicate wire segment", w.agent_id)));
                }
            }
            if let Some(a) = d.appearance {
                let mut ports = BTreeMap::new();
                for b in a.ports {
                    let id = pins.get(&b.pin).ok_or_else(|| {
                        Error(format!("{}: unknown appearance pin {}", d.name, b.pin))
                    })?;
                    if ports.insert(*id, b.at).is_some() {
                        return Err(Error(format!("Duplicate appearance pin {}", b.pin)));
                    }
                }
                c.appearance = Some(Appearance {
                    anchor: a.anchor,
                    facing: a.facing,
                    ports,
                    shapes: a
                        .shapes
                        .into_iter()
                        .enumerate()
                        .map(|(i, s)| Artwork {
                            id: i as Id + 1,
                            geometry: s.geometry,
                            paint: s.paint,
                        })
                        .collect(),
                });
            }
        }
        let rank: BTreeMap<_, _> = order
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(rank, id)| (id, rank))
            .collect();
        p.circuits.sort_by_key(|d| rank[&d.id]);
        p.validate().map_err(Error)?;
        p.refresh_interfaces(false);
        Ok(p)
    }
}
fn validate_label(l: &CircuitLabel) -> Result<()> {
    if l.text.len() > 65536
        || l.font.family.is_empty()
        || l.font.family.len() > 256
        || l.font.size == 0
    {
        return Err(Error("Invalid circuit label/font".into()));
    }
    Ok(())
}
/// Explicit migration only. Desktop and CLI document opens use the binary reader.
pub fn parse_legacy_json(bytes: &[u8]) -> Result<Project> {
    if bytes.len() > MAX_BYTES {
        return Err(Error("Native project exceeds 8 MiB".into()));
    }
    if bytes.starts_with(MAGIC) {
        return Err(Error("Already a binary .lrs project".into()));
    }
    limits::check(bytes)?;
    let dto = serde_json::from_slice::<Native>(bytes)
        .map_err(|e| Error(format!("Invalid .lrs JSON: {e}")))?;
    dto.check_schema(VERSION_V1)?;
    dto.decode()
}
pub use cbor::{parse_native, serialize_native, serialize_native_with};

/// A bounded human-readable projection for diagnostics.
pub fn diagnostic_json(project: &Project) -> Result<Vec<u8>> {
    let mut out = limits::Output::default();
    serde_json::to_writer_pretty(&mut out, &Native::encode(project)?)
        .map_err(|e| Error(format!("Cannot write JSON diagnostic: {e}")))?;
    Ok(out.bytes)
}

mod identities;
pub use identities::IdentityAssignments;

/// Compare persistent identities and typed document fields independent of local IDs.
/// Legacy normalization may reorder or reverse segments with identical endpoints.
pub(super) fn verify_export(expected: &Project, reopened: &Project) -> Result<()> {
    let expected = Native::encode(expected)?;
    let actual = Native::encode(reopened)?;
    if expected.main != actual.main
        || expected.plugin_sources != actual.plugin_sources
        || expected.circuits.len() != actual.circuits.len()
    {
        return Err(Error(
            "Legacy export changes main, circuit list or plugin sources".into(),
        ));
    }
    let mut lost = vec![];
    for (e, a) in expected.circuits.iter().zip(actual.circuits.iter()) {
        if e.agent_id != a.agent_id
            || e.display_order != a.display_order
            || e.name != a.name
            || e.label != a.label
            || e.appearance != a.appearance
        {
            lost.push(format!("{} ({}) label or appearance", e.name, e.agent_id));
        }
        if e.components.len() != a.components.len() {
            lost.push(format!("{} component count", e.name));
        }
        for (left, right) in e.components.iter().zip(&a.components) {
            if left != right {
                lost.push(format!("{} component {}", e.name, left.agent_id));
            }
        }
        let segments = |c: &Definition| {
            c.wires
                .iter()
                .map(|w| (w.agent_id.clone(), (w.from.min(w.to), w.from.max(w.to))))
                .collect::<BTreeMap<_, _>>()
        };
        if segments(e) != segments(a) {
            lost.push(format!(
                "{} ({}) wire geometry or identities",
                e.name, e.agent_id
            ));
        }
    }
    if !lost.is_empty() {
        return Err(Error(format!(
            "Legacy export cannot represent: {}",
            lost.join(", ")
        )));
    }
    Ok(())
}
