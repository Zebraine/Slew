//! Optional per-runtime commit notifications. A consumer supplies net prefixes
//! in its own instance order and drains their union at observation boundaries.
use super::*;
use crate::{
    network::{Network, Route},
    work::WorkSet,
};

#[derive(Default)]
pub(crate) struct Changes {
    local: Option<(usize, WorkSet)>,
    // One slot can drive several inlined instances, including direct aliases
    // of an input slot. Index raw drivers, not their potentially huge fanout.
    slots: Vec<Vec<(usize, Source)>>,
    children: Vec<Child>,
}

#[derive(Clone, Copy)]
enum Source {
    Direct(usize),
    Shared(usize),
}

struct Child {
    instance: usize,
    network: Arc<Network>,
    offset: usize,
    direct: Box<[Option<usize>]>,
    dirty: WorkSet,
}

impl Changes {
    pub(crate) fn buffer_bytes(&self) -> usize {
        size_of::<Self>()
            + self.local.as_ref().map_or(0, |(_, set)| set.buffer_bytes())
            + self.slots.capacity() * size_of::<Vec<(usize, Source)>>()
            + self
                .slots
                .iter()
                .map(|v| v.capacity() * size_of::<(usize, Source)>())
                .sum::<usize>()
            + self.children.capacity() * size_of::<Child>()
            + self
                .children
                .iter()
                .map(|c| c.dirty.buffer_bytes() + size_of_val(&*c.direct))
                .sum::<usize>()
    }

    pub(super) fn reset(&mut self) {
        if let Some((_, dirty)) = &mut self.local {
            dirty.fill();
        }
        self.refresh_children();
    }

    pub(crate) fn commit(&mut self, changed: &[usize]) {
        if let Some((_, dirty)) = &mut self.local {
            for &net in changed {
                dirty.insert_if_present(net);
            }
        }
    }

    pub(crate) fn slot(&mut self, slot: usize) {
        if let Some(drivers) = self.slots.get(slot) {
            for &(index, source) in drivers {
                let child = &mut self.children[index];
                match source {
                    Source::Direct(net) => child.dirty.insert(net),
                    Source::Shared(driver) => {
                        child.network.mark_driver_nets(driver, &mut child.dirty)
                    }
                }
            }
        }
    }

    // The first evaluation can install folded constants or replace a restored
    // canonical snapshot, even when a slot equals its initial value.
    pub(crate) fn refresh_children(&mut self) {
        for child in &mut self.children {
            child.dirty.fill();
        }
    }
}

impl ProjectSimulator {
    /// Counts for the complete validated expansion, without materializing any
    /// inlined circuit or walking its terminals.
    pub fn instance_port_counts(&self) -> impl Iterator<Item = (&[Id], usize)> {
        self.states
            .iter()
            .map(|(path, state)| (path.as_slice(), state.sim.network.ports.len()))
    }

    /// Start a fresh interval for each (instance path, net count) prefix in
    /// `Simulator::signal_nets` order. Empty input disables tracking. Rebind
    /// after synchronization or checkpoint restore. No observer enters a snapshot.
    pub fn track_signal_changes(&mut self, prefixes: &[(&[Id], usize)]) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for &(path, count) in prefixes {
            let state = self.states.get(path).ok_or("Unknown signal instance.")?;
            if !seen.insert(path) || count > state.sim.network.nets.len() {
                return Err("Invalid or repeated instance net prefix.".into());
            }
        }
        self.clear_signal_changes();
        if prefixes.is_empty() {
            return Ok(());
        }
        let template = self.current_template();
        let schedule = template.schedule().ok();
        for (index, &(path, count)) in prefixes.iter().enumerate() {
            if let Some((schedule, projection)) =
                schedule.and_then(|s| s.inlined.get(path).map(|p| (s, p)))
            {
                let network = self.states[path].sim.network.clone();
                let owner = self
                    .states
                    .get_mut(&path[..projection.owner_depth])
                    .unwrap();
                let program = &schedule.programs[&owner.definition].compiled;
                let changes = owner.sim.changes.get_or_insert_default();
                changes
                    .slots
                    .resize_with(program.stats().value_slots, Vec::new);
                // Use the same fast path as dense resolution for unaliased
                // buses. Shared nets still resolve every driver and pull.
                let mut direct = vec![None; count].into_boxed_slice();
                for driver in 0..network.drivers.len() {
                    let source = match network.route(driver) {
                        Route::Direct { net, .. } if net >= count => continue,
                        Route::Direct { net, .. } => {
                            direct[net] = Some(projection.offset + driver);
                            Source::Direct(net)
                        }
                        Route::Shared(_) => Source::Shared(driver),
                    };
                    let slot = program.hidden_slot(projection.offset + driver);
                    changes.slots[slot].push((changes.children.len(), source));
                }
                changes.children.push(Child {
                    instance: index,
                    network,
                    offset: projection.offset,
                    direct,
                    dirty: WorkSet::reserved(count),
                });
            } else {
                let changes = self
                    .states
                    .get_mut(path)
                    .unwrap()
                    .sim
                    .changes
                    .get_or_insert_default();
                changes.local = Some((index, WorkSet::reserved(count)));
            }
        }
        Ok(())
    }

    pub(super) fn clear_signal_changes(&mut self) {
        for state in self.states.values_mut() {
            state.sim.changes = None;
        }
    }

    /// Visit dirty nets once in unspecified order with the caller's prefix
    /// index, local net index, final committed value and terminal membership.
    /// A net may have returned to its previous value between drains.
    pub fn drain_signal_changes(
        &mut self,
        mut visit: impl FnMut(usize, usize, Value, &[(Id, usize)]),
    ) {
        for state in self.states.values_mut() {
            let sim = &mut state.sim;
            let Some(mut changes) = sim.changes.take() else {
                continue;
            };
            if let Some((instance, dirty)) = &mut changes.local {
                for &net in &dirty.items {
                    visit(
                        *instance,
                        net,
                        sim.values[net],
                        &sim.network.nets[net].ports,
                    );
                }
                dirty.clear();
            }
            if !changes.children.is_empty()
                && let Some(values) = sim.stable_values()
            {
                for child in &mut changes.children {
                    for &net in &child.dirty.items {
                        let value = match child.direct[net] {
                            Some(driver) => values.hidden_drive(driver),
                            None => child.network.projected_value(net, |driver, bit| {
                                values.hidden_bit(child.offset + driver, bit)
                            }),
                        };
                        visit(child.instance, net, value, &child.network.nets[net].ports);
                    }
                    child.dirty.clear();
                }
            }
            sim.changes = Some(changes);
        }
    }
}
