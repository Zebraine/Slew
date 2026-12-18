//! Pure RAM reads and simultaneous write samples in the opt-in stable scheduler.
use super::*;
use logisim_core::MemoryRole;

pub(super) struct Descriptor {
    entry: usize,
    slot: usize,
    driver: usize,
    read_ports: Vec<usize>,
}
pub(super) struct Plan {
    descriptor: std::sync::Arc<Descriptor>,
    inputs: Vec<Value>,
}
impl Descriptor {
    pub fn compile(
        sim: &Simulator,
        dependencies: &mut BTreeSet<(Port, Port)>,
    ) -> Vec<std::sync::Arc<Self>> {
        // Runtime States are sorted by component ID, independent of document order.
        let mut slots: Vec<_> = sim
            .circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Ram)
            .map(|c| c.id)
            .collect();
        slots.sort_unstable();
        sim.plan
            .memories
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let c = &sim.circuit.components[entry.component];
                if c.kind != Kind::Ram {
                    return None;
                }
                // The shared data port is a write input, never a read dependency.
                // Excluding it allows ordinary bidirectional buses and stored feedback.
                let read_ports: Vec<_> =
                    [MemoryRole::Address, MemoryRole::Select, MemoryRole::Load]
                        .into_iter()
                        .filter_map(|role| c.memory_port(role))
                        .collect();
                for &port in &read_ports {
                    for (_, source, _) in sim.network.port_sources((c.id, port)) {
                        dependencies.insert((source, (c.id, 0)));
                    }
                }
                Some(std::sync::Arc::new(Self {
                    entry: index,
                    slot: slots.binary_search(&c.id).unwrap(),
                    driver: sim.network.driver_indices[&(c.id, 0)],

                    read_ports,
                }))
            })
            .collect()
    }
    pub fn bind(self: &std::sync::Arc<Self>) -> Plan {
        Plan {
            descriptor: self.clone(),
            inputs: Vec::with_capacity(self.read_ports.len()),
        }
    }
}
impl Plan {
    pub fn invalidate(&mut self) {
        self.inputs.clear();
    }
}
impl Simulator {
    /// Queue pure read outputs. All memories in this pass see committed networks.
    pub(crate) fn stable_memory_outputs(&mut self) -> usize {
        let count = self
            .stable_plan
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .memories
            .len();
        if count == 0 {
            return 0;
        }
        let mut scratch = [Value::filled(0, Bit::Unknown); 9];
        let mut evaluated = 0;
        for i in 0..count {
            let read = &mut self
                .stable_plan
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap()
                .memories[i];
            let desc = &read.descriptor;
            let entry = &self.plan.memories[desc.entry];
            let c = &self.circuit.components[entry.component];
            if !read.inputs.is_empty()
                && read
                    .inputs
                    .iter()
                    .zip(&desc.read_ports)
                    .all(|(&value, &port)| value == entry.port(port, &self.values))
            {
                continue;
            }
            let ports = entry.sample_state(&self.values, &mut scratch);
            let value = self
                .memories
                .by_slot_mut(desc.slot)
                .read(&c.memory_logic().expect("RAM configuration"), ports);
            read.inputs.clear();
            read.inputs
                .extend(desc.read_ports.iter().map(|&port| ports[port]));
            let driver = desc.driver;
            self.schedule_indexed(driver, value);
            evaluated += 1;
        }
        evaluated
    }
    /// Sample writes only after the whole design has settled, and without committing
    /// any output. A hidden word change must still schedule another pure read pass.
    pub(crate) fn stable_sample_memories(&mut self, changes: Option<&WorkSet>) -> (usize, bool) {
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        let mut sampled = 0;
        let mut changed = false;
        if plan.memories.is_empty() {
            return (0, false);
        }
        let mut scratch = [Value::filled(0, Bit::Unknown); 9];
        for read in &mut plan.memories {
            let desc = &read.descriptor;
            let entry = &self.plan.memories[desc.entry];
            let c = &self.circuit.components[entry.component];
            if !entry.affected(changes) {
                continue;
            }
            sampled += 1;
            if self.memories.by_slot_mut(desc.slot).sample(
                &c.memory_logic().expect("RAM configuration"),
                entry.sample_state(&self.values, &mut scratch),
            ) {
                read.invalidate();
                changed = true;
            }
        }
        (sampled, changed)
    }
}
