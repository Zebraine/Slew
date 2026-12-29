use slew_core::{Circuit, Id, Kind};
use std::collections::{BTreeMap, BTreeSet};
mod dependencies;
mod resolution;
pub(crate) use resolution::{Resolution, Route};

#[cfg(test)]
mod tests;

pub(crate) type Port = (Id, usize);

#[derive(Default)]
pub(crate) struct Network {
    pub nets: Vec<Net>,
    pub ports: BTreeMap<Port, usize>,
    pub wires: BTreeMap<Id, usize>,
    pub drivers: Vec<Port>,
    bit_drivers: Vec<Vec<(usize, u8)>>,
    bit_pulls: Vec<crate::Bit>,
    pub driver_indices: BTreeMap<Port, usize>,
    driver_bits: Vec<Vec<usize>>,
    bit_nets: Vec<Vec<usize>>,
}
#[derive(Default)]
pub(crate) struct Net {
    pub ports: Vec<Port>,
    pub wires: Vec<Id>,
    pub width: u8,
    pub mismatch: bool,
    drivers: Vec<usize>,
    bits: Vec<usize>,
    pulls: Vec<crate::Bit>,
}
impl Network {
    pub(crate) fn buffer_bytes(&self) -> usize {
        fn lists<T>(rows: &[Vec<T>]) -> usize {
            size_of_val(rows)
                + rows
                    .iter()
                    .map(|v| v.capacity() * size_of::<T>())
                    .sum::<usize>()
        }
        size_of::<Self>()
            + lists(&self.bit_drivers)
            + lists(&self.driver_bits)
            + lists(&self.bit_nets)
            + size_of_val(self.bit_pulls.as_slice())
            + size_of_val(self.drivers.as_slice())
            + self.nets.capacity() * size_of::<Net>()
            + self
                .nets
                .iter()
                .map(|n| {
                    size_of_val(n.ports.as_slice())
                        + size_of_val(n.wires.as_slice())
                        + size_of_val(n.drivers.as_slice())
                        + size_of_val(n.bits.as_slice())
                        + size_of_val(n.pulls.as_slice())
                })
                .sum::<usize>()
            + 2 * ((self.ports.len() + self.driver_indices.len()) * size_of::<(Port, usize)>()
                + self.wires.len() * size_of::<(Id, usize)>())
    }

    pub fn compile(circuit: &Circuit) -> Self {
        let partition = circuit.connectivity();
        let mut network = Self::default();
        network.nets.resize_with(partition.net_count, Net::default);
        let mut widths = vec![BTreeSet::new(); partition.net_count];
        for (wire, net) in circuit.wires.iter().zip(partition.wire_nets) {
            network.wires.insert(wire.id, net);
            network.nets[net].wires.push(wire.id);
        }
        for terminal in partition.terminals {
            let (c, index, net) = (terminal.component, terminal.index, terminal.net);
            network.ports.insert((c.id, index), net);
            network.nets[net].ports.push((c.id, index));
            if let Some(width) = c.port_width(index).filter(|w| *w > 0) {
                widths[net].insert(width);
            }
            if c.kind == Kind::PullResistor {
                network.nets[net]
                    .pulls
                    .push(crate::bus::pull_bit(c.bus.pull));
            }
            if c.drives_port(index) {
                network.nets[net].drivers.push(network.drivers.len());
                network.drivers.push((c.id, index));
            }
        }
        for (net, widths) in network.nets.iter_mut().zip(widths) {
            net.width = widths.last().copied().unwrap_or(0);
            net.mismatch = widths.len() > 1;
        }
        network.connect_bits(circuit);
        network.index_dependencies();
        network
    }
    fn connect_bits(&mut self, circuit: &Circuit) {
        let mut count = 0;
        for net in &mut self.nets {
            net.bits = (count..count + usize::from(net.width)).collect();
            count += usize::from(net.width);
        }
        let mut groups = Groups((0..count).collect());
        for c in circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Splitter)
        {
            let common = &self.nets[self.ports[&(c.id, 0)]];
            if common.mismatch {
                continue;
            }
            for branch in 0..c.splitter.fanout.clamp(1, 32) {
                let end = &self.nets[self.ports[&(c.id, usize::from(branch) + 1)]];
                if end.mismatch {
                    continue;
                }
                for (bit, combined) in c
                    .splitter
                    .branch_bits(c.bits, branch)
                    .into_iter()
                    .enumerate()
                {
                    groups.join(common.bits[usize::from(combined)], end.bits[bit]);
                }
            }
        }
        self.bit_drivers = vec![vec![]; count];
        self.bit_pulls = vec![crate::Bit::Unknown; count];
        for net in &mut self.nets {
            for (bit, node) in net.bits.iter_mut().enumerate() {
                *node = groups.root(*node);
                if !net.mismatch {
                    self.bit_drivers[*node].extend(net.drivers.iter().map(|id| (*id, bit as u8)));
                    for pull in &net.pulls {
                        self.bit_pulls[*node] = merge(self.bit_pulls[*node], *pull);
                    }
                }
            }
        }
    }

    pub fn connected(&self, port: Port) -> bool {
        self.ports.get(&port).is_some_and(|i| {
            let net = &self.nets[*i];
            net.ports.len() > 1 || !net.wires.is_empty()
        })
    }
}
/// Static, read-only connectivity compiled with the simulator's electrical rules.
pub struct Topology<'a> {
    circuit: &'a Circuit,
    pub(crate) network: Network,
}

/// A bus joined by wires, touching ports and tunnels. Equal bit IDs across buses
/// denote electrical aliases through splitters, in least-significant-bit order.
pub struct LogicalNet<'a> {
    pub ports: &'a [(Id, usize)],
    pub wires: &'a [Id],
    pub bit_ids: &'a [usize],
    pub mismatch: bool,
    network: &'a Network,
}

impl LogicalNet<'_> {
    /// Driver component, port and source bit, including aliases.
    pub fn drivers(&self, bit: usize) -> impl Iterator<Item = (Id, usize, u8)> + '_ {
        self.network.bit_drivers[self.bit_ids[bit]]
            .iter()
            .map(|&(driver, index)| {
                let (id, port) = self.network.drivers[driver];
                (id, port, index)
            })
    }

    pub fn pull(&self, bit: usize) -> crate::Bit {
        self.network.bit_pulls[self.bit_ids[bit]]
    }
}

impl<'a> Topology<'a> {
    pub fn new(circuit: &'a Circuit) -> Self {
        Self {
            circuit,
            network: Network::compile(circuit),
        }
    }
    pub fn nets(&self) -> impl Iterator<Item = LogicalNet<'_>> {
        (0..self.network.nets.len()).map(|index| self.network.logical_net(index))
    }
    /// Look up a definition-local net referenced by an inspection witness.
    pub fn net(&self, id: usize) -> Option<LogicalNet<'_>> {
        self.network
            .nets
            .get(id)
            .map(|_| self.network.logical_net(id))
    }
    /// Retain a structural witness for each local feedback group on request.
    pub fn feedback_analysis(
        &self,
    ) -> (
        crate::combinational::Analysis,
        Vec<crate::combinational::Cycle>,
    ) {
        let mut cycles = Vec::new();
        let analysis =
            crate::combinational::Analysis::inspect(self.circuit, &self.network, Some(&mut cycles));
        (analysis, cycles)
    }
    pub fn combinational_analysis(&self) -> crate::combinational::Analysis {
        crate::combinational::Analysis::compile(self.circuit, &self.network)
    }
}

struct Groups(Vec<usize>);
impl Groups {
    fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        self.0[a] = b;
    }
}

pub(crate) fn merge(a: crate::Bit, b: crate::Bit) -> crate::Bit {
    use crate::Bit;
    match (a, b) {
        (Bit::Unknown, b) | (b, Bit::Unknown) => b,
        (a, b) if a == b => a,
        _ => Bit::Error,
    }
}
