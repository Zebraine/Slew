//! Private stable storage. Resolution already owns the committed driver
//! vector. Only the event scheduler needs a second, port-keyed copy.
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
pub(crate) struct Dense {
    pub storage: Vec<Storage>,
    pending: Vec<Option<Value>>,
    queued: WorkSet,
    pub count: usize,
    routes: Vec<Route>,
    inputs: Vec<usize>,
    pub(super) dirty_inputs: Vec<usize>,
    pub(super) outputs: Vec<usize>,
    pub changed: WorkSet,
    _lease: Lease,
}

impl Dense {
    pub(super) fn compile(sim: &Simulator, plan: &Plan) -> Option<Box<Self>> {
        let mut budget = Estimate::default();
        let n = sim.network.drivers.len();
        let nets = sim.network.nets.len();
        let slots = plan.stats.value_slots;
        budget.array::<Self>(1)?;
        budget.array::<Option<Value>>(n)?;
        budget.array::<(bool, usize)>(n)?;
        budget.array::<Route>(n)?;
        budget.array::<usize>(n)?;
        budget.array::<usize>(plan.input_drivers.len())?;
        budget.array::<usize>(slots)?;
        budget.array::<(bool, usize)>(nets)?;
        // Charge both packed program and working slots conservatively even
        // though they replace larger mandatory Value arrays.
        budget.array::<[crate::packed::Packed; 2]>(slots)?;
        budget.array::<Storage>(sim.plan.storage.len())?;
        let lease = budget.reserve()?;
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
                    slot: sim.storage.slot(&c.id).expect("sequential state"),
                    output: sim.network.driver_indices[&(c.id, 0)],
                    secondary: secondary.map(|port| sim.network.driver_indices[&(c.id, port)]),
                }
            })
            .collect();
        let mut inputs = vec![usize::MAX; n];
        for (i, &driver) in plan.input_drivers.iter().enumerate() {
            inputs[driver] = i;
        }
        let mut outputs = vec![usize::MAX; slots];
        for (port, slot) in plan.evaluator.output_slots() {
            outputs[slot] = *sim.network.driver_indices.get(&port)?;
        }
        let mut dense = Box::new(Self {
            storage,
            pending: vec![None; n],
            queued: WorkSet::reserved(n),
            count: 0,
            routes: (0..n).map(|d| sim.network.route(d)).collect(),
            inputs,
            dirty_inputs: Vec::with_capacity(plan.input_drivers.len()),
            outputs,
            changed: WorkSet::reserved(nets),
            _lease: lease,
        });
        // Preserve forced event-resume batches, including unchanged drives.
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
    pub fn pending(&self) -> impl Iterator<Item = (usize, Value)> + '_ {
        self.queued
            .items
            .iter()
            .filter_map(|&i| Some((i, self.pending[i]?)))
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
            if self.inputs[i] != usize::MAX {
                self.dirty_inputs.push(self.inputs[i]);
            }
            Some((i, self.routes[i], value))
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
    /// Restore the event maps and canonical bit cache at a mode boundary only.
    pub(crate) fn restore_event_drives(&mut self) {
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
