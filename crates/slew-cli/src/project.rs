//! Project sessions and projections of their circuit-scoped item identities.
mod appearance;
mod builtins;
mod cache;
pub(crate) mod catalog;
mod checkpoint;
mod edit;
pub(crate) mod geometry;
mod guard;
pub use guard::Guard;
mod ids;
pub(crate) mod inspection;
mod instances;
mod journal;
mod libraries;
mod memory;
pub(crate) mod patch;
mod pla;
mod properties;
pub(crate) mod reference;
mod save;
mod schema;
pub(crate) mod scope;
use crate::{Error, Result, digest, io};
pub(crate) use cache::{Cache, Compilation};
pub(crate) use checkpoint::ForkSeed;
use serde_json::{Value, json};
use slew_core::{AgentIdKind, Component, Interface, InterfacePort, Kind, Point, Project};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) struct Session {
    pub project: Arc<Project>,
    pub(crate) source: Arc<crate::memory::MemoryLease>,
    checkpoints: checkpoint::Checkpoints,
    document_checkpoints: checkpoint::DocumentCheckpoints,
    pub path: PathBuf,
    pub wasm: crate::plugins::Host,
    revision: u64,
    dirty: bool,
    sha256: Option<String>,
    id_seed: Option<String>,
    seed_direction_case: crate::SeedDirectionCase,
    warnings: Vec<String>,
    pub(crate) partial: bool,
    issued: ids::Issued,
    pub simulation: Option<crate::simulation::Runtime>,
}

impl Session {
    pub fn circuit_id(&self, selector: &Value) -> Result<slew_core::Id> {
        circuit_id(&self.project, selector)
    }
}
fn circuit_id(project: &Project, selector: &Value) -> Result<slew_core::Id> {
    let tag = selector
        .as_str()
        .and_then(|s| AgentIdKind::Circuit.decode(s));
    let mut matches = project.circuits.iter().filter(|def| {
        selector.as_u64() == Some(def.id)
            || selector.as_str() == Some(def.name.as_str())
            || (tag.is_some() && tag == def.circuit.agent_ids.circuit)
    });
    let def = matches.next().ok_or_else(|| {
        Error::new(
            "invalid_circuit",
            "Expected a circuit ID, circuit agent_id or exact circuit name.",
        )
    })?;
    if matches.next().is_some() {
        return Err(Error::new(
            "ambiguous_target",
            "Ambiguous circuit. Use a numeric ID.",
        ));
    }
    Ok(def.id)
}

impl Session {
    pub fn summary(&self, id: &str) -> Value {
        let mut summary = json!({"session_id":id,"path":self.path,"schema":1,"main":self.project.main,"partial":self.partial,"warnings":self.warnings});
        self.metadata(&mut summary);
        if let Some(seed) = &self.id_seed {
            summary["id_seed"] = json!(seed);
            summary["seed_direction_case"] = json!(self.seed_direction_case);
        }
        summary
    }
    fn next_revision(&self) -> Result<u64> {
        self.revision
            .checked_add(1)
            .ok_or_else(|| Error::new("conflict", "Session revision exhausted."))
    }
    pub fn snapshot(
        &self,
        id: &str,
        selector: Option<&Value>,
        query: &scope::SnapshotQuery,
    ) -> Result<Value> {
        let selected = selector.map(|v| self.circuit_id(v)).transpose()?;
        let fields = query.fields.as_deref();
        let filter = query.filter(&self.project, selected)?;
        let summary = query.detail == scope::SnapshotDetail::Summary;
        let counts = summary || filter.active();
        let identity = ["id", "agent_id", "name", "main"];
        let allowed = [
            "label",
            "custom_appearance",
            "components",
            "wires",
            "interface_ports",
            "interface_bounds",
            "interface_size",
            "appearance",
            "artwork",
            "plugin_sources",
            "dependencies",
            "libraries",
        ];
        if let Some(field) = fields
            .into_iter()
            .flatten()
            .find(|key| !identity.contains(&key.as_str()) && !allowed.contains(&key.as_str()))
        {
            return Err(Error::invalid(format!("Unknown snapshot field {field}.")));
        }
        let wants = |field: &str| fields.is_none_or(|keys| keys.iter().any(|k| k == field));
        let libraries = self.project.uses_v2_features() || (fields.is_some() && wants("libraries"));
        let artwork = fields.is_some() && wants("artwork");
        let mut result = self.summary(id);
        let mut circuits = Vec::with_capacity(self.project.circuits.len());
        let mut manifests = instances::Manifests::new(&self.path, &self.wasm);
        for def in self
            .project
            .circuits
            .iter()
            .filter(|d| selected.is_none_or(|s| s == d.id))
        {
            let ids = &def.circuit.agent_ids;
            let mut components = Vec::new();
            let mut matched_components = 0;
            let show_components = wants("components");
            for c in def
                .circuit
                .components
                .iter()
                .filter(|c| filter.component(c))
            {
                matched_components += 1;
                if show_components {
                    let mut data = match query.detail {
                        scope::SnapshotDetail::Summary => component_summary(c, false),
                        scope::SnapshotDetail::Topology => component_summary(c, true),
                        scope::SnapshotDetail::Full => component(c)?,
                    };
                    data["agent_id"] = AgentIdKind::Component.encode(ids.items[&c.id]).into();
                    if query.detail == scope::SnapshotDetail::Full
                        && let Some(plugin) = &c.plugin
                    {
                        manifests.describe(&self.project, plugin, &mut data);
                    }
                    components.push(data);
                }
            }
            let mut wires = Vec::new();
            let mut matched_wires = 0;
            let show_wires = wants("wires");
            for (index, wire) in def.circuit.wires.iter().enumerate() {
                if filter.wire(index, wire) {
                    matched_wires += 1;
                    if show_wires {
                        wires.push(wire_summary(wire, ids));
                    }
                }
            }
            let interface = def.interface();
            let label = &def.circuit.label;
            let mut circuit = json!({
                "id": def.id, "agent_id":AgentIdKind::Circuit.encode(ids.circuit.expect("assigned by the session")), "name": def.name, "main": def.id == self.project.main,
                "label": {"text": label.text, "up": label.up, "font": label.font, "color": label.color},
                "custom_appearance":def.circuit.appearance.is_some(),
                "components": components, "wires": wires, "interface_ports": interface_ports(&interface)
            });
            circuit["interface_bounds"] = json!([point(interface.min), point(interface.max)]);
            circuit["interface_size"] = json!(point(interface.max - interface.min));
            if wants("appearance") || artwork {
                circuit["appearance"] = appearance::describe(def, &interface, artwork)?;
            }
            circuit.as_object_mut().unwrap().retain(|key, _| {
                identity.contains(&key.as_str()) || wants(key) || (key == "appearance" && artwork)
            });
            if libraries {
                circuit["visibility"] = json!(def.visibility);
                circuit["library_origin"] = json!(def.library_origin);
            }
            if counts {
                circuit["total_components"] = def.circuit.components.len().into();
                circuit["total_wires"] = def.circuit.wires.len().into();
                circuit["matched_components"] = matched_components.into();
                circuit["matched_wires"] = matched_wires.into();
            }
            circuits.push(circuit);
        }
        result["circuits"] = circuits.into();
        if libraries {
            result["circuit_libraries"] = json!(self.project.circuit_libraries);
        }
        if wants("plugin_sources") {
            result["plugin_sources"] = json!(self.project.plugin_sources);
        }
        if fields.is_some() && wants("dependencies") {
            result["dependencies"] = crate::plugins::inventory(
                &self.project,
                self.path.parent().expect("absolute project file"),
                &self.wasm,
            )
            .into();
        }
        Ok(result)
    }
}

// Custom appearance ports, for example, bind pins by coordinates in .circ, even though
// they have independent IDs in memory. Never commit a result that the reader would omit.
fn saveable(project: &Project, path: &Path) -> Result<Vec<u8>> {
    if slew_file::ProjectFormat::binding(path) == slew_file::ProjectFormat::Lrs {
        return slew_file::serialize_native(project).map_err(|e| Error::new("invalid_project", e));
    }
    let xml = slew_file::serialize(project).map_err(|e| Error::new("invalid_project", e))?;
    let reopened = slew_file::parse(&xml).map_err(|e| Error::new("invalid_project", e))?;
    if !reopened.warnings.is_empty() {
        let mut error = Error::new(
            "invalid_project",
            "Edited project would reopen with import warnings.",
        );
        error.details["warnings"] = json!(reopened.warnings);
        return Err(error);
    }
    Ok(xml.into_bytes())
}

fn wire_summary(wire: &slew_core::Wire, ids: &slew_core::AgentIds) -> Value {
    json!({
        "id":wire.id, "agent_id":AgentIdKind::Wire.encode(ids.items[&wire.id]), "from":point(wire.a), "to":point(wire.b)
    })
}

fn point(p: Point) -> [i32; 2] {
    [p.x, p.y]
}
fn interface_ports(interface: &Interface) -> Value {
    interface.ports.iter().map(interface_port).collect()
}
fn interface_port(port: &InterfacePort) -> Value {
    json!({"pin":port.pin, "label":port.label, "bits":port.bits, "output":port.output, "offset":point(port.offset)})
}
fn component_identity(c: &Component) -> Value {
    let mut data = json!({"id":c.id,"kind":c.kind.name(),"position":point(c.position),"facing":c.facing,"bits":c.bits});
    if !c.kind.is_terminal() && c.kind != Kind::Joystick {
        data["label"] = json!(c.label);
    }
    data
}

fn component_summary(c: &Component, topology: bool) -> Value {
    let mut data = component_identity(c);
    let (min, max) = c.grid_bounds();
    data["bounds"] = json!([point(min), point(max)]);
    if topology {
        let (a, b) = geometry::visual_bounds((min, max), c.label_bounds());
        data["visual_bounds"] = json!([point(a), point(b)]);
        data["ports"] = geometry::ports(c, "position");
    }
    if let Kind::Subcircuit(id) = c.kind {
        data["circuit_id"] = id.into();
    }
    if let Some(plugin) = &c.plugin {
        data["plugin"] = json!({"id":plugin.plugin,"version":plugin.version,"tool":plugin.tool.id});
    }
    data
}

fn component(c: &Component) -> Result<Value> {
    let mut data = component_identity(c);
    if !c.kind.is_terminal() {
        data["font"] = json!(c.font);
        if c.kind != Kind::Joystick {
            data["color"] = json!([c.color[0], c.color[1], c.color[2], c.color_alpha]);
        }
    }
    geometry::placed(c, &mut data);
    properties::describe(c, &mut data);
    if c.kind == Kind::Rom {
        data["contents"] = memory::snapshot(c)?;
    }
    if let Some(plugin) = &c.plugin {
        data["plugin"] = json!({"id":plugin.plugin,"version":plugin.version,"tool":plugin.tool.id,"name":plugin.tool.name,"properties":plugin.properties});
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slew_core::{Gate, Kind, Parity, ParityOutput, PinPull, Radix};

    fn component(c: &Component) -> Value {
        super::component(c).unwrap()
    }

    #[test]
    fn plugin_catalog_entry_requires_a_module_for_dynamic_fields() {
        let kind = Kind::Plugin;
        let catalog = catalog::catalog(None, false).unwrap();
        let snapshot = component(&Component::new(kind, Point::ZERO));
        assert_eq!(snapshot["patchable_properties"], json!([]));
        assert_eq!(snapshot["property_types"], json!({}));
        let entry = catalog["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["name"] == kind.name())
            .unwrap();
        assert_eq!(entry["addable"], false);
        assert_eq!(entry["editable"], true);
        assert_eq!(entry["requires_plugin_source"], true);
        assert_eq!(entry["properties"], json!({}));
        assert_eq!(snapshot["property_schema"], entry["properties"]);
        assert_eq!(
            edit::require_supported(kind).unwrap_err().code,
            "unsupported_component"
        );
    }

    #[test]
    fn snapshot_reads_the_component_model_and_identifies_writable_fields() {
        let mut pin = Component::new(Kind::Pin, Point::new(30, 70));
        pin.pin.three_state = true;
        pin.pin.pull = PinPull::Down;
        pin.bits = 8;
        let p = component(&pin);
        assert_eq!(p["three_state"], true);
        assert_eq!(p["bounds"], json!([[-10, 54], [30, 86]]));
        assert_eq!(p["pull"], "down");
        assert_eq!(
            p["ports"][0],
            json!({"index":0,"name":"io","bits":8,"position":[30,70],"role":"output","side":"east"})
        );
        let mut gate = Component::new(Kind::Gate(Gate::Xor), Point::ZERO);
        gate.gate_options.negated = 2;
        gate.gate_options.xor_odd = true;
        assert_eq!(component(&gate)["xor_odd"], true);
        assert_eq!(component(&gate)["negation_mask"], 2);
        let mut parity = Component::new(Kind::Parity(Parity::Odd), Point::ZERO);
        parity.parity.output = ParityOutput::FloatingOne;
        assert_eq!(component(&parity)["output"], "floating/1");
        let mut probe = Component::new(Kind::Probe, Point::ZERO);
        probe.radix = Radix::Hex;
        assert_eq!(component(&probe)["radix"], "hex");
        assert!(component(&probe)["ports"][0]["bits"].is_null());
        let splitter = Component::new(Kind::Splitter, Point::ZERO);
        assert_eq!(component(&splitter)["mapping"], json!([0, 1, 2, 3]));
        assert_eq!(
            component(&Component::new(Kind::Plugin, Point::ZERO))["patchable_properties"],
            json!([])
        );
    }
}
