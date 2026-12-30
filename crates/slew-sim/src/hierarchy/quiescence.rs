//! Settled observations for hosts that can park automatic clocks.
use super::ProjectSimulator;
use crate::packed::Packed;
use std::hash::{DefaultHasher, Hash, Hasher};

const MAX_PERIOD: u64 = 4096;

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl ProjectSimulator {
    /// Consume non-clock state changes accumulated across all Stable batches.
    pub fn take_state_mutated(&mut self) -> bool {
        std::mem::take(&mut self.state_mutated)
    }

    /// Number of ticks needed to revisit every clock phase. Timed devices
    /// and impractically long joint periods preclude a sleep decision.
    pub fn quiescence_period(&self) -> Option<u64> {
        let mut period = 1;
        for instance in self.states.values() {
            let sim = &instance.sim;
            if sim.has_wall_clock_plugins()
                || sim.instruments.has_active_pulses()
                || sim.has_active_persistence()
            {
                return None;
            }
            for &clock in &sim.plan.clocks {
                let timing = &sim.circuit.components[sim.plan.storage[clock].component].sequential;
                let cycle =
                    u64::from(timing.low_ticks.max(1)) + u64::from(timing.high_ticks.max(1));
                period = (period / gcd(period, cycle)).checked_mul(cycle)?;
                if period > MAX_PERIOD {
                    return None;
                }
            }
        }
        Some(period)
    }

    /// Compare presentation between quiet, settled ticks of the same topology.
    /// Avoid materializing inlined logic unless it actually contains an observer.
    pub fn visible_output_fingerprint(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        for (path, instance) in &self.states {
            let plan = &instance.sim.plan;
            let pins = if path.is_empty() {
                plan.output_pins.as_slice()
            } else {
                &[]
            };
            if pins.is_empty()
                && plan.indicators.is_empty()
                && plan.matrices.is_empty()
                && plan.plugins.is_empty()
            {
                continue;
            }
            let sim = self.view(path).expect("active instance");
            for entry in pins.iter().chain(&plan.indicators).chain(&plan.matrices) {
                for value in entry.values(&sim.values) {
                    Packed::from(value).hash(&mut hash);
                }
            }
            for matrix in sim.matrices.values() {
                for active in matrix.persistence(sim.display_ticks) {
                    active.hash(&mut hash);
                }
            }
            sim.hash_plugin_outputs(&mut hash);
        }
        hash.finish()
    }
}
