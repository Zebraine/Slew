//! Settled runtime snapshots in the immutable expansion's instance order.
use super::*;
use crate::{
    displays, engine, memory, network, plugins, progress::Propagation, sequential, terminal,
    work::WorkSet,
};
use slew_core::Point;
use slew_plugin::Registry;

/// A reusable snapshot of all active instances. Cloning shares the immutable
/// snapshot, never live stores, evaluator slots or mutable guest data.
#[derive(Clone)]
pub struct ProjectCheckpoint(Arc<Snapshot>);

/// A one-use undo point for a command on a bound runtime. It can include
/// pending drives and therefore cannot be published or forked as a checkpoint.
pub struct Savepoint(ProjectCheckpoint);

impl Savepoint {
    pub fn rollback(self, sim: &mut ProjectSimulator) -> Result<(), String> {
        if !sim
            .template
            .as_ref()
            .is_some_and(|t| t.shares_compilation(self.0.template()))
        {
            return Err("Runtime compilation changed during the command.".into());
        }
        sim.restore(&self.0)
    }
}

struct Snapshot {
    headless: bool,
    defer_visuals: bool,
    template: CompiledTemplate,
    states: Vec<State>,
    ticks: u64,
    enabled: bool,
    limited: bool,
    progress: Propagation,
    error: Option<String>,
    stable_active: bool,
}

struct State {
    plugins: BTreeMap<Id, plugins::Snapshot>,
    inputs: BTreeMap<Id, Value>,
    joysticks: BTreeMap<Id, Point>,
    terminals: BTreeMap<Id, terminal::State>,
    matrices: BTreeMap<Id, displays::MatrixState>,
    display_decoders: BTreeMap<Id, [Value; 7]>,
    display_ticks: u64,
    instruments: crate::instruments::Instruments,
    storage: engine::States<sequential::State>,
    memories: engine::States<memory::State>,
    drives: BTreeMap<network::Port, Value>,
    pending: BTreeMap<network::Port, Value>,
    resolution: network::Resolution,
    values: Vec<Value>,
    initial_batch: bool,
    needs_evaluation: bool,
    enabled: bool,
    limited: bool,
    progress: Propagation,
}

// Allow for half-full B-tree nodes, including a small map's first leaf.
pub(super) fn tree_bytes<K, V>(len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (len * 2).max(11) * (size_of::<(K, V)>() + size_of::<usize>())
}
fn map_bytes<K, V>(map: &BTreeMap<K, V>) -> usize {
    tree_bytes::<K, V>(map.len())
}

impl State {
    fn capture(sim: &Simulator) -> Self {
        // Direct dense buses bypass the shared bit cache. Materialize a canonical
        // copy without evicting the live simulator's hot tables or bridge deltas.
        let drives = if sim.dense.is_some() {
            sim.network
                .drivers
                .iter()
                .enumerate()
                .filter_map(|(i, &port)| sim.resolution.drive(i).map(|value| (port, value)))
                .collect()
        } else {
            sim.drives.clone()
        };
        Self {
            plugins: sim
                .plugin_states
                .iter()
                .map(|(&id, state)| (id, state.snapshot()))
                .collect(),
            inputs: sim.inputs.clone(),
            joysticks: sim.joysticks.clone(),
            terminals: sim.terminals.clone(),
            matrices: sim.matrices.clone(),
            display_decoders: sim.display_decoders.clone(),
            display_ticks: sim.display_ticks,
            instruments: sim.instruments.clone(),
            storage: sim.storage.clone(),
            memories: sim.memories.clone(),
            resolution: network::Resolution::new(&sim.network, &drives),
            drives,
            pending: match &sim.dense {
                Some(dense) => dense
                    .pending()
                    .map(|(i, v)| (sim.network.drivers[i], v))
                    .collect(),
                None => sim.pending.clone(),
            },
            values: sim.values.clone(),
            initial_batch: sim.initial_batch,
            needs_evaluation: sim.needs_evaluation,
            enabled: sim.enabled,
            limited: sim.limited,
            progress: sim.progress.clone(),
        }
    }

    fn buffer_bytes(&self) -> usize {
        map_bytes(&self.inputs)
            + self.instruments.buffer_bytes()
            + map_bytes(&self.joysticks)
            + map_bytes(&self.drives)
            + map_bytes(&self.pending)
            + map_bytes(&self.plugins)
            + self
                .plugins
                .values()
                .map(plugins::Snapshot::buffer_bytes)
                .sum::<usize>()
            + map_bytes(&self.display_decoders)
            + map_bytes(&self.matrices)
            + self
                .matrices
                .values()
                .map(displays::MatrixState::buffer_bytes)
                .sum::<usize>()
            + map_bytes(&self.terminals)
            + self
                .terminals
                .values()
                .map(terminal::State::buffer_bytes)
                .sum::<usize>()
            + self.values.capacity() * size_of::<Value>()
            + self.resolution.buffer_bytes()
            + size_of_val(self.storage.entries())
            + size_of_val(self.memories.entries())
            + self
                .memories
                .entries()
                .iter()
                .map(|(_, state)| state.contents().estimated_bytes())
                .sum::<usize>()
    }

    fn restore(&self, sim: &mut Simulator) -> Result<(), String> {
        sim.reset_stable_caches();
        if sim.plugin_states.len() != self.plugins.len() {
            sim.synchronize_plugins(&sim.circuit.clone());
        }
        for (id, saved) in &self.plugins {
            sim.plugin_states
                .get_mut(id)
                .ok_or("Missing plugin component.")?
                .restore(saved, &sim.plugins)?;
        }
        sim.inputs.clone_from(&self.inputs);
        sim.joysticks.clone_from(&self.joysticks);
        sim.terminals.clone_from(&self.terminals);
        sim.matrices.clone_from(&self.matrices);
        sim.display_decoders.clone_from(&self.display_decoders);
        sim.display_ticks = self.display_ticks;
        sim.instruments.clone_from(&self.instruments);
        sim.storage.clone_from(&self.storage);
        sim.memories.clone_from(&self.memories);
        sim.drives.clone_from(&self.drives);
        sim.pending.clone_from(&self.pending);
        sim.resolution.clone_from(&self.resolution);
        sim.values.clone_from(&self.values);
        sim.changed_nets = WorkSet::new(sim.network.nets.len());
        sim.initial_batch = self.initial_batch;
        sim.needs_evaluation = self.needs_evaluation;
        sim.enabled = self.enabled;
        sim.limited = self.limited;
        sim.progress.clone_from(&self.progress);
        Ok(())
    }
}

impl ProjectCheckpoint {
    /// Estimated private bytes excluding the shared project and compilation.
    /// Charge each copy-on-write RAM image in full at its compressed size.
    pub fn estimated_bytes(&self) -> usize {
        size_of::<Snapshot>()
            + self.0.states.capacity() * size_of::<State>()
            + self.0.states.iter().map(State::buffer_bytes).sum::<usize>()
            + self.0.error.as_ref().map_or(0, String::capacity)
    }
    pub fn template(&self) -> &CompiledTemplate {
        &self.0.template
    }
}

impl Simulator {
    fn private_bytes(&self) -> usize {
        map_bytes(&self.inputs)
            + self.instruments.buffer_bytes()
            + map_bytes(&self.joysticks)
            + map_bytes(&self.drives)
            + map_bytes(&self.pending)
            + map_bytes(&self.plugin_states)
            + self
                .plugin_states
                .values()
                .map(plugins::State::buffer_bytes)
                .sum::<usize>()
            + map_bytes(&self.terminals)
            + self
                .terminals
                .values()
                .map(terminal::State::buffer_bytes)
                .sum::<usize>()
            + map_bytes(&self.display_decoders)
            + map_bytes(&self.matrices)
            + self
                .matrices
                .values()
                .map(displays::MatrixState::buffer_bytes)
                .sum::<usize>()
            + self.values.capacity() * size_of::<Value>()
            + self.resolution.buffer_bytes()
            + self.changed_nets.buffer_bytes()
            + self
                .changes
                .as_ref()
                .map_or(0, |changes| changes.buffer_bytes())
            + self.dense.as_ref().map_or(0, |d| d.buffer_bytes())
            + self
                .stable_plan
                .as_ref()
                .and_then(|p| p.as_ref().ok())
                .map_or(0, crate::stable::Plan::buffer_bytes)
            + size_of_val(self.storage.entries())
            + size_of_val(self.memories.entries())
            + self
                .memories
                .entries()
                .iter()
                .map(|(_, m)| m.contents().estimated_bytes())
                .sum::<usize>()
    }
}

impl ProjectSimulator {
    /// Private resident estimate. Count compressed copy-on-write RAM in full,
    /// but exclude the immutable template, document and module images.
    pub fn estimated_bytes(&self) -> usize {
        size_of::<Self>()
            + self.error.as_ref().map_or(0, String::capacity)
            + self
                .views
                .cached()
                .map(|sim| size_of::<Simulator>() + sim.private_bytes())
                .sum::<usize>()
            + self.bridges.len() * size_of::<(Option<Value>, usize)>()
            + std::iter::once(&self.states)
                .chain(self.cached_roots.values().map(|c| &c.states))
                .map(|states| {
                    states
                        .iter()
                        .map(|(p, i)| {
                            size_of::<(Path, Instance)>()
                                + size_of_val(p.as_slice())
                                + i.sim.private_bytes()
                        })
                        .sum::<usize>()
                })
                .sum::<usize>()
    }

    /// Includes a partially completed Stable closure even when the drive queue is empty.
    pub fn is_settled(&self) -> bool {
        self.pending_count() == 0
    }

    pub fn checkpoint(&mut self) -> Result<ProjectCheckpoint, String> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        if self.states.is_empty() {
            return Err("No active simulation root.".into());
        }
        if !self.is_settled() {
            return Err("Simulation has pending propagation.".into());
        }
        let template = self.current_template();
        Ok(self.capture(template))
    }

    /// Only a runtime bound to an immutable compilation supports local rollback.
    pub fn savepoint(&self) -> Option<Savepoint> {
        Some(Savepoint(self.capture(self.template.clone()?)))
    }

    fn capture(&self, template: CompiledTemplate) -> ProjectCheckpoint {
        ProjectCheckpoint(Arc::new(Snapshot {
            headless: self.headless,
            defer_visuals: self.defer_visuals,
            template,
            states: self
                .states
                .keys()
                .map(|path| State::capture(self.view(path).unwrap()))
                .collect(),
            ticks: self.ticks,
            enabled: self.enabled,
            progress: self.progress.clone(),
            limited: self.limited,
            error: self.error.clone(),
            stable_active: self.stable_active,
        }))
    }

    /// Reuse the active component VMs when restoring the same compilation.
    pub fn restore(&mut self, checkpoint: &ProjectCheckpoint) -> Result<(), String> {
        if !self
            .template
            .as_ref()
            .is_some_and(|t| t.shares_compilation(checkpoint.template()))
        {
            *self = Self::from_checkpoint(checkpoint, checkpoint.template().registry())?;
            return Ok(());
        }
        self.clear_signal_changes();
        self.audio_events.clear();
        self.views = views::Views::default();
        let snapshot = &checkpoint.0;
        self.set_headless(snapshot.headless);
        self.set_defer_visuals(snapshot.defer_visuals);
        for (instance, saved) in self.states.values_mut().zip(&snapshot.states) {
            saved.restore(&mut instance.sim)?;
        }
        self.links = links::Cache::default();
        self.cached_roots.clear();
        self.ticks = snapshot.ticks;
        self.state_mutated = false;
        self.plugin_history_mutated = false;
        self.enabled = snapshot.enabled;
        self.limited = snapshot.limited;
        self.progress.clone_from(&snapshot.progress);
        self.error.clone_from(&snapshot.error);
        self.stable_active = snapshot.stable_active;
        Ok(())
    }

    /// Allocate independent stores directly from the template, without reset events.
    pub fn from_checkpoint(
        checkpoint: &ProjectCheckpoint,
        plugins: Registry,
    ) -> Result<Self, String> {
        let mut runtime = checkpoint.template().bind(plugins)?;
        runtime.restore(checkpoint)?;
        Ok(runtime)
    }
}
