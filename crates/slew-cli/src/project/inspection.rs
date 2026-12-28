//! Read-only projections of definition-local electrical topology.
use super::Session;
use crate::{Result, plugins};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Arithmetic, Bit, CircuitDefinition, Component, Id, Kind, PinPull, Plexer,
    PortRole, Project,
};
use slew_sim::{LogicalNet, ProjectSimulator, Topology, combinational::BoundaryReason};
use std::collections::{BTreeMap, BTreeSet};

impl Session {
    fn definitions(
        &self,
        circuit: Option<&Value>,
    ) -> Result<impl Iterator<Item = &CircuitDefinition>> {
        let id = circuit.map(|v| self.circuit_id(v)).transpose()?;
        Ok(self
            .project
            .circuits
            .iter()
            .filter(move |d| id.is_none_or(|id| id == d.id)))
    }

    pub fn netlist(&self, circuit: Option<&Value>) -> Result<Value> {
        let circuits: Vec<_> = self
            .definitions(circuit)?
            .map(|def| netlist(&self.project, def))
            .collect();
        Ok(json!({"circuits":circuits}))
    }

    pub fn metrics(&self, circuit: Option<&Value>) -> Result<Value> {
        let mut circuits = Vec::new();
        let mut totals = BTreeMap::<&str, u64>::new();
        for def in self.definitions(circuit)? {
            let mut item = json!(def.circuit.metrics());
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
        let mut report = json!({"totals":totals});
        report["circuits"] = Value::Array(circuits);
        Ok(report)
    }

    pub fn check(&self, circuit: Option<&Value>) -> Result<Value> {
        let definitions = self.definitions(circuit)?;
        let mut diagnostics = Vec::new();
        if let Err(message) = self.project.validate() {
            let invalid = self.project.circuits.iter().find_map(|def| {
                def.circuit.components.iter().find(|c|
                    matches!(c.kind, Kind::Subcircuit(id) if !self.project.can_instantiate(def.id,id))
                ).map(|c| (def, vec![c.id]))
            });
            if let Some((def, ids)) =
                invalid.or_else(|| self.project.circuits.first().map(|d| (d, vec![])))
            {
                diagnostics.push(finding(def, "error", "invalid_project", &ids, &message));
            }
            return Ok(report(diagnostics));
        }
        let (_, dependencies) = plugins::load_dependencies(
            &self.project,
            self.path.parent().expect("absolute project file"),
            self.wasm_cache.as_deref(),
        );
        let mut reported = BTreeSet::new();
        for def in definitions {
            if let Err(message) = ProjectSimulator::check_hierarchy(&self.project, def.id) {
                diagnostics.push(finding(def, "error", "hierarchy_limit", &[], &message));
            }
            for (index, dep) in dependencies
                .iter()
                .enumerate()
                .filter(|(_, d)| d["status"] == "missing")
            {
                let ids: Vec<_> = def
                    .circuit
                    .components
                    .iter()
                    .filter(|c| {
                        c.plugin
                            .as_ref()
                            .is_some_and(|p| dep["id"] == p.plugin && dep["version"] == p.version)
                    })
                    .map(|c| c.id)
                    .collect();
                if !ids.is_empty() {
                    diagnostics.push(plugin_error(def, dep, &ids));
                    reported.insert(index);
                }
            }
            check_nets(def, &mut diagnostics);
        }
        // Sources remain recorded after deleting the last instance.
        if circuit.is_none() {
            for (index, dep) in dependencies.iter().enumerate() {
                if dep["status"] == "missing" && !reported.contains(&index) {
                    diagnostics.push(plugin_error(self.project.main_circuit(), dep, &[]));
                }
            }
        }
        Ok(report(diagnostics))
    }
}

fn port_name(c: &Component, i: usize) -> String {
    match c.kind {
        Kind::Plugin => {
            return c.plugin.as_ref().expect("plugin port").tool.ports[i]
                .id
                .clone();
        }
        Kind::Subcircuit(_) => {
            let p = &c.interface.ports[i];
            return if p.label.is_empty() {
                format!("pin_{}", p.pin)
            } else {
                p.label.clone()
            };
        }
        Kind::Ram | Kind::Rom => {
            return format!("{:?}", c.memory_logic().unwrap().port(i).unwrap().role);
        }
        Kind::Plexer(_) => return format!("{:?}", c.plexer_logic().unwrap().port(i).unwrap().role),
        Kind::Latch(_) => return format!("{:?}", c.latch_terminals()[i].0),
        Kind::Register => ["Q", "D", "Clock", "Enable", "Select", "Preset", "Clear"][i],
        Kind::ShiftRegister => ["Q", "D", "Clock", "Mode", "Clear"][i],
        Kind::Counter => [
            "Q",
            "D",
            "Clock",
            "Load",
            if c.sequential.counter_old {
                "Count"
            } else {
                "Reverse"
            },
            "Carry",
            "Preset",
            "Clear",
            "Enable",
        ][i],
        Kind::ControlledBuffer | Kind::ControlledInverter => ["Out", "In", "Enable"][i],
        Kind::Arithmetic(Arithmetic::Adder) => ["Sum", "A", "B", "CarryIn", "CarryOut"][i],
        Kind::Arithmetic(Arithmetic::Subtractor) => {
            ["Difference", "A", "B", "BorrowIn", "BorrowOut"][i]
        }
        Kind::Splitter if i == 0 => "Combined",
        Kind::Splitter => return format!("Branch{}", i - 1),
        Kind::Clock => "Clock",
        Kind::Tunnel => "Tunnel",
        Kind::PullResistor => "Pull",
        _ if i == 0 && c.drives_port(i) => "Out",
        _ if c.drives_port(i) => return format!("Out{i}"),
        _ if i == 0 => "In",
        _ => return format!("In{i}"),
    }
    .into()
}

type Components<'a> = BTreeMap<Id, &'a Component>;

fn widths(net: &LogicalNet<'_>, components: &Components<'_>) -> BTreeSet<u8> {
    net.ports
        .iter()
        .filter_map(|&(id, i)| components[&id].port_width(i))
        .filter(|w| *w > 0)
        .collect()
}

fn netlist(project: &Project, def: &CircuitDefinition) -> Value {
    let ids = &def.circuit.agent_ids;
    let agent = |id| AgentIdKind::Component.encode(ids.items[&id]);
    let mut interface = vec![];
    let mut clocks = vec![];
    let mut children = vec![];
    let mut components = BTreeMap::new();
    for c in &def.circuit.components {
        components.insert(c.id, c);
        match c.kind {
            Kind::Pin => interface.push(json!({"id":c.id,"agent_id":agent(c.id),"label":c.label,"bits":c.bits,"output":c.output,"three_state":c.pin.three_state})),
            Kind::Clock => clocks.push(json!({"id":c.id,"label":c.label,"high_ticks":c.sequential.high_ticks,"low_ticks":c.sequential.low_ticks})),
            Kind::Subcircuit(id) => children.push(json!({"instance_id":c.id,"agent_id":agent(c.id),"label":c.label,"target_circuit_id":id,"target_circuit_name":project.circuit(id).map(|d|&d.name)})),
            _ => {}
        }
    }
    let mut nets = vec![];
    for (id, net) in Topology::new(&def.circuit).nets().enumerate() {
        if net.ports.is_empty() {
            continue;
        }
        let mut tunnels = BTreeSet::new();
        let mut split = false;
        let mut endpoints = vec![];
        for &(id, i) in net.ports {
            let c = components[&id];
            if c.kind == Kind::Tunnel && !c.label.is_empty() {
                tunnels.insert(&c.label);
            }
            split |= c.kind == Kind::Splitter;
            endpoints.push(
                json!({"component_id":id,"agent_id":agent(id),"kind":c.kind.name(),"label":c.label,
                "port_index":i,"port_name":port_name(c,i),"routing_port":c.port_name(i),
                "role":c.port_role(i),"side":c.port_side(i),
                "bits":c.port_width(i).map(usize::from).unwrap_or(net.bit_ids.len())}),
            );
        }
        let mut data = json!({"net_id":id,"tunnels":tunnels,"endpoints":endpoints});
        if net.mismatch {
            data["widths"] = json!(widths(&net, &components));
        } else {
            data["bits"] = net.bit_ids.len().into();
            if split {
                data["bit_ids"] = json!(net.bit_ids);
            }
        }
        nets.push(data);
    }
    json!({"id":def.id,"agent_id":ids.circuit.map(|id|AgentIdKind::Circuit.encode(id)),"name":def.name,"is_main":def.id==project.main,
            "interface":interface,"clocks":clocks,"subcircuits":children,"nets":nets})
}

fn finding(
    def: &CircuitDefinition,
    severity: &str,
    code: &str,
    ids: &[Id],
    message: &str,
) -> Value {
    json!({"severity":severity,"code":code,"circuit_id":def.id,"circuit_name":def.name,"components":ids,"message":message})
}

fn plugin_error(def: &CircuitDefinition, dep: &Value, ids: &[Id]) -> Value {
    finding(
        def,
        "error",
        "plugin_unavailable",
        ids,
        &format!(
            "{} {}: {}",
            dep["id"],
            dep["version"],
            dep["error"].as_str().unwrap_or_default()
        ),
    )
}

fn report(diagnostics: Vec<Value>) -> Value {
    let errors = diagnostics
        .iter()
        .filter(|d| d["severity"] == "error")
        .count();
    json!({"ok":errors==0,"summary":{"errors":errors,"warnings":diagnostics.len()-errors},"diagnostics":diagnostics})
}

// Drivers that can deliberately release a line. Plugin internals are opaque.
fn releases(c: &Component, i: usize) -> bool {
    match c.kind {
        Kind::ControlledBuffer
        | Kind::ControlledInverter
        | Kind::Transistor
        | Kind::TransmissionGate
        | Kind::Rom
        | Kind::Register
        | Kind::PlaRom => true,
        Kind::Ram => !c.memory_logic().unwrap().separate() || !c.memory.simple,
        Kind::Pin => c.pin.three_state && c.pin.pull == PinPull::None,
        Kind::Plexer(Plexer::PriorityEncoder) => {
            i == 0 && (!c.plexing.disabled_zero || !c.plexing.no_input_zero)
        }
        Kind::Plexer(kind) => {
            (c.plexing.enable && !c.plexing.disabled_zero)
                || (matches!(kind, Plexer::Decoder | Plexer::Demultiplexer)
                    && c.plexing.three_state)
        }
        _ => false,
    }
}

fn check_nets(def: &CircuitDefinition, diagnostics: &mut Vec<Value>) {
    let topology = Topology::new(&def.circuit);
    let components: Components = def.circuit.components.iter().map(|c| (c.id, c)).collect();
    let mut seen = BTreeSet::new();
    for (id, net) in topology.nets().enumerate() {
        if net.mismatch {
            let ids: BTreeSet<_> = net.ports.iter().map(|p| p.0).collect();
            let mut d = finding(
                def,
                "error",
                "width_mismatch",
                &ids.into_iter().collect::<Vec<_>>(),
                "Connected ports have incompatible widths.",
            );
            d["bits"] = json!(widths(&net, &components));
            d["net_id"] = id.into();
            diagnostics.push(d);
            continue;
        }
        let mut floating = vec![];
        let mut conflicts = BTreeSet::new();
        let mut unpulled = BTreeSet::new();
        for (bit, &alias) in net.bit_ids.iter().enumerate() {
            let pulled = net.pull(bit) != Bit::Unknown;
            if !pulled && net.drivers(bit).next().is_none() {
                floating.push(bit);
            }
            // Report driver risks only once for a bit shared across splitter branches.
            if !seen.insert(alias) {
                continue;
            }
            let (conditional, always): (Vec<_>, Vec<_>) = net
                .drivers(bit)
                .partition(|&(id, i, _)| releases(components[&id], i));
            if always.len() > 1 {
                conflicts.extend(always.into_iter().map(|p| p.0));
            } else if !pulled && always.is_empty() {
                unpulled.extend(conditional.into_iter().map(|p| p.0));
            }
        }
        for (ids, severity, code, message) in [
            (
                conflicts,
                "error",
                "multiple_drivers",
                "Multiple continuously driven outputs share a bit.",
            ),
            (
                unpulled,
                "warning",
                "unpulled_tri_state",
                "All drivers can release a bit with no pull resistor.",
            ),
        ] {
            if !ids.is_empty() {
                let mut d = finding(
                    def,
                    severity,
                    code,
                    &ids.into_iter().collect::<Vec<_>>(),
                    message,
                );
                d["net_id"] = id.into();
                diagnostics.push(d);
            }
        }
        if !floating.is_empty() {
            for &(cid, i) in net.ports {
                let c = components[&cid];
                if c.port_role(i) == Some(PortRole::Input) && c.kind != Kind::Probe {
                    let mut d = finding(
                        def,
                        "warning",
                        "floating_input",
                        &[cid],
                        "Input has undriven bits with no pull resistor.",
                    );
                    d["port"] = i.into();
                    d["bits"] = json!(floating);
                    d["net_id"] = id.into();
                    diagnostics.push(d);
                }
            }
        }
    }
    let feedback: Vec<_> = topology
        .combinational_analysis()
        .boundaries
        .into_iter()
        .filter(|b| b.reason == BoundaryReason::Feedback)
        .map(|b| b.component)
        .collect();
    if !feedback.is_empty() {
        diagnostics.push(finding(
            def,
            "warning",
            "combinational_feedback",
            &feedback,
            "Possible combinational feedback within this circuit.",
        ));
    }
}
