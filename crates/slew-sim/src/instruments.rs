//! Instance-local tick sources and observers. Breakpoints only see the
//! committed network after the entire Stable closure has converged.
use crate::{Simulator, Value, engine::States};
use slew_core::{BreakpointMode, Circuit, Id, Kind, ResetPulseOptions};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakpointHit {
    pub instance_path: Vec<Id>,
    pub component: Id,
    pub label: String,
    pub message: String,
    pub mode: BreakpointMode,
    pub actual: Value,
    /// The configured active bit for Trigger, or the expected bus for AssertEqual.
    pub expected: Value,
    pub hit_count: u64,
}

#[derive(Clone)]
struct Observer {
    armed: bool,
    active_now: bool,
    hit_count: u64,
}

impl Default for Observer {
    fn default() -> Self {
        Self {
            armed: true,
            active_now: false,
            hit_count: 0,
        }
    }
}

#[derive(Clone)]
struct Pulse {
    options: ResetPulseOptions,
    remaining_ticks: u32,
}

impl Pulse {
    fn drive(&self) -> Value {
        Value::known(
            1,
            u32::from((self.remaining_ticks > 0) == self.options.active_high),
        )
    }
}

#[derive(Default, Clone)]
pub(crate) struct Instruments {
    pulses: States<Pulse>,
    observers: States<Observer>,
    hits: Vec<BreakpointHit>,
}

impl Instruments {
    pub fn buffer_bytes(&self) -> usize {
        size_of_val(self.pulses.entries())
            + size_of_val(self.observers.entries())
            + self.hits.capacity() * size_of::<BreakpointHit>()
            + self
                .hits
                .iter()
                .map(|h| {
                    h.instance_path.capacity() * size_of::<Id>()
                        + h.label.capacity()
                        + h.message.capacity()
                })
                .sum::<usize>()
    }

    pub fn has_pulses(&self) -> bool {
        !self.pulses.entries().is_empty()
    }

    pub fn has_active_pulses(&self) -> bool {
        self.pulses
            .entries()
            .iter()
            .any(|(_, p)| p.remaining_ticks > 0)
    }

    pub fn adapt(&mut self, circuit: &Circuit) {
        let mut previous = self.pulses.take();
        let mut observers = self.observers.take();
        self.hits.clear();
        self.pulses = circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::ResetPulse)
            .map(|c| {
                let options = c.reset_pulse;
                let pulse = previous
                    .remove(&c.id)
                    .filter(|p| p.options == options)
                    .unwrap_or(Pulse {
                        options,
                        remaining_ticks: options.ticks.clamp(1, 65_535),
                    });
                (c.id, pulse)
            })
            .collect();
        self.observers = circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Breakpoint)
            .map(|c| (c.id, observers.remove(&c.id).unwrap_or_default()))
            .collect();
    }
}

impl Simulator {
    pub fn reset_pulse_remaining(&self, id: Id) -> Option<u32> {
        Some(self.instruments.pulses.get(&id)?.remaining_ticks)
    }

    /// Reload this instance and stage the active drive for the next Stable batch.
    pub fn trigger_reset_pulse(&mut self, id: Id) -> bool {
        let Some(pulse) = self.instruments.pulses.get_mut(&id) else {
            return false;
        };
        pulse.remaining_ticks = pulse.options.ticks.clamp(1, 65_535);
        let drive = pulse.drive();
        self.schedule(id, drive);
        self.limited = false;
        self.progress.restart();
        true
    }

    pub(crate) fn initialize_pulses(&mut self) {
        self.pending.extend(
            self.instruments
                .pulses
                .entries()
                .iter()
                .map(|(id, p)| ((*id, 0), p.drive())),
        );
    }

    pub(crate) fn tick_pulses(&mut self) -> bool {
        let mut mutated = false;
        for i in 0..self.instruments.pulses.entries().len() {
            let id = self.instruments.pulses.entries()[i].0;
            let pulse = self.instruments.pulses.by_slot_mut(i);
            if pulse.remaining_ticks > 0 {
                mutated = true;
                pulse.remaining_ticks -= 1;
                if pulse.remaining_ticks == 0 {
                    let drive = pulse.drive();
                    self.schedule(id, drive);
                }
            }
        }
        mutated
    }

    /// Unconsumed hits at settled boundaries for this circuit configuration.
    pub fn breakpoint_hits(&self) -> &[BreakpointHit] {
        &self.instruments.hits
    }

    pub fn take_breakpoint_hits(&mut self) -> Vec<BreakpointHit> {
        std::mem::take(&mut self.instruments.hits)
    }

    /// The current level at the last settled boundary, independent of the hit queue.
    pub fn is_breakpoint_active(&self, id: Id) -> bool {
        self.instruments
            .observers
            .get(&id)
            .is_some_and(|s| s.active_now)
    }

    pub(crate) fn observe_breakpoints(&mut self, path: &[Id]) -> bool {
        let mut mutated = false;
        for entry in &self.plan.breakpoints {
            let c = &self.circuit.components[entry.component];
            let options = &c.breakpoint;
            let state = self
                .instruments
                .observers
                .get_mut(&c.id)
                .expect("compiled breakpoint");
            let actual = entry.port(0, &self.values);
            let (expected, condition) = match options.mode {
                BreakpointMode::Trigger => {
                    let active = Value::known(1, u32::from(options.active_high));
                    (active, actual == active)
                }
                BreakpointMode::AssertEqual => {
                    let expected = entry.port(1, &self.values);
                    let enabled = !entry.connected(2)
                        || entry.port(2, &self.values).bit(0) != crate::Bit::Zero;
                    (expected, enabled && actual != expected)
                }
            };
            let active = options.enabled && condition;
            mutated |= state.active_now != active;
            state.active_now = active;
            if state.active_now && state.armed {
                mutated = true;
                state.hit_count = state.hit_count.saturating_add(1);
                self.instruments.hits.push(BreakpointHit {
                    instance_path: path.to_vec(),
                    component: c.id,
                    label: c.label.clone(),
                    message: options.message.clone(),
                    mode: options.mode,
                    actual,
                    expected,
                    hit_count: state.hit_count,
                });
            }
            state.armed = !state.active_now;
        }
        mutated
    }
}
