//! Deterministic driver batches and component scheduling. Preserve gather-before-mutate order.
use crate::{
    Bit, Simulator, Value, arithmetic, bus, gates, memory, network, parity, pla, plexers,
    transistors,
};
use slew_core::{Extension, Id, Kind};

impl Simulator {
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if enabled && self.limited {
            self.limited = false;
            self.progress.restart();
        }
    }
    pub fn steps(&self) -> u64 {
        self.progress.steps()
    }
    pub fn pending_count(&self) -> usize {
        self.dense
            .as_ref()
            .map_or_else(|| self.pending.len(), |d| d.count)
    }
    pub fn limited(&self) -> bool {
        self.limited
    }
    pub(crate) fn schedule(&mut self, id: Id, value: Value) {
        self.drive_port((id, 0), value);
    }
    pub(crate) fn drive_port(&mut self, port: network::Port, value: Value) {
        if let Some(dense) = &mut self.dense {
            dense.schedule(&self.resolution, self.network.driver_indices[&port], value);
            return;
        }
        if self.drives.get(&port) == Some(&value) {
            self.pending.remove(&port);
        } else {
            self.pending.insert(port, value);
        }
    }
    pub(crate) fn schedule_components(
        &mut self,
        initializing: bool,
        changed: Option<&crate::work::WorkSet>,
    ) {
        let outputs: Vec<_> = self
            .plan
            .single
            .iter()
            .filter(|entry| entry.affected(changed))
            .map(|entry| {
                let c = &self.circuit.components[entry.component];
                let read = |index| entry.port(index, &self.values);
                let output = match c.kind {
                    Kind::Parity(_) => {
                        let inputs: Vec<_> = (1..=usize::from(c.input_count()))
                            .map(|i| entry.connected(i).then(|| read(i)))
                            .collect();
                        parity::evaluate(
                            &c.parity_logic().expect("matched component kind"),
                            &inputs,
                        )
                    }
                    Kind::Gate(gate) => {
                        let inputs: Vec<_> = (1..=usize::from(c.input_count()))
                            .map(|i| (gate.unary() || entry.connected(i)).then(|| read(i)))
                            .collect();
                        gates::evaluate(&c.gate_logic().expect("matched component kind"), &inputs)
                    }
                    Kind::ControlledBuffer | Kind::ControlledInverter => bus::evaluate(
                        &c.controlled_logic().expect("matched component kind"),
                        read(1),
                        read(2).bit(0),
                    ),
                    Kind::Transistor | Kind::TransmissionGate => transistors::evaluate(
                        c,
                        read(1),
                        read(2).bit(0),
                        entry
                            .optional_port(3, &self.values)
                            .map_or(Bit::Unknown, |v| v.bit(0)),
                    ),
                    Kind::PlaRom => pla::evaluate(&c.pla, read(1), read(2).bit(0)),
                    Kind::Constant => Value::known(c.bits, c.constant),
                    Kind::Power => Value::filled(c.bits, Bit::One),
                    Kind::Ground => Value::known(c.bits, 0),
                    Kind::BitExtender => {
                        let input = read(1);
                        let extra = match c.extension {
                            Extension::Zero => Bit::Zero,
                            Extension::One => Bit::One,
                            Extension::Sign => input.bit(input.width() - 1),
                            Extension::Input => read(2).bit(0),
                        };
                        Value::from_bits((0..c.bits.clamp(1, 32)).map(|i| {
                            if i < input.width() {
                                input.bit(i)
                            } else {
                                extra
                            }
                        }))
                    }
                    _ => unreachable!("compiled single-output component"),
                };
                (c.id, output)
            })
            .collect();
        for (id, value) in outputs {
            self.schedule(id, value);
        }
        let multiple_outputs: Vec<_> = self
            .plan
            .multiple
            .iter()
            .filter(|entry| entry.affected(changed))
            .flat_map(|entry| {
                let c = &self.circuit.components[entry.component];
                let ports = entry.sample(&self.values);
                let outputs = match c.kind {
                    Kind::Arithmetic(_) => arithmetic::evaluate(
                        &c.arithmetic_logic().expect("matched component kind"),
                        &ports,
                    ),
                    _ => plexers::evaluate(
                        &c.plexer_logic().expect("matched component kind"),
                        &ports,
                    ),
                };
                outputs
                    .into_iter()
                    .map(|(i, v)| ((c.id, i), v))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (port, value) in multiple_outputs {
            self.drive_port(port, value);
        }
        self.schedule_decoders(initializing, changed);
        self.schedule_controls(changed);
        self.schedule_storage(changed);
        self.schedule_plugins(None, changed);
        self.update_displays(changed);
        self.schedule_memories(changed);
        self.schedule_terminals(changed);
    }
    pub(crate) fn schedule_memories(&mut self, changed: Option<&crate::work::WorkSet>) {
        let samples: Vec<_> = self
            .plan
            .memories
            .iter()
            .filter(|entry| entry.affected(changed))
            .map(|entry| (entry.component, entry.sample(&self.values)))
            .collect();
        for (index, ports) in samples {
            let c = &self.circuit.components[index];
            let config = c.memory_logic().expect("memory configuration");
            let output = if c.kind == Kind::Rom {
                memory::rom(&config, &c.memory.contents, &ports)
            } else {
                self.memories
                    .get_mut(&c.id)
                    .expect("RAM state")
                    .evaluate(&config, &ports)
            };
            self.drive_port((c.id, 0), output);
        }
    }
    pub(crate) fn schedule_storage(
        &mut self,
        changed: Option<&crate::work::WorkSet>,
    ) -> (usize, bool) {
        let mut repeat = false;
        let mut sampled = 0;
        let mut scratch = [Value::filled(0, Bit::Unknown); 9];
        // All reads use the unchanged resolved snapshot. Scheduling writes
        // only to pending slots, so no later reader can observe them yet.
        for index in 0..self.plan.storage.len() {
            let entry = &self.plan.storage[index];
            if !entry.affected(changed) {
                continue;
            }
            sampled += 1;
            let c = &self.circuit.components[entry.component];
            let id = c.id;
            let ports = entry.sample_state(&self.values, &mut scratch);
            let bound = self.dense.as_ref().map(|d| d.storage(index));
            let state = if let Some(b) = bound {
                self.storage.by_slot_mut(b.slot)
            } else {
                self.storage.get_mut(&id).expect("sequential state")
            };
            // A masked level output (or a narrow random output) can conceal
            // another transition even if no resolved net changes.
            let output = if entry.per_batch {
                let before = (state.value, state.random);
                let output = state.evaluate(c, ports);
                repeat |= before != (state.value, state.random);
                output
            } else {
                state.evaluate(c, ports)
            };
            let secondary = match c.kind {
                Kind::Counter => Some((5, state.carry(c, ports))),
                Kind::FlipFlop(_) | Kind::Latch(_) => {
                    Some((1, Value::known(1, output.number().unwrap_or(0) ^ 1)))
                }
                _ => None,
            };
            if let Some(b) = bound {
                self.schedule_indexed(b.output, output);
                if let Some((_, value)) = secondary {
                    self.schedule_indexed(b.secondary.unwrap(), value);
                }
            } else {
                self.drive_port((id, 0), output);
                if let Some((port, value)) = secondary {
                    self.drive_port((id, port), value);
                }
            }
        }
        (sampled, repeat)
    }
    /// Resolve a driver batch without evaluating any component or sampling state.
    pub(crate) fn commit_pending(&mut self) -> bool {
        if let Some(dense) = &mut self.dense {
            return dense.commit(
                &self.network,
                &mut self.resolution,
                &mut self.values,
                &mut self.changed_nets,
            );
        }
        if self.pending.is_empty() {
            return false;
        }
        let pending = std::mem::take(&mut self.pending);
        self.resolution.update(
            &self.network,
            pending.iter().map(|(port, value)| (*port, Some(*value))),
            &mut self.values,
            &mut self.changed_nets,
        );
        self.drives.extend(pending);
        true
    }
    /// Commit one batch of driver changes, then schedule resulting component changes.
    pub fn step(&mut self) -> bool {
        if std::mem::take(&mut self.refresh_event_rasters) {
            self.refresh_event_rasters();
        }
        if self.pending_count() == 0 {
            return false;
        }
        self.restore_event_drives();
        if self.limited || !self.commit_pending() {
            return false;
        }
        self.invalidate_stable_values();
        let changed = std::mem::take(&mut self.changed_nets);
        let initializing = std::mem::take(&mut self.initial_batch);
        self.schedule_components(false, (!initializing).then_some(&changed));
        self.changed_nets = changed;
        if self.progress.record_batch(!self.pending.is_empty()) {
            self.limited = true;
            self.enabled = false;
        }
        true
    }
    /// A caller-chosen frame budget; no wall clock or UI dependency.
    pub fn advance(&mut self, budget: usize) {
        if self.enabled {
            for _ in 0..budget {
                if !self.step() {
                    break;
                }
            }
        }
    }
}
