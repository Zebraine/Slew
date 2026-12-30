//! Interactive mutations of instance state; no document editing or wall clock.
use crate::{Simulator, Value, pins};
use slew_core::{Id, Kind};

impl Simulator {
    pub fn input(&self, id: Id) -> Option<Value> {
        self.inputs.get(&id).copied()
    }
    pub fn set_input(&mut self, id: Id, number: u32) {
        if let Some(value) = self.input(id) {
            self.set_input_value(id, Value::known(value.width(), number));
        }
    }
    pub(crate) fn set_input_value(&mut self, id: Id, value: Value) {
        let Some(input) = self.inputs.get_mut(&id) else {
            return;
        };
        if *input == value {
            return;
        }
        *input = value;
        self.limited = false;
        self.progress.restart();
        // Only switches need special scheduling. Pin stimuli need not
        // search the entire document for a component on every change.
        let control = self
            .plan
            .controls
            .iter()
            .map(|entry| &self.circuit.components[entry.component])
            .find(|c| c.id == id);
        match control.map(|c| c.kind) {
            Some(Kind::Switch) => {
                self.schedule_controls(None);
                if value.number() == Some(1)
                    && self
                        .port_value(id, 1)
                        .is_some_and(|v| v.contains(crate::Bit::Error))
                    && let Some(Ok(plan)) = &mut self.stable_plan
                {
                    plan.switch_closed = true;
                }
            }
            Some(Kind::DipSwitch) => self.schedule_controls(None),
            _ => self.schedule(id, value),
        }
    }
    pub(crate) fn external_input(&mut self, id: Id, value: Value) {
        if let Some(input) = self.inputs.get_mut(&id)
            && *input != value
        {
            // A three-state pin initially receiving all X retains X, even with a pull.
            // Pulls apply when an external value changes the pin's current state.
            let value = pins::pulled(self.circuit.component(id).expect("interface pin"), value);
            *input = value;
            self.schedule(id, value);
        }
    }
    pub fn set_memory_word(&mut self, id: Id, address: u32, value: u32) {
        if let Some(end) = address.checked_add(1) {
            self.fill_memory(id, address, end, value);
        }
    }
    pub fn fill_memory(&mut self, id: Id, start: u32, end: u32, value: u32) {
        let Some(state) = self.memories.get_mut(&id) else {
            return;
        };
        if !state.fill(start, end, value) {
            return;
        }
        self.memory_changed();
    }
    fn memory_changed(&mut self) {
        self.invalidate_stable_values();
        self.needs_evaluation = true;
        self.limited = false;
        self.progress.restart();
    }
    pub fn clear_memory(&mut self, id: Id) {
        let Some(state) = self.memories.get_mut(&id) else {
            return;
        };
        state.clear();
        self.memory_changed();
    }
    /// Replace a RAM image atomically, then schedule one propagation pass.
    pub fn replace_memory(&mut self, id: Id, contents: slew_core::MemoryContents) -> bool {
        let Some(state) = self.memories.get_mut(&id) else {
            return false;
        };
        state.replace_contents(contents);
        self.memory_changed();
        true
    }
    /// Tick controls are useful for clock sources and for display persistence.
    pub fn has_clocks(&self) -> bool {
        self.plan.has_clocks
    }
    /// Queue a tick only on a settled network, so separate edges cannot collapse into one batch.
    pub fn tick(&mut self) -> bool {
        if self.pending_count() != 0 || self.limited {
            return false;
        }
        self.tick_clocks();
        self.has_clocks()
    }
    pub(crate) fn tick_clocks(&mut self) -> bool {
        let pulses = self.tick_pulses();
        self.display_ticks = self.display_ticks.saturating_add(1);
        let (_, displays) = self.update_displays(None);
        for i in 0..self.plan.clocks.len() {
            let index = self.plan.clocks[i];
            let c = &self.circuit.components[self.plan.storage[index].component];
            let bound = self.dense.as_ref().map(|d| d.storage(index));
            let state = if let Some(b) = bound {
                self.storage.by_slot_mut(b.slot)
            } else {
                self.storage.get_mut(&c.id).unwrap()
            };
            state.tick(c);
            let value = state.value;
            if let Some(b) = bound {
                self.schedule_indexed(b.output, value);
            } else {
                self.drive_port((c.id, 0), value);
            }
        }
        pulses || displays
    }
    pub fn poke_clock(&mut self, id: Id) {
        if self
            .circuit
            .component(id)
            .is_some_and(|c| c.kind == Kind::Clock)
        {
            let state = self.storage.get_mut(&id).unwrap();
            state.toggle();
            let value = state.value;
            self.drive_port((id, 0), value);
            self.limited = false;
            self.progress.restart();
        }
    }
    pub fn toggle_stored(&mut self, id: Id) {
        if self
            .circuit
            .component(id)
            .is_some_and(|c| matches!(c.kind, Kind::FlipFlop(_) | Kind::Latch(_)))
        {
            self.storage.get_mut(&id).unwrap().toggle();
            // Apply asserted asynchronous controls and output scheduling through the same path.
            self.schedule_storage(None);
            self.limited = false;
            self.progress.restart();
        }
    }
}
