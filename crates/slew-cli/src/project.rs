//! Project sessions and projections of their circuit-scoped item identities.
mod appearance;
mod builtins;
mod cache;
pub(crate) mod catalog;
mod checkpoint;
mod edit;
pub(crate) mod geometry;
mod ids;
pub(crate) mod inspection;
mod instances;
mod memory;
pub(crate) mod patch;
mod pla;
mod properties;
pub(crate) mod reference;
mod save;
mod schema;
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
    pub path: PathBuf,
    pub wasm_cache: Option<PathBuf>,
    revision: u64,
    dirty: bool,
    sha256: Option<String>,
    id_seed: Option<String>,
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
    fn check_editable(&self, expected: Option<&str>) -> Result<()> {
        if self.partial {
            let mut e = Error::new(
                "partial_project",
                "This import reported omissions. Patching and saving are disabled.",
            );
            e.details["warnings"] = json!(self.warnings);
            return Err(e);
        }
        if let Some(hash) = expected {
            save::validate_hash(hash)?;
            if !self
                .sha256
                .as_deref()
                .is_some_and(|sha| sha.eq_ignore_ascii_case(hash))
            {
                return Err(Error::new(
                    "conflict",
                    "Expected SHA-256 differs from the session source.",
                ));
            }
        }
        Ok(())
    }
    pub fn summary(&self, id: &str) -> Value {
        let mut summary = json!({"session_id":id,"path":self.path,"source_sha256":self.sha256,"schema":1,"main":self.project.main,"partial":self.partial,"warnings":self.warnings});
        if self.sha256.is_none() {
            summary["saved"] = false.into();
        }
        if let Some(seed) = &self.id_seed {
            summary["id_seed"] = json!(seed);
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
        fields: Option<&[String]>,
    ) -> Result<Value> {
        let selected = selector.map(|v| self.circuit_id(v)).transpose()?;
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
            "plugin_sources",
        ];
        if let Some(field) = fields
            .into_iter()
            .flatten()
            .find(|key| !identity.contains(&key.as_str()) && !allowed.contains(&key.as_str()))
        {
            return Err(Error::invalid(format!("Unknown snapshot field {field}.")));
        }
        let wants = |field: &str| fields.is_none_or(|keys| keys.iter().any(|k| k == field));
        let mut result = self.summary(id);
        result["revision"] = self.revision.into();
        result["dirty"] = self.dirty.into();
        result["saved"] = self.sha256.is_some().into();
        let mut circuits = Vec::with_capacity(self.project.circuits.len());
        let mut manifests = instances::Manifests::new(&self.path, self.wasm_cache.as_deref());
        for def in self
            .project
            .circuits
            .iter()
            .filter(|d| selected.is_none_or(|s| s == d.id))
        {
            let ids = &def.circuit.agent_ids;
            let components: Vec<_> = def
                .circuit
                .components
                .iter()
                .filter(|_| wants("components"))
                .map(|c| {
                    let mut data = component(c)?;
                    data["agent_id"] = AgentIdKind::Component.encode(ids.items[&c.id]).into();
                    if let Some(plugin) = &c.plugin {
                        manifests.describe(&self.project, plugin, &mut data);
                    }
                    Ok(data)
                })
                .collect::<Result<_>>()?;
            let wires: Vec<_> = def
                .circuit
                .wires
                .iter()
                .filter(|_| wants("wires"))
                .map(|wire| wire_summary(wire, ids))
                .collect();
            let interface = def.interface();
            let label = &def.circuit.label;
            let mut circuit = json!({
                "id": def.id, "agent_id":AgentIdKind::Circuit.encode(ids.circuit.expect("assigned by the session")), "name": def.name, "main": def.id == self.project.main,
                "label": {"text": label.text, "up": label.up.name(), "font": label.font, "color": label.color},
                "custom_appearance":def.circuit.appearance.is_some(),
                "components": components, "wires": wires, "interface_ports": interface_ports(&interface)
            });
            appearance::describe(&interface, &mut circuit);
            circuit
                .as_object_mut()
                .unwrap()
                .retain(|key, _| identity.contains(&key.as_str()) || wants(key));
            circuits.push(circuit);
        }
        result["circuits"] = circuits.into();
        if wants("plugin_sources") {
            result["plugin_sources"] = json!(self.project.plugin_sources);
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
fn component(c: &Component) -> Result<Value> {
    let mut data = json!({"id":c.id,"kind":c.kind.name(),"position":point(c.position),"facing":c.facing.name(),"facing_key":c.facing,"bits":c.bits});
    if !c.kind.is_terminal() {
        data["font"] = json!(c.font);
        if c.kind != Kind::Joystick {
            data["label"] = json!(c.label);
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
        let catalog = catalog::catalog();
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
