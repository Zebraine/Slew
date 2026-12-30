//! Read-only projections of electrical topology and structural dependencies.
use super::{Session, scope};
use crate::{CheckScope, Error, NetlistQuery, Result, plugins};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Arithmetic, Bit, CircuitDefinition, Component, Id, Kind, PortRole, Project,
};
use slew_sim::{LogicalNet, ProjectSimulator, Topology, combinational::hierarchy};
use std::collections::{BTreeMap, BTreeSet, HashSet};

mod feedback;
pub(super) mod labels;
mod metrics;
mod release;
use feedback::Checks;
pub use labels::LabelMode;
pub use metrics::{MetricsLabels, MetricsOptions, MetricsQuery, NetSelection, NetSort, TextScope};
use release::{ReleaseCapability, Releases};

pub(crate) struct Inspection<'a> {
    project: &'a Project,
    session: &'a Session,
    pub(super) revision: u64,
    pub(super) dirty: bool,
}

impl Session {
    pub fn inspecting(&self) -> Inspection<'_> {
        self.inspect_project(&self.project)
    }
    pub(super) fn inspect_project<'a>(&'a self, project: &'a Project) -> Inspection<'a> {
        Inspection {
            project,
            session: self,
            revision: self.revision,
            dirty: self.dirty,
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

    pub fn netlist(&self, circuit: Option<&Value>, query: &NetlistQuery) -> Result<Value> {
        if query.components.is_some() && circuit.is_none() {
            return Err(Error::invalid("components requires a single circuit."));
        }
        if query.hops.is_some() && query.components.is_none() {
            return Err(Error::invalid("hops requires components."));
        }
        if query.hops.is_some_and(|n| n > 4) {
            return Err(Error::invalid("hops must be from 0 through 4."));
        }
        let circuits: Vec<_> = self
            .definitions(circuit)?
            .map(|def| netlist(self.project, def, query))
            .collect::<Result<_>>()?;
        Ok(json!({"circuits":circuits}))
    }

    pub fn check(
        &self,
        circuit: Option<&Value>,
        detail: Option<&str>,
        scope: CheckScope,
    ) -> Result<Value> {
        if !matches!(detail, None | Some("ports" | "cycles" | "all")) {
            return Err(crate::Error::invalid("Use detail=ports, cycles or all."));
        }
        let selected = circuit
            .map(|v| super::circuit_id(self.project, v))
            .transpose()?;
        let root = selected.unwrap_or(self.project.main);
        let mut checks = Checks::new(scope, matches!(detail, Some("cycles" | "all")));
        let mut context = slew_core::ValidationContext::default();
        if let Err(message) = self.project.validate_with(&mut context) {
            if scope == CheckScope::Hierarchy
                && let Some(id) = context.circuit
            {
                context.path = representative_paths(self.project, root)
                    .remove(&id)
                    .unwrap_or_default();
            }
            checks.failure(self.project, root, &context, &message);
            return Ok(checks.finish(self.project));
        }
        let hierarchy = if scope == CheckScope::Hierarchy {
            match hierarchy::Analysis::new(self.project, root) {
                Ok(analysis) => Some(analysis),
                Err(error) => {
                    checks.failure(self.project, root, &error.context, &error.message);
                    None
                }
            }
        } else {
            None
        };
        let mut definitions: BTreeMap<Id, Vec<Vec<Id>>> = BTreeMap::new();
        let releases = if let Some(analysis) = &hierarchy {
            for sheet in &analysis.sheets {
                definitions
                    .entry(sheet.circuit_id)
                    .or_default()
                    .push(sheet.instance_path.clone());
            }
            Releases::hierarchy(self.project, analysis)
        } else {
            if scope == CheckScope::Hierarchy {
                // Recover one representative path per reachable definition for
                // local net and dependency findings after failed expansion.
                for (id, path) in representative_paths(self.project, root) {
                    definitions.insert(id, vec![path]);
                }
            } else {
                for def in &self.project.circuits {
                    if selected.is_none_or(|s| s == def.id) {
                        definitions.insert(def.id, vec![vec![]]);
                    }
                }
            }
            Releases::default()
        };
        let (_, dependencies) = plugins::load_dependencies(
            self.project,
            self.session.path.parent().expect("absolute project file"),
            &self.session.wasm,
        );
        let mut reported = BTreeSet::new();
        for def in self
            .project
            .circuits
            .iter()
            .filter(|d| definitions.contains_key(&d.id))
        {
            if scope == CheckScope::Definition
                && let Err(message) =
                    ProjectSimulator::check_hierarchy_with(self.project, def.id, &mut context)
            {
                checks.failure(self.project, def.id, &context, &message);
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
                    checks.diagnostics.push(plugin_error(def, dep, &ids));
                    reported.insert(index);
                }
            }
            let local;
            let topology = if let Some(analysis) = &hierarchy {
                &analysis.topologies[&def.id]
            } else {
                local = Topology::new(&def.circuit);
                &local
            };
            check_nets(
                self.project,
                def,
                topology,
                &mut checks,
                matches!(detail, Some("ports" | "all")),
                &releases,
                &definitions[&def.id],
            );
            if scope == CheckScope::Definition {
                checks.definition(def, topology);
            }
        }
        if let Some(analysis) = hierarchy {
            checks.hierarchy(self.project, &analysis);
        }
        // Sources remain recorded after deleting the last instance.
        if circuit.is_none() && scope == CheckScope::Definition {
            for (index, dep) in dependencies.iter().enumerate() {
                if dep["status"] == "missing" && !reported.contains(&index) {
                    checks
                        .diagnostics
                        .push(plugin_error(self.project.main_circuit(), dep, &[]));
                }
            }
        }
        Ok(checks.finish(self.project))
    }
}

fn representative_paths(project: &Project, root: Id) -> BTreeMap<Id, Vec<Id>> {
    let mut paths = BTreeMap::from([(root, vec![])]);
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let Some(def) = project.circuit(id) else {
            continue;
        };
        for c in &def.circuit.components {
            if let Kind::Subcircuit(child) = c.kind
                && !paths.contains_key(&child)
            {
                let mut path = paths[&id].clone();
                path.push(c.id);
                paths.insert(child, path);
                stack.push(child);
            }
        }
    }
    paths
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

fn netlist(project: &Project, def: &CircuitDefinition, query: &NetlistQuery) -> Result<Value> {
    let include_wires = query.include_wires;
    let include_bits = query.include_bits;
    let seeds = query
        .components
        .as_deref()
        .map(|refs| scope::targets(project, def.id, refs))
        .transpose()?;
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
    let selected = seeds.map(|ids| {
        let contacts = topology
            .nets()
            .enumerate()
            .flat_map(|(net, entry)| entry.ports.iter().map(move |&(id, _)| (id, net)));
        // Netlist depth zero already includes the first layer of nets.
        scope::Neighborhood::walk(ids, contacts, query.hops.unwrap_or(0) + 1).nets
    });
    // Preserve both sides of a splitter alias crossing the selection boundary.
    let selected_bits: Option<HashSet<_>> = selected.as_ref().filter(|_| include_bits).map(|ids| {
        ids.iter()
            .filter_map(|&id| topology.net(id))
            .filter(|n| !n.mismatch)
            .flat_map(|n| n.bit_ids.iter().copied())
            .collect()
    });
    let mut total = 0;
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
        total += 1;
        if include_bits && !net.mismatch {
            for (bit, &alias) in net.bit_ids.iter().enumerate() {
                if selected_bits
                    .as_ref()
                    .is_none_or(|bits| bits.contains(&alias))
                {
                    aliases
                        .entry(alias)
                        .or_default()
                        .push(json!({"net_id":id,"bit":bit}));
                }
            }
        }
        if selected.as_ref().is_some_and(|ids| !ids.contains(&id)) {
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
        }
        nets.push(data);
    }
    let mut result = json!({"id":def.id,"agent_id":ids.circuit.map(|id|AgentIdKind::Circuit.encode(id)),"name":def.name,"is_main":def.id==project.main,
            "interface":interface,"clocks":clocks,"subcircuits":children,"nets":nets});
    if selected.is_some() {
        result["total_nets"] = total.into();
        result["matched_nets"] = nets.len().into();
    }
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
    Ok(result)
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
    releases: &'a Releases,
    ties: &'a release::ControlTies,
}

impl Evidence<'_> {
    fn attach(&self, d: &mut Value, net: &LogicalNet<'_>, bits: &[usize]) {
        if !bits.is_empty() {
            d["bit_indices"] = json!(bits);
        }
        if !self.detailed {
            return;
        }
        let mut endpoints: BTreeSet<_> = net.ports.iter().copied().collect();
        let mut aliases = vec![];
        let mut possible = BTreeSet::new();
        for &bit in bits {
            let alias = net.bit_ids[bit];
            let contacts = &self.contacts[&alias];
            endpoints.extend(&contacts.ports);
            let drivers: Vec<_> = net
                .drivers(bit)
                .map(|(id, port, source_bit)| {
                    let capability =
                        self.releases
                            .get(self.def.id, self.components[&id], port, source_bit);
                    if capability == ReleaseCapability::Possible {
                        possible.insert(id);
                    }
                    json!({"component_id":id,"port_index":port,"source_bit":source_bit,
                    "release_capability":capability})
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
        let controls: Vec<_> = possible
            .into_iter()
            .flat_map(|id| self.ties.controls(self.components[&id]))
            .collect();
        if !controls.is_empty() {
            d["release_controls"] = controls.into();
        }
        if bits.is_empty() {
            d["pulls"] = net
                .ports
                .iter()
                .filter_map(|&(id, i)| {
                    let c = self.components[&id];
                    (c.kind == Kind::PullResistor)
                        .then(|| json!({"component_id":id,"port_index":i,"value":c.bus.pull}))
                })
                .collect();
        } else {
            d["aliases"] = aliases.into();
        }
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

const SKIPPED: &[&str] = &[
    "floating_input",
    "implicit_input_default",
    "multiple_drivers",
    "unpulled_tri_state",
    "conditional_contention",
    "combinational_feedback",
];

fn check_nets(
    project: &Project,
    def: &CircuitDefinition,
    topology: &Topology<'_>,
    checks: &mut Checks,
    detailed: bool,
    releases: &Releases,
    paths: &[Vec<Id>],
) {
    let diagnostics = &mut checks.diagnostics;
    let components: Components = def.circuit.components.iter().map(|c| (c.id, c)).collect();
    // Collect resistor identities before deduplicating aliases. Pull::Error by
    // itself is not proof of two opposing resistors.
    let mut contacts = BTreeMap::<usize, Contacts>::new();
    let mut local_ties = release::ControlTies::default();
    let ties = releases.ties(def.id);
    for net in topology.nets().filter(|n| !n.mismatch) {
        if ties.is_none() {
            local_ties.observe(&net, &components);
        }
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
        ties: ties.unwrap_or(&local_ties),
        detailed,
        releases,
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
            d["widths"] = json!(widths(&net, components));
            d["skipped_checks"] = json!(SKIPPED);
            if let Some(out) = &mut checks.evidence {
                for path in paths {
                    out.gaps
                        .push(json!({"kind":"width_mismatch","circuit_id":def.id,
                        "instance_path":path,"component":null,"port":null,"net_id":id,
                        "widths":d["widths"],"skipped_checks":SKIPPED}));
                }
            }
            d["net_id"] = id.into();
            evidence.attach(&mut d, &net, &[]);
            diagnostics.push(d);
        }
        // A physical conflict needs no bit aliases or usable declared width.
        if net.mismatch || net.bit_ids.is_empty() {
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
                    "Opposing weak pulls share a physical net.",
                );
                d["net_id"] = id.into();
                d["widths"] = json!(widths(&net, components));
                evidence.attach(&mut d, &net, &[]);
                diagnostics.push(d);
            }
            continue;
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
                .map(|(id, i, source)| (id, releases.get(def.id, components[&id], i, source)))
                .collect();
            let always = drivers.iter().filter(|p| p.1 == ReleaseCapability::Never);
            if always.clone().count() > 1 {
                conflicts.add(bit, always.map(|p| p.0));
            }
            if drivers.len() > 1 && drivers.iter().any(|p| p.1 != ReleaseCapability::Never) {
                contention.add(bit, drivers.iter().map(|p| p.0));
            }
            if !pulled
                && !drivers.is_empty()
                && drivers.iter().all(|p| p.1 == ReleaseCapability::Possible)
            {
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
                if matches!(code, "unpulled_tri_state" | "conditional_contention") {
                    let origins = releases.origins(&evidence, &net, &risk.bits);
                    let class = origins.attach(project, &mut d);
                    if code == "unpulled_tri_state" {
                        checks.tri_state.record(def.id, id, &origins, class);
                    }
                }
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
                    d["net_id"] = id.into();
                    evidence.attach(&mut d, &net, &floating);
                    diagnostics.push(d);
                }
            }
        }
    }
}
