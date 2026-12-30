//! Settled observations for hosts that can park automatic clocks.
use super::{Id, ProjectSimulator};
use crate::packed::Packed;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

const MAX_PERIOD: u64 = 4096;

/// Explicit plugin state at one settled clock phase. Flat buffers let an
/// active tick discard the whole baseline in constant time.
pub struct PluginStateSnapshot {
    entries: Vec<PluginEntry>,
    paths: Vec<Id>,
    bytes: Vec<u8>,
}

struct PluginEntry {
    path: Range<usize>,
    id: Id,
    state: Range<usize>,
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl ProjectSimulator {
    /// Consume built-in mutations and active plugin commits across Stable batches.
    pub fn take_state_mutated(&mut self) -> bool {
        std::mem::take(&mut self.state_mutated)
    }

    /// Consume silent, output-preserving plugin commits at a fixed point.
    pub fn take_plugin_history_mutated(&mut self) -> bool {
        std::mem::take(&mut self.plugin_history_mutated)
    }

    /// Capture only the active hierarchy, in instance path and component ID
    /// order. Check the aggregate state budget before copying any bytes.
    pub fn capture_plugin_states(&self, max_bytes: usize) -> Option<PluginStateSnapshot> {
        let mut remaining = max_bytes;
        let mut count = 0;
        let mut path_ids = 0;
        let instances = self
            .states
            .iter()
            .filter(|(_, instance)| !instance.sim.plugin_states.is_empty());
        for (path, instance) in instances.clone() {
            path_ids += path.len();
            count += instance.sim.plugin_states.len();
            for state in instance.sim.plugin_states.values() {
                remaining = remaining.checked_sub(state.state_bytes().len())?;
            }
        }
        let mut snapshot = PluginStateSnapshot {
            entries: Vec::with_capacity(count),
            paths: Vec::with_capacity(path_ids),
            bytes: Vec::with_capacity(max_bytes - remaining),
        };
        if count == 0 {
            return Some(snapshot);
        }
        for (path, instance) in instances {
            let start = snapshot.paths.len();
            snapshot.paths.extend_from_slice(path);
            for (&id, state) in &instance.sim.plugin_states {
                let offset = snapshot.bytes.len();
                snapshot.bytes.extend_from_slice(state.state_bytes());
                snapshot.entries.push(PluginEntry {
                    path: start..snapshot.paths.len(),
                    id,
                    state: offset..snapshot.bytes.len(),
                });
            }
        }
        Some(snapshot)
    }

    /// Check every identity and byte, including empty states, without copying.
    pub fn plugin_states_match(&self, baseline: &PluginStateSnapshot) -> bool {
        let mut entries = baseline.entries.iter();
        for (path, instance) in &self.states {
            for (&id, state) in &instance.sim.plugin_states {
                let Some(entry) = entries.next() else {
                    return false;
                };
                if entry.id != id
                    || &baseline.paths[entry.path.clone()] != path
                    || &baseline.bytes[entry.state.clone()] != state.state_bytes()
                {
                    return false;
                }
            }
        }
        entries.next().is_none()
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
