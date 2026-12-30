//! Read-only, bit-level feedback discovery across the simulator's directional bridges.
//! The graph is independent of runtime inlining, schedules, values and plugin execution.
use super::{BoundaryReason, Classification, Source, classify, graph};
use crate::{Topology, hierarchy::visit_hierarchy};
use slew_core::{Component, Extension, Id, Kind, Plexer, PlexerRole, Project, ValidationContext};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_NODES: usize = 262_144;
const MAX_EDGES: usize = 1_048_576;

#[derive(Debug)]
pub struct Sheet {
    pub circuit_id: Id,
    pub instance_path: Vec<Id>,
}

/// A terminal bit, scoped to an index in `Analysis::sheets`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Endpoint {
    pub sheet: usize,
    pub terminal: Source,
    pub drives: bool,
    pub net_id: usize,
}

#[derive(Debug)]
pub struct Cycle {
    pub members: Vec<Endpoint>,
    /// Includes component transfers and Pin bridges. Last equals first.
    pub path: Vec<Endpoint>,
}

pub struct Analysis<'a> {
    pub sheets: Vec<Sheet>,
    pub topologies: BTreeMap<Id, Topology<'a>>,
    /// Resolved input to output drive, one per width-consistent interface bit.
    pub bridges: Vec<(Endpoint, Endpoint)>,
    pub boundaries: Vec<(usize, Id, BoundaryReason)>,
    pub cycles: Vec<Cycle>,
}

#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub context: ValidationContext,
}

impl<'a> Analysis<'a> {
    /// Inspect a project without constructing simulators. Validate every selected
    /// interface before trusting any parent port index, including custom symbols.
    pub fn new(project: &'a Project, root: Id) -> Result<Self, Failure> {
        let mut context = ValidationContext::default();
        Self::build(project, root, &mut context, MAX_NODES, MAX_EDGES)
            .map_err(|message| Failure { message, context })
    }

    fn build(
        project: &'a Project,
        root: Id,
        context: &mut ValidationContext,
        node_limit: usize,
        edge_limit: usize,
    ) -> Result<Self, String> {
        let mut sheets = vec![];
        visit_hierarchy(project, root, context, |instance_path, _, def| {
            sheets.push(Sheet {
                circuit_id: def.id,
                instance_path,
            });
        })?;
        let mut nodes = 0;
        let mut interfaces = BTreeMap::new();
        let mut definitions = BTreeSet::new();
        for sheet in &sheets {
            let id = sheet.circuit_id;
            let def = project.circuit(id).expect("visited definition");
            definitions.insert(id);
            for c in &def.circuit.components {
                context.at(Some(id), Some(c.id), "interface");
                if let Kind::Subcircuit(child) = c.kind {
                    let target = project.circuit(child).expect("visited child");
                    let ports = interfaces
                        .entry(child)
                        .or_insert_with(|| target.interface().ports);
                    if c.interface.ports != *ports
                        || ports.len()
                            != target
                                .circuit
                                .components
                                .iter()
                                .filter(|p| p.kind == Kind::Pin)
                                .count()
                        || ports.iter().any(|p| !(1..=32).contains(&p.bits))
                    {
                        context.path = sheet.instance_path.clone();
                        return Err("Incomplete or stale subcircuit Pin interface.".into());
                    }
                }
                // Charge even passive terminals before allocating topology or graph storage.
                for i in 0..c.ports().len() {
                    nodes += usize::from(c.port_width(i).unwrap_or(1).max(1));
                    if nodes > node_limit {
                        context.limit("hierarchy.nodes", nodes, node_limit);
                        context.path = sheet.instance_path.clone();
                        return Err("Static hierarchy exceeds the terminal bit budget.".into());
                    }
                }
            }
        }
        let topologies = definitions
            .into_iter()
            .map(|id| (id, Topology::new(&project.circuit(id).unwrap().circuit)))
            .collect();
        let mut result = Self {
            sheets,
            topologies,
            bridges: vec![],
            boundaries: vec![],
            cycles: vec![],
        };
        let indices: BTreeMap<_, _> = result
            .sheets
            .iter()
            .enumerate()
            .map(|(i, s)| (s.instance_path.as_slice(), i))
            .collect();
        let mut graph = Graph {
            edge_limit,
            ..Default::default()
        };
        for (index, sheet) in result.sheets.iter().enumerate() {
            let network = &result.topologies[&sheet.circuit_id].network;
            let circuit = &project.circuit(sheet.circuit_id).unwrap().circuit;
            for c in &circuit.components {
                if let Classification::Boundary(reason) = classify(c)
                    && reason != BoundaryReason::Hierarchy
                    && !(reason == BoundaryReason::ExternalInput && index != 0)
                {
                    result.boundaries.push((index, c.id, reason));
                }
                if !matches!(classify(c), Classification::Pure)
                    && !matches!(c.kind, Kind::Subcircuit(_) | Kind::Pin)
                {
                    continue;
                }
                for port in 0..c.ports().len() {
                    let net_id = network.ports[&(c.id, port)];
                    let net = &network.nets[net_id];
                    if net.mismatch {
                        continue;
                    }
                    for bit in 0..net.width {
                        let terminal = Source {
                            port: (c.id, port),
                            bit,
                        };
                        graph.indices.insert((index, terminal), graph.nodes.len());
                        graph.nodes.push(Endpoint {
                            sheet: index,
                            terminal,
                            drives: c.drives_port(port),
                            net_id,
                        });
                    }
                }
            }
        }
        graph.edges.resize_with(graph.nodes.len(), Vec::new);
        for (index, sheet) in result.sheets.iter().enumerate() {
            let circuit = &project.circuit(sheet.circuit_id).unwrap().circuit;
            let network = &result.topologies[&sheet.circuit_id].network;
            for c in &circuit.components {
                let pure = matches!(classify(c), Classification::Pure);
                if !pure && !matches!(c.kind, Kind::Subcircuit(_) | Kind::Pin) {
                    continue;
                }
                let child = matches!(c.kind, Kind::Subcircuit(_)).then(|| {
                    let mut path = sheet.instance_path.clone();
                    path.push(c.id);
                    indices[path.as_slice()]
                });
                if graph
                    .wire(index, network, c, child, &mut result.bridges)
                    .is_err()
                {
                    context.at(Some(sheet.circuit_id), Some(c.id), "hierarchy.edges");
                    context.limit("hierarchy.edges", graph.work, edge_limit);
                    context.path = sheet.instance_path.clone();
                    return Err("Static hierarchy exceeds the dependency edge budget.".into());
                }
            }
        }
        graph::partition_with(&graph.edges, |members| {
            result.cycles.push(graph.witness(members))
        });
        Ok(result)
    }
}

// Data lanes stay separate. Controls, addresses and arithmetic can couple lanes.
fn depends(c: &Component, port: usize, input: u8, output: u8) -> bool {
    match c.kind {
        Kind::Gate(_) | Kind::Parity(_) => input == output,
        Kind::ControlledBuffer
        | Kind::ControlledInverter
        | Kind::Transistor
        | Kind::TransmissionGate => port != 1 || input == output,
        Kind::BitSlice => input == c.bit_slice.lsb + output,
        Kind::BitExtender if output < c.input_bits => port == 1 && input == output,
        Kind::BitExtender => match c.extension {
            Extension::Input => port == 2,
            Extension::Sign => port == 1 && input + 1 == c.input_bits,
            _ => false,
        },
        Kind::Plexer(
            kind @ (Plexer::Multiplexer | Plexer::Demultiplexer | Plexer::BitSelector),
        ) => {
            let logic = c.plexer_logic().unwrap();
            match logic.port(port).unwrap().role {
                PlexerRole::Input(_) if kind == Plexer::BitSelector => {
                    input % logic.group_bits.clamp(1, 32) == output
                }
                PlexerRole::Input(_) => input == output,
                _ => true,
            }
        }
        _ => true,
    }
}

type Key = (usize, Source);

#[derive(Default)]
struct Graph {
    indices: BTreeMap<Key, usize>,
    nodes: Vec<Endpoint>,
    edges: Vec<Vec<usize>>,
    work: usize,
    edge_limit: usize,
}

impl Graph {
    fn wire(
        &mut self,
        index: usize,
        network: &crate::Network,
        c: &Component,
        child: Option<usize>,
        bridges: &mut Vec<(Endpoint, Endpoint)>,
    ) -> Result<(), ()> {
        let ports = c.ports().len();
        let width = |i| {
            let net = &network.nets[network.ports[&(c.id, i)]];
            if net.mismatch { 0 } else { net.width }
        };
        let key = |i, bit| {
            (
                index,
                Source {
                    port: (c.id, i),
                    bit,
                },
            )
        };
        for i in 0..ports {
            if width(i) == 0 {
                continue;
            }
            if !c.drives_port(i) {
                for (bit, port, source) in network.port_sources((c.id, i)) {
                    self.connect((index, Source { port, bit: source }), key(i, bit))?;
                }
            }
            if let Some(child) = child {
                let pin = &c.interface.ports[i];
                for bit in 0..width(i) {
                    let here = key(i, bit);
                    let there = (
                        child,
                        Source {
                            port: (pin.pin, 0),
                            bit,
                        },
                    );
                    let (from, to) = if pin.output {
                        (there, here)
                    } else {
                        (here, there)
                    };
                    if let Some(pair) = self.connect(from, to)? {
                        bridges.push(pair);
                    }
                }
            } else if c.kind != Kind::Pin && !c.drives_port(i) {
                for j in (0..ports).filter(|&j| c.drives_port(j)) {
                    for input in 0..width(i) {
                        for output in 0..width(j) {
                            if depends(c, i, input, output) {
                                self.connect(key(i, input), key(j, output))?;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn connect(&mut self, from: Key, to: Key) -> Result<Option<(Endpoint, Endpoint)>, ()> {
        // Charge attempted edges too, including fan-in from opaque sources.
        self.work += 1;
        if self.work > self.edge_limit {
            return Err(());
        }
        let (Some(&a), Some(&b)) = (self.indices.get(&from), self.indices.get(&to)) else {
            return Ok(None);
        };
        self.edges[a].push(b);
        Ok(Some((self.nodes[a], self.nodes[b])))
    }

    fn witness(&self, indices: &[usize]) -> Cycle {
        let group: BTreeSet<_> = indices.iter().copied().collect();
        // Prefer a bridge even when a cross-sheet SCC also has a local self-loop.
        let (start, next) = group
            .iter()
            .flat_map(|&a| {
                self.edges[a]
                    .iter()
                    .filter(|b| group.contains(b))
                    .map(move |&b| (a, b))
            })
            .min_by_key(|&(a, b)| self.nodes[a].sheet == self.nodes[b].sheet)
            .unwrap();
        let mut queue = VecDeque::from([next]);
        let mut parent = BTreeMap::from([(next, start)]);
        while let Some(at) = queue.pop_front() {
            if at == start {
                break;
            }
            for &b in &self.edges[at] {
                if group.contains(&b) && !parent.contains_key(&b) {
                    parent.insert(b, at);
                    queue.push_back(b);
                }
            }
        }
        let mut path = vec![self.nodes[start]];
        let mut at = start;
        loop {
            at = parent[&at];
            path.push(self.nodes[at]);
            if at == start {
                break;
            }
        }
        path.reverse();
        Cycle {
            members: group.iter().map(|&i| self.nodes[i]).collect(),
            path,
        }
    }
}

#[cfg(test)]
mod tests;
