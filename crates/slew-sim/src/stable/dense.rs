//! Private stable storage. Resolution already owns the committed driver
//! vector while the indexed layout is active.
use super::*;
use crate::{
    budget::{Estimate, Lease},
    network::{Network, Resolution, Route},
};

#[derive(Clone, Copy)]
pub(crate) struct Storage {
    pub slot: usize,
    pub output: usize,
    pub secondary: Option<usize>,
}
pub(super) struct Layout {
    pub storage: Vec<Storage>,
    routes: Vec<Route>,
    inputs: Vec<usize>,
    outputs: Vec<usize>,
    _lease: Lease,
}
impl Layout {
    pub(crate) fn buffer_bytes(&self) -> usize {
        self._lease.bytes()
    }
    pub fn compile(
        sim: &Simulator,
        compiled: &crate::combinational::CompiledCircuit,
        input_drivers: &[usize],
    ) -> Option<Arc<Self>> {
        let mut budget = Estimate::default();
        let n = sim.network.drivers.len();
        let slots = compiled.stats().value_slots;
        budget.array::<Self>(1)?;
        budget.array::<Route>(n)?;
        budget.array::<usize>(n)?;
        budget.array::<usize>(slots)?;
        budget.array::<Storage>(sim.plan.storage.len())?;
        let lease = budget.reserve()?;
        let mut ids: Vec<_> = sim
            .plan
            .storage
            .iter()
            .map(|e| sim.circuit.components[e.component].id)
            .collect();
        ids.sort_unstable();
        let storage = sim
            .plan
            .storage
            .iter()
            .map(|entry| {
                let c = &sim.circuit.components[entry.component];
                let secondary = match c.kind {
                    Kind::Counter => Some(5),
                    Kind::FlipFlop(_) | Kind::Latch(_) => Some(1),
                    _ => None,
                };
                Storage {
                    slot: ids.binary_search(&c.id).expect("sequential state"),
                    output: sim.network.driver_indices[&(c.id, 0)],
                    secondary: secondary.map(|port| sim.network.driver_indices[&(c.id, port)]),
                }
            })
            .collect();
        let mut inputs = vec![usize::MAX; n];
        for (i, &driver) in input_drivers.iter().enumerate() {
            inputs[driver] = i;
        }
        let mut outputs = vec![usize::MAX; slots];
        for (port, slot) in compiled.output_slots() {
            outputs[slot] = *sim.network.driver_indices.get(&port)?;
        }
        Some(Arc::new(Self {
            storage,
            inputs,
            outputs,
            routes: (0..n).map(|d| sim.network.route(d)).collect(),
            _lease: lease,
        }))
    }
}

pub(crate) struct Dense {
    pub(super) layout: Arc<Layout>,
    pending: Vec<Option<Value>>,
    queued: WorkSet,
    pub count: usize,
    pub(super) dirty_inputs: Vec<usize>,
    pub changed: WorkSet,
    _lease: Lease,
}
impl Dense {
    pub(crate) fn buffer_bytes(&self) -> usize {
        self._lease.bytes()
    }
    pub fn storage(&self, index: usize) -> Storage {
        self.layout.storage[index]
    }
    pub(super) fn compile(sim: &Simulator, plan: &Plan) -> Option<Box<Self>> {
        let layout = plan.template.layout.as_ref()?.clone();
        let mut budget = Estimate::default();
        let n = sim.network.drivers.len();
        let nets = sim.network.nets.len();
        budget.array::<Self>(1)?;
        budget.array::<Option<Value>>(n)?;
        budget.array::<(bool, usize)>(n)?;
        budget.array::<usize>(plan.template.input_drivers.len())?;
        budget.array::<(bool, usize)>(nets)?;
        budget.array::<[crate::packed::Packed; 2]>(plan.template.stats.value_slots)?;
        let lease = budget.reserve()?;
        let mut dense = Box::new(Self {
            layout,
            pending: vec![None; n],
            queued: WorkSet::reserved(n),
            count: 0,

            dirty_inputs: Vec::with_capacity(plan.template.input_drivers.len()),

            changed: WorkSet::reserved(nets),
            _lease: lease,
        });
        for (port, &value) in &sim.pending {
            let driver = *sim.network.driver_indices.get(port)?;
            dense.pending[driver] = Some(value);
            dense.queued.insert(driver);
            dense.count += 1;
        }
        Some(dense)
    }
    pub fn schedule(&mut self, resolution: &Resolution, driver: usize, value: Value) {
        let pending = &mut self.pending[driver];
        if resolution.drive(driver) == Some(value) {
            self.count -= usize::from(pending.take().is_some());
        } else if pending.replace(value).is_none() {
            self.queued.insert(driver);
            self.count += 1;
        }
    }
    pub(super) fn pending_value(&self, driver: usize) -> Option<Value> {
        self.pending[driver]
    }
    pub fn pending(&self) -> impl Iterator<Item = (usize, Value)> + '_ {
        self.queued
            .items
            .iter()
            .filter_map(|&i| Some((i, self.pending[i]?)))
    }
    /// The boundary batch has already committed. The evaluator emits each
    /// changed output once, so it is itself a complete, deduplicated batch.
    pub(super) fn commit_outputs(
        &mut self,
        evaluator: &Evaluator,
        network: &Network,
        resolution: &mut Resolution,
        values: &mut [Value],
        changed: &mut WorkSet,
    ) {
        debug_assert_eq!(self.count, 0);
        self.dirty_inputs.clear();
        let updates = evaluator.changed_slots().map(|(slot, value)| {
            let driver = self.layout.outputs[slot];
            debug_assert_eq!(self.layout.inputs[driver], usize::MAX);
            (driver, self.layout.routes[driver], value)
        });
        resolution.update_indexed(network, updates, values, changed);
        for &net in &changed.items {
            self.changed.insert(net);
        }
    }

    pub fn commit(
        &mut self,
        network: &Network,
        resolution: &mut Resolution,
        values: &mut [Value],
        changed: &mut WorkSet,
    ) -> bool {
        if self.count == 0 {
            return false;
        }
        self.dirty_inputs.clear();
        let updates = self.queued.items.iter().filter_map(|&i| {
            let value = self.pending[i].take()?;
            if self.layout.inputs[i] != usize::MAX {
                self.dirty_inputs.push(self.layout.inputs[i]);
            }
            Some((i, self.layout.routes[i], value))
        });
        resolution.update_indexed(network, updates, values, changed);
        self.queued.clear();
        self.count = 0;
        for &net in &changed.items {
            self.changed.insert(net);
        }
        true
    }
}

impl Simulator {
    /// Keep committed and pending drives when releasing an indexed layout.
    pub(crate) fn release_dense(&mut self) {
        if let Some(dense) = self.dense.take() {
            for (driver, &port) in self.network.drivers.iter().enumerate() {
                if let Some(value) = self.resolution.drive(driver) {
                    self.drives.insert(port, value);
                }
            }
            self.pending
                .extend(dense.pending().map(|(i, v)| (self.network.drivers[i], v)));
            self.resolution = Resolution::new(&self.network, &self.drives);
        }
    }

    pub(crate) fn schedule_indexed(&mut self, driver: usize, value: Value) {
        if let Some(dense) = &mut self.dense {
            dense.schedule(&self.resolution, driver, value);
        } else {
            self.drive_port(self.network.drivers[driver], value);
        }
    }
}
