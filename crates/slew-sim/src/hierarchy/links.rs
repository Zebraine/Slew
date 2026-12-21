//! Sparse directional boundary reads for a preflighted stable hierarchy.
//! Net slots are concatenated in instance order. A short adjacency list
//! handles multiple interfaces reading the same resolved net.
use super::*;
#[cfg(test)]
mod tests;
use crate::{
    budget::{Estimate, Lease},
    pins,
};

#[derive(Default)]
pub(super) enum Cache {
    #[default]
    Unbound,
    Scan,
    Bound(Box<Links>),
}

struct Link {
    // First bridge in this run to the same instance.
    target: usize,
    next: usize,
    driver: usize,
    pin: Option<(Id, slew_core::PinPull)>,
}

pub(super) struct Topology {
    heads: Vec<usize>,
    links: Vec<Link>,
    _lease: Lease,
}
pub(super) struct Links {
    topology: Arc<Topology>,
    last: Vec<Option<Value>>,
    deltas: Vec<usize>,
    initial: bool,
    _lease: Lease,
}

impl Topology {
    pub(crate) fn buffer_bytes(&self) -> usize {
        self._lease.bytes()
    }
    pub(super) fn compile(
        states: &BTreeMap<Path, Instance>,
        bridges: &[Bridge],
        schedule: &schedule::Schedule,
    ) -> Option<Arc<Self>> {
        let count = schedule
            .active
            .iter()
            .map(|s| s.outgoing.len())
            .sum::<usize>();
        if count == 0 {
            return None;
        }
        let last = schedule.active.last()?;
        let nets = last.net_base + states[&last.path].sim.network.nets.len();
        let mut budget = Estimate::default();
        budget.array::<Self>(1)?;
        budget.array::<usize>(nets)?;
        budget.array::<Link>(count)?;
        budget.array::<(&Path, usize)>(count)?;
        let lease = budget.reserve()?;
        let mut heads = vec![usize::MAX; nets];
        let mut destinations = Vec::with_capacity(count);
        let mut links = Vec::with_capacity(count);
        for active in &schedule.active {
            let mut previous: Option<usize> = None;
            for &bridge in &active.outgoing {
                let b = &bridges[bridge];
                let (src, port, dest, key) = b.endpoints();
                let network = &states[src].sim.network;
                let source = *network.ports.get(&port)?;
                if network.nets[source].mismatch {
                    // Scan uses port_value to restore the declared width.
                    return None;
                }
                let net = active.net_base + source;
                let target = &states[dest].sim;
                let driver = *target.network.driver_indices.get(&key)?;
                let pin = if b.output {
                    None
                } else {
                    Some((b.pin, target.circuit.component(b.pin)?.pin.pull))
                };
                destinations.push((dest, driver));
                let target = previous
                    .filter(|&i| bridges[i].endpoints().2 == dest)
                    .unwrap_or(bridge);
                previous = Some(target);
                links.push(Link {
                    target,
                    next: heads[net],
                    driver,
                    pin,
                });
                heads[net] = links.len() - 1;
            }
        }
        // Repeated destination writes must replay in full, even if only
        // the earlier source changes.
        destinations.sort_unstable();
        if destinations.windows(2).any(|w| w[0] == w[1]) {
            return None;
        }
        Some(Arc::new(Self {
            heads,
            links,
            _lease: lease,
        }))
    }
}
impl Links {
    fn bind(topology: Arc<Topology>) -> Option<Box<Self>> {
        let n = topology.links.len();
        let mut budget = Estimate::default();
        budget.array::<Self>(1)?;
        budget.array::<usize>(n)?;
        budget.array::<Option<Value>>(n)?;
        let lease = budget.reserve()?;
        Some(Box::new(Self {
            topology,
            last: vec![None; n],
            deltas: Vec::with_capacity(n),
            initial: true,
            _lease: lease,
        }))
    }

    fn gather(&mut self, base: usize, net: usize, values: &[Value]) {
        let mut i = self.topology.heads[base + net];
        if i == usize::MAX {
            return;
        }
        let value = values[net];
        while i != usize::MAX {
            let link = &self.topology.links[i];
            if self.last[i] != Some(value) {
                self.last[i] = Some(value);
                self.deltas.push(i);
            }
            i = link.next;
        }
    }

    fn refresh(
        &mut self,
        states: &mut BTreeMap<Path, Instance>,
        bridges: &[Bridge],
        active: &schedule::Active,
    ) {
        let base = active.net_base;
        let sim = &states[&active.path].sim;
        self.deltas.clear();
        if !self.initial
            && let Some(dense) = &sim.dense
        {
            for &i in &dense.changed.items {
                self.gather(base, i, &sim.values);
            }
        } else {
            for i in 0..sim.values.len() {
                self.gather(base, i, &sim.values);
            }
        }
        if self.deltas.len() > 1 {
            self.deltas.sort_unstable();
        }
        // Reuse a destination borrow only within a run in bridge order.
        let links = &self.topology.links;
        for run in self
            .deltas
            .chunk_by(|&a, &b| links[a].target == links[b].target)
        {
            let target = bridges[links[run[0]].target].endpoints().2;
            let sim = &mut states.get_mut(target).unwrap().sim;
            for &i in run {
                let link = &links[i];
                let mut value = self.last[i].unwrap();
                if let Some((pin, pull)) = link.pin {
                    let Some(input) = sim.inputs.get_mut(&pin) else {
                        continue;
                    };
                    // Compare before pulling, including an initially floating pin.
                    if *input == value {
                        continue;
                    }
                    value = pins::apply_pull(pull, value);
                    *input = value;
                }
                sim.schedule_indexed(link.driver, value);
            }
        }
    }
}

impl Cache {
    pub fn begin_pass(&mut self, template: &CompiledTemplate) {
        if matches!(self, Self::Unbound) {
            *self = template
                .topology()
                .and_then(Links::bind)
                .map_or(Self::Scan, Self::Bound);
        }
    }

    pub fn finish_pass(&mut self) {
        if let Self::Bound(links) = self {
            links.initial = false;
        }
    }
}

impl ProjectSimulator {
    pub(super) fn propagate(&mut self, active: &schedule::Active) {
        if active.outgoing.is_empty() {
            return;
        }
        if let Cache::Bound(links) = &mut self.links {
            links.refresh(&mut self.states, &self.bridges, active);
        } else {
            for &i in &active.outgoing {
                let bridge = &self.bridges[i];
                let (source, port, dest, key) = bridge.endpoints();
                if let Some(value) = self.states[source].sim.port_value(port.0, port.1) {
                    let target = &mut self.states.get_mut(dest).unwrap().sim;
                    if bridge.output {
                        target.drive_port(key, value);
                    } else {
                        target.external_input(bridge.pin, value);
                    }
                }
            }
        }
    }
}
