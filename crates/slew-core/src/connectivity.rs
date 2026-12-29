//! Logical wire and terminal connectivity, before any bit-level splitter aliases.
use crate::{Circuit, Component, Kind, Point, WireIndex};
use std::collections::BTreeMap;

/// Net numbers are dense and specific to this circuit snapshot.
pub struct Connectivity<'a> {
    pub net_count: usize,
    /// In circuit wire order.
    pub wire_nets: Vec<usize>,
    /// In component and then port order.
    pub terminals: Vec<Terminal<'a>>,
}

pub struct Terminal<'a> {
    pub component: &'a Component,
    pub index: usize,
    pub point: Point,
    pub net: usize,
}

impl Circuit {
    /// Only endpoints and ports join crossing wires. Nonempty tunnel names
    /// additionally join terminals within this circuit.
    pub fn connectivity(&self) -> Connectivity<'_> {
        self.connectivity_with(&self.wires)
    }

    /// Preserve tunnel terminals as contacts without joining distant names.
    pub fn physical_connectivity(&self) -> Connectivity<'_> {
        self.partition(&self.wires, false)
    }

    pub(crate) fn connectivity_with(&self, wires: &[crate::Wire]) -> Connectivity<'_> {
        self.partition(wires, true)
    }

    fn partition(&self, wires: &[crate::Wire], join_tunnels: bool) -> Connectivity<'_> {
        let ports: Vec<_> = self
            .components
            .iter()
            .flat_map(|c| {
                c.ports()
                    .into_iter()
                    .enumerate()
                    .map(move |(i, p)| (c, i, p))
            })
            .collect();
        let offset = wires.len();
        let mut groups = Groups((0..offset + ports.len()).collect());
        let index = WireIndex::new(wires);
        let mut positions = BTreeMap::new();
        // Query each connection coordinate once. Repeated endpoints and co-located
        // ports reuse its representative, without materializing pairwise wire edges.
        let mut attach = |point, node, groups: &mut Groups| {
            if let Some(previous) = positions.insert(point, node) {
                groups.join(node, previous);
            } else {
                index.visit(point, |wire, _| groups.join(node, wire));
            }
        };
        for (i, wire) in wires.iter().enumerate() {
            for point in [wire.a, wire.b] {
                attach(point, i, &mut groups);
            }
        }
        let mut tunnels = BTreeMap::new();
        for (i, (c, _, point)) in ports.iter().enumerate() {
            let node = offset + i;
            attach(*point, node, &mut groups);
            if join_tunnels
                && c.kind == Kind::Tunnel
                && !c.label.is_empty()
                && let Some(previous) = tunnels.insert(&c.label, node)
            {
                groups.join(node, previous);
            }
        }
        let mut roots = BTreeMap::new();
        let mut net = |i| {
            let next = roots.len();
            *roots.entry(groups.root(i)).or_insert(next)
        };
        let wire_nets = (0..offset).map(&mut net).collect();
        let terminals = ports
            .into_iter()
            .enumerate()
            .map(|(i, (component, index, point))| Terminal {
                component,
                index,
                point,
                net: net(offset + i),
            })
            .collect();
        Connectivity {
            net_count: roots.len(),
            wire_nets,
            terminals,
        }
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
