//! Bounded observations of committed signals. No evaluator entry points are used.
//! Edges point upstream. Only canonical bit mappings and interface bindings are exact.
//! A component's structural inputs are candidates, never a record of past evaluation.

use super::{ProjectSimulator, Simulator};
use crate::{Bit, network::Port};
use slew_core::{Component, Id, Kind, PinPull, PortRole};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_DEPTH: usize = 32;
pub const MAX_NODES: usize = 512;

/// Why a branch of the committed signal graph ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Rom,
    Storage,
    OpaquePlugin,
    ExternalInput,
    Source,
    Pull,
    SplitterAlias,
    WidthMismatch,
    FloatingInput,
    MissingBinding,
    UnavailableBit,
    MaxDepth,
    MaxNodes,
    WorkLimit,
}

impl Stop {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Rom => "rom",
            Self::Storage => "storage",
            Self::OpaquePlugin => "opaque_plugin",
            Self::ExternalInput => "external_input",
            Self::Source => "source",
            Self::Pull => "pull",
            Self::SplitterAlias => "splitter_alias",
            Self::WidthMismatch => "width_mismatch",
            Self::FloatingInput => "floating_input",
            Self::MissingBinding => "missing_binding",
            Self::UnavailableBit => "unavailable_bit",
            Self::MaxDepth => "max_depth",
            Self::MaxNodes => "max_nodes",
            Self::WorkLimit => "work_limit",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    path: Vec<Id>,
    port: Port,
    bit: u8,
    role: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Node {
    pub path: Vec<Id>,
    pub circuit: Id,
    pub component: Id,
    pub kind: &'static str,
    pub port: usize,
    pub bit: u8,
    pub net: usize,
    pub alias: Option<usize>,
    pub role: &'static str,
    pub inlined: bool,
    pub value: Bit,
    pub drive: Option<Bit>,
    pub pull: Option<Bit>,
    pub finding: Option<&'static str>,
    pub stop: Option<Stop>,
    pub fault: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub relation: &'static str,
    pub cycle: bool,
    pub shared: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Explanation {
    pub roots: Vec<usize>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub truncated: BTreeSet<&'static str>,
}

struct Walk {
    depth: usize,
    limit: usize,
    work: usize,
    // A high-fanout bus may have thousands of passive contacts. Index each visited
    // definition once instead of linearly scanning all components per contact.
    passive: BTreeMap<Id, BTreeMap<Id, Kind>>,
    seen: BTreeMap<Key, usize>,
    active: BTreeSet<usize>,
    graph: Explanation,
}

impl ProjectSimulator {
    /// Select LSB-first bit indices of one resolved terminal. Pending work is left untouched.
    pub fn explain(
        &self,
        path: &[Id],
        port: Port,
        bits: &[u8],
        max_depth: usize,
        max_nodes: usize,
    ) -> Result<Explanation, &'static str> {
        if max_depth > MAX_DEPTH || !(1..=MAX_NODES).contains(&max_nodes) {
            return Err("Use max_depth 0..32 and max_nodes 1..512.");
        }
        let value = self
            .view(path)
            .and_then(|v| v.port_value(port.0, port.1))
            .ok_or("Missing signal terminal.")?;
        let mut unique = BTreeSet::new();
        if bits.is_empty()
            || bits.len() > 32
            || bits
                .iter()
                .any(|&b| b >= value.width() || !unique.insert(b))
        {
            return Err("Select distinct LSB-based bits within the terminal width.");
        }
        let mut walk = Walk {
            depth: max_depth,
            limit: max_nodes,
            work: max_nodes * 64,
            passive: BTreeMap::new(),
            seen: BTreeMap::new(),
            active: BTreeSet::new(),
            graph: Explanation::default(),
        };
        for &bit in bits {
            let key = Key {
                path: path.to_vec(),
                port,
                bit,
                role: "resolved",
            };
            if let Some(id) = walk.visit(self, key, 0, None) {
                walk.graph.roots.push(id);
            }
        }
        Ok(walk.graph)
    }
}

impl Walk {
    fn cut(&mut self, parent: Option<usize>, reason: Stop) {
        self.graph.truncated.insert(reason.name());
        if let Some(i) = parent {
            self.graph.nodes[i].stop = Some(reason);
        }
    }

    fn visit(
        &mut self,
        sim: &ProjectSimulator,
        key: Key,
        depth: usize,
        parent: Option<(usize, &'static str)>,
    ) -> Option<usize> {
        let source = parent.map(|p| p.0);
        let prior = self.seen.get(&key).copied();
        if depth > self.depth {
            self.cut(source, Stop::MaxDepth);
            return None;
        }
        if self.graph.edges.len() >= 4 * self.limit || self.work == 0 {
            self.cut(source, Stop::WorkLimit);
            return None;
        }
        if prior.is_none() && self.graph.nodes.len() >= self.limit {
            self.cut(source, Stop::MaxNodes);
            return None;
        }
        self.work -= 1;
        let view = sim.view(&key.path)?;
        let (component, port) = key.port;
        let id = prior.unwrap_or(self.graph.nodes.len());
        if let Some((from, relation)) = parent {
            let cycle = self.active.contains(&id);
            self.graph.edges.push(Edge {
                from,
                to: id,
                relation,
                cycle,
                shared: prior.is_some() && !cycle,
            });
        }
        if prior.is_some() {
            return Some(id);
        }
        let part = view.circuit.component(component)?;
        let signal = view.port_value(component, port)?;
        let net = view.network.ports[&key.port];
        let logical = view.network.logical_net(net);
        let drive = view.drive_value(component, port).map(|v| v.bit(key.bit));
        let mut node = Node {
            path: key.path.clone(),
            circuit: sim.states[&key.path].definition,
            component,
            kind: part.kind.name(),
            port,
            bit: key.bit,
            net,
            alias: (!logical.mismatch)
                .then(|| logical.bit_ids.get(usize::from(key.bit)).copied())
                .flatten(),
            role: key.role,
            inlined: sim
                .projected_view(&key.path, &sim.states[&key.path])
                .is_some(),
            value: signal.bit(key.bit),
            drive,
            pull: None,
            finding: None,
            stop: None,
            fault: None,
        };
        if logical.mismatch {
            node.finding = Some("width_mismatch");
            node.stop = Some(Stop::WidthMismatch);
        } else if key.bit >= signal.width() || node.alias.is_none() {
            node.stop = Some(Stop::UnavailableBit);
        }
        self.graph.nodes.push(node);
        self.seen.insert(key.clone(), id);
        self.active.insert(id);
        if self.graph.nodes[id].stop.is_none() {
            match key.role {
                "resolved" => self.resolution(sim, view, &key, id, depth),
                "drive" => self.driver(sim, view, part, &key, id, depth),
                "pull" => {
                    self.graph.nodes[id].pull = Some(crate::bus::pull_bit(part.bus.pull));
                    self.graph.nodes[id].stop = Some(Stop::Pull);
                }
                _ => self.graph.nodes[id].stop = Some(Stop::SplitterAlias),
            }
        }
        self.active.remove(&id);
        Some(id)
    }

    fn resolution(
        &mut self,
        sim: &ProjectSimulator,
        view: &Simulator,
        key: &Key,
        id: usize,
        depth: usize,
    ) {
        let index = self.graph.nodes[id].net;
        let logical = view.network.logical_net(index);
        let bit = usize::from(key.bit);
        let group = logical.bit_ids[bit];
        let pull = logical.pull(bit);
        self.graph.nodes[id].pull = Some(pull);
        let mut zero = false;
        let mut one = false;
        let mut driven = false;
        let mut complete = true;
        let mut count = 0;
        for (component, port, bit) in logical.drivers(bit) {
            let port = (component, port);
            let relation = if view.network.ports[&port] != index || bit != key.bit {
                "splitter_drive"
            } else {
                "driver"
            };
            let driver = Key {
                path: key.path.clone(),
                port,
                bit,
                role: "drive",
            };
            let Some(dest) = self.visit(sim, driver, depth + 1, Some((id, relation))) else {
                complete = false;
                break;
            };
            count += 1;
            match self.graph.nodes[dest].drive {
                Some(Bit::Zero) => zero = true,
                Some(Bit::One) => one = true,
                Some(Bit::Error) => driven = true,
                Some(Bit::Unknown) => (),
                None => complete = false,
            }
        }
        let node = &mut self.graph.nodes[id];
        if zero && one {
            node.finding = Some("conflicting_drives");
        } else if complete && !zero && !one && !driven {
            if pull == Bit::Error {
                node.finding = Some("error_pull");
            } else if pull == Bit::Unknown && node.value == Bit::Unknown {
                node.finding = Some(if count == 0 {
                    "floating_input"
                } else {
                    "no_active_drive"
                });
                if count == 0 {
                    node.stop = Some(Stop::FloatingInput);
                }
            }
        }
        // Alias and pull witnesses share the same work and node budgets as drivers.
        // A high-fanout bus cannot expand an unbounded list inside one graph node.
        let circuit = node.circuit;
        self.passive.entry(circuit).or_insert_with(|| {
            view.circuit
                .components
                .iter()
                .filter(|part| matches!(part.kind, Kind::Splitter | Kind::PullResistor))
                .map(|p| (p.id, p.kind))
                .collect()
        });
        if self.passive[&circuit].is_empty() {
            return;
        }
        let (mut up, mut down) = (false, false);
        for (port, bit) in view.network.alias_ports(group) {
            if self.work == 0 {
                self.cut(Some(id), Stop::WorkLimit);
                break;
            }
            self.work -= 1;
            let (role, relation) = match self.passive[&circuit].get(&port.0) {
                Some(Kind::Splitter) => ("alias", "splitter_alias"),
                Some(Kind::PullResistor) => ("pull", "weak_pull"),
                _ => continue,
            };
            let key = Key {
                path: key.path.clone(),
                port,
                bit,
                role,
            };
            let Some(dest) = self.visit(sim, key, depth + 1, Some((id, relation))) else {
                break;
            };
            match self.graph.nodes[dest].pull {
                Some(Bit::Zero) => down = true,
                Some(Bit::One) => up = true,
                _ => (),
            }
            if up && down && self.graph.nodes[id].finding == Some("error_pull") {
                self.graph.nodes[id].finding = Some("conflicting_pulls");
            }
        }
    }

    fn driver(
        &mut self,
        sim: &ProjectSimulator,
        view: &Simulator,
        part: &Component,
        key: &Key,
        id: usize,
        depth: usize,
    ) {
        let node = &mut self.graph.nodes[id];
        match part.kind {
            Kind::Plugin => {
                if let Some(error) = view.plugin_error(key.port.0) {
                    node.fault = Some(error.chars().take(256).collect());
                    node.finding = Some("plugin_fault");
                }
                node.stop = Some(Stop::OpaquePlugin);
            }
            Kind::Subcircuit(_) => {
                let Some(binding) = part.interface.ports.get(key.port.1) else {
                    node.stop = Some(Stop::MissingBinding);
                    return;
                };
                let mut path = key.path.clone();
                path.push(part.id);
                let target = Key {
                    path,
                    port: (binding.pin, 0),
                    bit: key.bit,
                    role: "resolved",
                };
                self.visit(sim, target, depth + 1, Some((id, "child_output")));
            }
            Kind::Pin => {
                node.pull = match part.pin.pull {
                    PinPull::Up => Some(Bit::One),
                    PinPull::Down => Some(Bit::Zero),
                    PinPull::None => None,
                };
                let Some((&instance, path)) = key.path.split_last() else {
                    node.stop = Some(Stop::ExternalInput);
                    return;
                };
                let binding = sim
                    .view(path)
                    .and_then(|parent| parent.circuit.component(instance))
                    .and_then(|c| {
                        c.interface
                            .ports
                            .iter()
                            .position(|p| p.pin == part.id && !p.output)
                    });
                let Some(index) = binding else {
                    node.stop = Some(Stop::MissingBinding);
                    return;
                };
                let target = Key {
                    path: path.to_vec(),
                    port: (instance, index),
                    bit: key.bit,
                    role: "resolved",
                };
                self.visit(sim, target, depth + 1, Some((id, "parent_input")));
            }
            // Both lookup tables are immutable document data.
            Kind::Rom | Kind::PlaRom => node.stop = Some(Stop::Rom),
            kind if kind.is_storage() || matches!(kind, Kind::Ram | Kind::Keyboard | Kind::Tty) => {
                node.stop = Some(Stop::Storage)
            }
            Kind::Clock
            | Kind::Constant
            | Kind::Power
            | Kind::Ground
            | Kind::Button
            | Kind::DipSwitch
            | Kind::Slider
            | Kind::Joystick => node.stop = Some(Stop::Source),
            _ => {
                let mut any = false;
                for port in 0..part.local_ports().len() {
                    if part.port_role(port) != Some(PortRole::Input) {
                        continue;
                    }
                    let Some(value) = view.port_value(part.id, port) else {
                        continue;
                    };
                    for bit in 0..value.width() {
                        if matches!(part.kind, Kind::Gate(_) | Kind::Parity(_)) && bit != key.bit {
                            continue;
                        }
                        any = true;
                        let input = Key {
                            path: key.path.clone(),
                            port: (part.id, port),
                            bit,
                            role: "resolved",
                        };
                        if self
                            .visit(sim, input, depth + 1, Some((id, "possible_input")))
                            .is_none()
                        {
                            return;
                        }
                    }
                }
                if !any {
                    self.graph.nodes[id].stop = Some(Stop::Source);
                }
            }
        }
    }
}
