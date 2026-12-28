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

mod labels;

pub(crate) struct Inspection<'a> {
    project: &'a Project,
    session: &'a Session,
}

impl Session {
    pub fn inspecting(&self) -> Inspection<'_> {
        self.inspect_project(&self.project)
    }
    pub(super) fn inspect_project<'a>(&'a self, project: &'a Project) -> Inspection<'a> {
        Inspection {
            project,
            session: self,
        }
    }
}

impl Inspection<'_> {
    fn definitions(
        &self,
        circuit: Option<&Value>,
    ) -> Result<impl Iterator<Item = &CircuitDefinition>> {
        let id = circuit
            .map(|v| super::circuit_id(self.project, v))
            .transpose()?;
        Ok(self
            .project
            .circuits
            .iter()
            .filter(move |d| id.is_none_or(|id| id == d.id)))
    }

    pub fn netlist(
        &self,
        circuit: Option<&Value>,
        include_wires: bool,
        include_bits: bool,
    ) -> Result<Value> {
        let circuits: Vec<_> = self
            .definitions(circuit)?
            .map(|def| netlist(self.project, def, include_wires, include_bits))
            .collect();
        Ok(json!({"circuits":circuits}))
    }

    pub fn metrics(
        &self,
        circuit: Option<&Value>,
        labels: Option<&str>,
        nets: Option<&str>,
        sort: Option<&str>,
    ) -> Result<Value> {
        if !matches!(labels, None | Some("estimated"))
            || !matches!(nets, None | Some("top10" | "all"))
            || !matches!(sort, None | Some("span" | "wire_length"))
        {
            return Err(crate::Error::invalid(
                "Use labels=estimated, nets=top10 or all, sort=span or wire_length.",
            ));
        }
        let mut circuits = Vec::new();
        let mut totals = BTreeMap::<&str, u64>::new();
        for def in self.definitions(circuit)? {
            let mut item = labels::metrics(
                &def.circuit,
                labels.is_some(),
                nets.is_some() || sort.is_some(),
                nets == Some("all"),
                sort == Some("wire_length"),
            );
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

    pub fn check(&self, circuit: Option<&Value>, detail: Option<&str>) -> Result<Value> {
        if !matches!(detail, None | Some("ports" | "cycles" | "all")) {
            return Err(crate::Error::invalid("Use detail=ports, cycles or all."));
        }
        let definitions = self.definitions(circuit)?;
        let mut diagnostics = Vec::new();
        let mut cycles = matches!(detail, Some("cycles" | "all")).then(Cycles::default);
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
            self.project,
            self.session.path.parent().expect("absolute project file"),
            self.session.wasm_cache.as_deref(),
        );
        let mut reported = BTreeSet::new();
        for def in definitions {
            if let Err(message) = ProjectSimulator::check_hierarchy(self.project, def.id) {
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
            check_nets(
                def,
                &mut diagnostics,
                matches!(detail, Some("ports" | "all")),
                cycles.as_mut(),
            );
        }
        // Sources remain recorded after deleting the last instance.
        if circuit.is_none() {
            for (index, dep) in dependencies.iter().enumerate() {
                if dep["status"] == "missing" && !reported.contains(&index) {
                    diagnostics.push(plugin_error(self.project.main_circuit(), dep, &[]));
                }
            }
        }
        let mut result = report(diagnostics);
        if let Some(cycles) = cycles {
            result["cycles"] = cycles.paths.into();
            result["boundaries"] = cycles.boundaries.into();
            result["coverage_gaps"] = cycles.gaps.into();
            result["analysis"] = "conservative_local_dependencies".into();
        }
        Ok(result)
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

fn netlist(
    project: &Project,
    def: &CircuitDefinition,
    include_wires: bool,
    include_bits: bool,
) -> Value {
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
    let topology = Topology::new(&def.circuit);
    let mut aliases = BTreeMap::<usize, Vec<Value>>::new();
    let wires: BTreeMap<_, _> = def
        .circuit
        .wires
        .iter()
        .filter(|_| include_wires)
        .map(|w| (w.id, w))
        .collect();
    for (id, net) in topology.nets().enumerate() {
        if !include_wires && net.ports.is_empty() {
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
        if include_wires {
            data["wires"] = net
                .wires
                .iter()
                .map(|w| super::wire_summary(wires[w], ids))
                .collect();
        }
        if include_bits && !net.mismatch {
            data["bit_ids"] = json!(net.bit_ids);
            for (bit, &alias) in net.bit_ids.iter().enumerate() {
                aliases
                    .entry(alias)
                    .or_default()
                    .push(json!({"net_id":id,"bit":bit}));
            }
        }
        nets.push(data);
    }
    let mut result = json!({"id":def.id,"agent_id":ids.circuit.map(|id|AgentIdKind::Circuit.encode(id)),"name":def.name,"is_main":def.id==project.main,
            "interface":interface,"clocks":clocks,"subcircuits":children,"nets":nets});
    if include_wires || include_bits {
        result["scope"] =
            json!({"circuit_id":def.id,"ids":"definition_local","bit_order":"lsb_first"});
    }
    if include_bits {
        result["aliases"] = aliases
            .into_iter()
            .filter(|(_, members)| members.len() > 1)
            .map(|(bit_id, members)| json!({"bit_id":bit_id,"members":members}))
            .collect();
    }
    result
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
fn releases(c: &Component, i: usize) -> Option<bool> {
    Some(match c.kind {
        Kind::Parity(_) => c.parity.output != slew_core::ParityOutput::Normal,
        Kind::Plugin => return None,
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
    })
}

#[derive(Default)]
struct Contacts {
    pulls: Vec<(Id, usize, usize, slew_core::Pull)>,
    sinks: Vec<(Id, usize, usize)>,
    ports: BTreeSet<(Id, usize)>,
}

impl Contacts {
    fn opposing(&self) -> bool {
        use slew_core::Pull;
        [Pull::Zero, Pull::One]
            .into_iter()
            .all(|v| self.pulls.iter().any(|p| p.3 == v))
    }
}

struct Evidence<'a> {
    def: &'a CircuitDefinition,
    components: Components<'a>,
    contacts: BTreeMap<usize, Contacts>,
    detailed: bool,
}

impl Evidence<'_> {
    fn attach(&self, d: &mut Value, net: &LogicalNet<'_>, bits: &[usize]) {
        if !self.detailed {
            return;
        }
        let mut endpoints: BTreeSet<_> = net.ports.iter().copied().collect();
        let mut aliases = vec![];
        for &bit in bits {
            let alias = net.bit_ids[bit];
            let contacts = &self.contacts[&alias];
            endpoints.extend(&contacts.ports);
            let drivers: Vec<_> = net
                .drivers(bit)
                .map(|(id, port, source_bit)| {
                    json!({"component_id":id,"port_index":port,"source_bit":source_bit,
                    "can_release":releases(self.components[&id],port)})
                })
                .collect();
            let pulls:Vec<_>=contacts.pulls.iter().map(|&(id,port,bit,pull)| json!({"component_id":id,"port_index":port,"bit":bit,"value":pull})).collect();
            let sinks: Vec<_> = contacts
                .sinks
                .iter()
                .map(|&(id, port, bit)| json!({"component_id":id,"port_index":port,"bit":bit}))
                .collect();
            aliases.push(json!({"bit_index":bit,"bit_id":alias,"drivers":drivers,"pulls":pulls,"sinks":sinks}));
        }
        d["aliases"] = aliases.into();
        d["bit_indices"] = json!(bits);
        d["widths"] = json!(widths(net, &self.components));
        d["endpoints"]=endpoints.into_iter().map(|(id,i)| {
            let c=self.components[&id];
            json!({"circuit_id":self.def.id,"component_id":id,"agent_id":self.def.circuit.agent_ids.items.get(&id).map(|&tag|AgentIdKind::Component.encode(tag)),
            "label":c.label,"port_index":i,"port_name":port_name(c,i),"routing_port":c.port_name(i),
            "position":super::point(c.ports()[i]),"declared_width":c.port_width(i)})
        }).collect();
    }
}

#[derive(Default)]
struct Risk {
    components: BTreeSet<Id>,
    bits: Vec<usize>,
}

impl Risk {
    fn add(&mut self, bit: usize, ids: impl Iterator<Item = Id>) {
        self.bits.push(bit);
        self.components.extend(ids);
    }
}

fn check_nets(
    def: &CircuitDefinition,
    diagnostics: &mut Vec<Value>,
    detailed: bool,
    cycles: Option<&mut Cycles>,
) {
    let topology = Topology::new(&def.circuit);
    let components: Components = def.circuit.components.iter().map(|c| (c.id, c)).collect();
    // Collect resistor identities before deduplicating aliases. Pull::Error by
    // itself is not proof of two opposing resistors.
    let mut contacts = BTreeMap::<usize, Contacts>::new();
    for net in topology.nets().filter(|n| !n.mismatch) {
        if !detailed
            && !net
                .ports
                .iter()
                .any(|p| components[&p.0].kind == Kind::PullResistor)
        {
            continue;
        }
        for (bit, &alias) in net.bit_ids.iter().enumerate() {
            let group = contacts.entry(alias).or_default();
            for &(id, i) in net.ports {
                let c = components[&id];
                if c.kind == Kind::PullResistor {
                    group.pulls.push((id, i, bit, c.bus.pull));
                }
                if detailed {
                    group.ports.insert((id, i));
                    if matches!(
                        c.port_role(i),
                        Some(PortRole::Input | PortRole::Bidirectional)
                    ) && !matches!(c.kind, Kind::Splitter | Kind::Tunnel)
                    {
                        group.sinks.push((id, i, bit));
                    }
                }
            }
        }
    }
    let evidence = Evidence {
        def,
        components,
        contacts,
        detailed,
    };
    let components = &evidence.components;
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
            d["bits"] = json!(widths(&net, components));
            d["net_id"] = id.into();
            evidence.attach(&mut d, &net, &[]);
            diagnostics.push(d);
            continue;
        }
        // An isolated pair of resistors has no declared width and therefore
        // no simulator bit IDs. Report the physical conflict without inventing a bit.
        if net.bit_ids.is_empty() {
            let pulls: Vec<_> = net
                .ports
                .iter()
                .map(|p| components[&p.0])
                .filter(|c| c.kind == Kind::PullResistor)
                .collect();
            if [slew_core::Pull::Zero, slew_core::Pull::One]
                .iter()
                .all(|v| pulls.iter().any(|c| c.bus.pull == *v))
            {
                let mut d = finding(
                    def,
                    "warning",
                    "opposing_pulls",
                    &pulls.iter().map(|c| c.id).collect::<Vec<_>>(),
                    "Opposing weak pulls share a net of unspecified width.",
                );
                d["net_id"] = id.into();
                evidence.attach(&mut d, &net, &[]);
                diagnostics.push(d);
            }
        }
        let mut floating = vec![];
        let mut conflicts = Risk::default();
        let mut unpulled = Risk::default();
        let mut opposing = Risk::default();
        let mut contention = Risk::default();
        for (bit, &alias) in net.bit_ids.iter().enumerate() {
            let pulled = net.pull(bit) != Bit::Unknown;
            if !pulled && net.drivers(bit).next().is_none() {
                floating.push(bit);
            }
            if !seen.insert(alias) {
                continue;
            }
            if let Some(contacts) = evidence.contacts.get(&alias)
                && contacts.opposing()
            {
                opposing.add(
                    bit,
                    contacts
                        .pulls
                        .iter()
                        .filter(|p| p.3 != slew_core::Pull::Error)
                        .map(|p| p.0),
                );
            }
            let drivers: Vec<_> = net
                .drivers(bit)
                .map(|(id, i, _)| (id, releases(components[&id], i)))
                .collect();
            let always = drivers.iter().filter(|p| p.1 == Some(false));
            if always.clone().count() > 1 {
                conflicts.add(bit, always.map(|p| p.0));
            }
            if drivers.len() > 1 && drivers.iter().any(|p| p.1 != Some(false)) {
                contention.add(bit, drivers.iter().map(|p| p.0));
            }
            if !pulled && !drivers.is_empty() && drivers.iter().all(|p| p.1 == Some(true)) {
                unpulled.add(bit, drivers.iter().map(|p| p.0));
            }
        }
        for (risk, severity, code, message) in [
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
            (
                opposing,
                "warning",
                "opposing_pulls",
                "Opposing weak pulls resolve to error without an active driver.",
            ),
            (
                contention,
                "warning",
                "conditional_contention",
                "Multiple drivers share a bit and some may release it or have unknown behavior.",
            ),
        ] {
            if !risk.bits.is_empty() {
                let mut d = finding(
                    def,
                    severity,
                    code,
                    &risk.components.into_iter().collect::<Vec<_>>(),
                    message,
                );
                d["net_id"] = id.into();
                evidence.attach(&mut d, &net, &risk.bits);
                diagnostics.push(d);
            }
        }
        if !floating.is_empty() {
            for &(cid, i) in net.ports {
                let c = components[&cid];
                if c.port_role(i) == Some(PortRole::Input) && c.kind != Kind::Probe {
                    let implicit = i == 3
                        && floating.len() == net.bit_ids.len()
                        && matches!(
                            c.kind,
                            Kind::Arithmetic(
                                Arithmetic::Adder
                                    | Arithmetic::Subtractor
                                    | Arithmetic::Multiplier
                                    | Arithmetic::Divider
                            )
                        );
                    let (code, message) = if implicit {
                        (
                            "implicit_input_default",
                            "This undriven arithmetic input defaults to zero.",
                        )
                    } else {
                        (
                            "floating_input",
                            "Input has undriven bits with no pull resistor.",
                        )
                    };
                    let mut d = finding(def, "warning", code, &[cid], message);
                    d["port"] = i.into();
                    d["bits"] = json!(floating);
                    d["net_id"] = id.into();
                    evidence.attach(&mut d, &net, &floating);
                    diagnostics.push(d);
                }
            }
        }
    }
    let analysis = if let Some(out) = cycles {
        out.collect(def, &topology)
    } else {
        topology.combinational_analysis()
    };
    let feedback: Vec<_> = analysis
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

#[derive(Default)]
struct Cycles {
    paths: Vec<Value>,
    boundaries: Vec<Value>,
    gaps: Vec<Value>,
}

impl Cycles {
    fn collect(
        &mut self,
        def: &CircuitDefinition,
        topology: &Topology<'_>,
    ) -> slew_sim::combinational::Analysis {
        use slew_sim::combinational::{BoundaryReason::*, Source};
        let (analysis, groups) = topology.feedback_analysis();
        let mut nets = BTreeMap::new();
        for (id, net) in topology.nets().enumerate() {
            for &port in net.ports {
                nets.insert(port, id);
            }
        }
        let contact = |s: Source| json!({"component":s.port.0,"port":s.port.1,"bit":s.bit,"net_id":nets[&s.port]});
        for group in groups {
            let path: Vec<_> = group
                .path
                .into_iter()
                .map(|(src, dst)| json!({"from":contact(src),"to":contact(dst)}))
                .collect();
            self.paths.push(json!({"circuit_id":def.id,"components":group.components,"path":path,"structural":true}));
        }
        for b in &analysis.boundaries {
            let kind = match b.reason {
                Feedback => continue,
                ExternalInput => "external_input",
                State => "state",
                Interaction => "interaction",
                Hierarchy => "subcircuit",
                Plugin => "plugin",
                UnsupportedComponent => "unsupported_component",
                WidthMismatch => "width_mismatch",
            };
            let record = json!({"circuit_id":def.id,"component":b.component,"port":b.port,"kind":kind,"net_id":b.port.map(|p|nets[&(b.component,p)])});
            if matches!(b.reason, WidthMismatch | UnsupportedComponent) {
                self.gaps.push(record);
            } else {
                self.boundaries.push(record);
            }
        }
        analysis
    }
}
