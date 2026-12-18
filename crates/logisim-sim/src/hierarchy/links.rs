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
    next: usize,
    driver: usize,
    pin: Option<usize>,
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
    ) -> Option<Arc<Self>> {
        let nets = states
            .values()
            .try_fold(0usize, |sum, s| sum.checked_add(s.sim.network.nets.len()))?;
        let mut budget = Estimate::default();
        budget.array::<Self>(1)?;
        budget.array::<usize>(nets)?;
        budget.array::<Link>(bridges.len())?;

        budget.array::<(&Path, usize)>(states.len())?;
        budget.array::<(usize, usize)>(bridges.len())?;
        let lease = budget.reserve()?;
        let mut base = 0;
        let bases: Vec<_> = states
            .iter()
            .map(|(path, s)| {
                let offset = base;
                base += s.sim.network.nets.len();
                (path, offset)
            })
            .collect();
        let ordinal = |path: &Path| bases.binary_search_by_key(&path, |&(p, _)| p).ok();
        let mut heads = vec![usize::MAX; nets];
        let mut destinations = Vec::with_capacity(bridges.len());
        let mut links = Vec::with_capacity(bridges.len());
        for b in bridges {
            let (src, port, dest, key) = if b.output {
                (&b.child, (b.pin, 0), &b.parent, (b.instance, b.index))
            } else {
                (&b.parent, (b.instance, b.index), &b.child, (b.pin, 0))
            };
            let net = bases[ordinal(src)?].1 + states[src].sim.network.ports.get(&port)?;
            let target = &states[dest].sim;
            let driver = *target.network.driver_indices.get(&key)?;
            let pin = if b.output {
                None
            } else {
                Some(
                    target
                        .circuit
                        .components
                        .iter()
                        .position(|c| c.id == b.pin)?,
                )
            };
            destinations.push((ordinal(dest)?, driver));
            links.push(Link {
                next: heads[net],
                driver,
                pin,
            });
            heads[net] = links.len() - 1;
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

    fn gather(&mut self, net: usize, value: Value) {
        let mut i = self.topology.heads[net];
        while i != usize::MAX {
            let link = &self.topology.links[i];
            if self.last[i] != Some(value) {
                self.last[i] = Some(value);
                self.deltas.push(i);
            }
            i = link.next;
        }
    }

    fn refresh(&mut self, states: &mut BTreeMap<Path, Instance>, bridges: &[Bridge]) {
        let mut base = 0;
        self.deltas.clear();
        for state in states.values() {
            let sim = &state.sim;
            let changed = &sim.dense.as_ref().expect("bound stable instance").changed;
            if self.initial {
                for (i, &value) in sim.values.iter().enumerate() {
                    self.gather(base + i, value);
                }
            } else {
                for &i in &changed.items {
                    self.gather(base + i, sim.values[i]);
                }
            }
            base += sim.values.len();
        }
        self.initial = false;
        self.deltas.sort_unstable();
        for &i in &self.deltas {
            let b = &bridges[i];
            let link = &self.topology.links[i];
            let mut value = self.last[i].unwrap();
            let target = if b.output { &b.parent } else { &b.child };
            let sim = &mut states.get_mut(target).unwrap().sim;
            if let Some(component) = link.pin {
                let Some(input) = sim.inputs.get_mut(&b.pin) else {
                    continue;
                };
                // Compare before pulling, including an initially floating pin.
                if *input == value {
                    continue;
                }
                value = pins::pulled(&sim.circuit.components[component], value);
                *input = value;
            }
            sim.schedule_indexed(link.driver, value);
        }
    }
}

impl ProjectSimulator {
    pub(super) fn refresh_stable_bridges(&mut self) {
        if self.bridges.is_empty() {
            return;
        }
        if matches!(self.links, Cache::Unbound) {
            let topology = if self.states.values().any(|s| s.sim.dense.is_none()) {
                None
            } else if let Some(t) = &self.template {
                t.topology()
            } else {
                Topology::compile(&self.states, &self.bridges)
            };
            self.links = topology
                .and_then(Links::bind)
                .map_or(Cache::Scan, Cache::Bound);
        }
        if let Cache::Bound(links) = &mut self.links {
            links.refresh(&mut self.states, &self.bridges);
        } else {
            self.refresh_bridges();
        }
    }
}
