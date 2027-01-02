//! Stable execution converges combinational paths before every simultaneous
//! state sample. The propagation budget spans all passes for one stimulus.
mod dense;
mod feedback;
mod iterative;
mod memory;
pub(crate) use dense::Dense;
pub(crate) use feedback::UnaryPaths;
#[cfg(test)]
mod tests;

use crate::combinational::{BoundaryReason, CompileStats, Evaluator, Port};
use crate::work::WorkSet;
use crate::{Bit, PROPAGATION_LIMIT, Simulator, Value};
use slew_core::{Id, Kind};
#[cfg(test)]
use slew_core::{MemoryInterface, Trigger};
use std::sync::Arc;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Topology {
        component: Id,
        reason: BoundaryReason,
    },
    HierarchyRequiresProject(Id),
    InvalidProject(String),
    Plugin {
        component: Id,
        message: String,
    },
    PropagationLimit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub path: Vec<Id>,
    pub reason: Failure,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "stable evaluation at {:?}: {:?}", self.path, self.reason)
    }
}
impl std::error::Error for Error {}

/// A committed state change can be invisible to the electrical network.
/// Only the scheduler's original repeat conditions require another pass.
#[derive(Default)]
pub(crate) struct StateChanges {
    pub mutated: bool,
    pub needs_pass: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub instances: usize,
    /// Instances evaluated inside an ancestor expression program.
    pub inlined_instances: usize,
    pub compiled_nodes: usize,
    pub folded_nodes: usize,
    /// Whole-design combinational passes, including hierarchy bridge convergence.
    pub combinational_passes: usize,
    /// Simultaneous whole-design state samples, not individual component evaluations.
    pub state_samples: usize,
    /// Expression instructions actually evaluated, excluding folded nodes.
    pub evaluated_instructions: usize,
    /// Individual state components sampled across all stable boundaries.
    pub sampled_components: usize,
    /// Actual Wasm output calls; unchanged declared inputs and state are cached.
    pub evaluated_plugins: usize,
    /// Actual Wasm state calls, also included in sampled_components.
    pub sampled_plugins: usize,
    /// Pure RAM reads actually evaluated, excluding unchanged inputs and contents.
    pub evaluated_memories: usize,
}
impl Report {
    pub(crate) fn include(&mut self, stats: CompileStats) {
        self.instances += 1;
        self.compiled_nodes += stats.nodes;
        self.folded_nodes += stats.folded_nodes;
    }
}

pub(crate) struct Template {
    pub(crate) compiled: crate::combinational::CompiledCircuit,
    input_drivers: Vec<usize>,
    iterative: Box<[iterative::Reader]>,
    pub(crate) barrier: Option<(Id, BoundaryReason)>,
    layout: Option<Arc<dense::Layout>>,
    stats: CompileStats,
    pub dependencies: BTreeSet<(Port, Port)>,
    plugins: BTreeMap<Id, Arc<crate::plugins::stable::Descriptor>>,
    memories: Vec<Arc<memory::Descriptor>>,
}
pub(crate) struct Plan {
    template: Arc<Template>,
    evaluator: Evaluator,
    pub plugins: BTreeMap<Id, crate::plugins::stable::Plan>,
    pub plugin_drives: Vec<(Port, Value)>,
    memories: Vec<memory::Plan>,
    materialized: bool,
    state_changes: WorkSet,
    sample_all: bool,
    track_changes: bool,
    repeat_levels: bool,
    pub(crate) switch_closed: bool,
}
impl Template {
    pub(crate) fn plugin_count(&self) -> usize {
        self.plugins.len()
    }

    pub(crate) fn buffer_bytes(&self) -> usize {
        size_of::<Self>()
            + self.compiled.buffer_bytes()
            + size_of_val(&*self.iterative)
            + size_of_val(self.input_drivers.as_slice())
            + self.layout.as_ref().map_or(0, |l| l.buffer_bytes())
            + self.dependencies.len() * 2 * size_of::<(Port, Port)>()
            + self
                .plugins
                .values()
                .map(|p| p.buffer_bytes())
                .sum::<usize>()
            + self.memories.len() * size_of::<memory::Descriptor>()
    }
}
impl Plan {
    pub(crate) fn refresh_tracking(&mut self, plan: &crate::execution::Plan) {
        self.track_changes = self.template.tracks_changes(plan);
    }

    pub(crate) fn buffer_bytes(&self) -> usize {
        let stats = self.template.stats;
        self.plugins
            .values()
            .map(crate::plugins::stable::Plan::buffer_bytes)
            .sum::<usize>()
            + self.plugin_drives.capacity() * size_of::<(Port, Value)>()
            + stats.value_slots * size_of::<crate::packed::Packed>()
            + stats.instructions.div_ceil(64) * size_of::<u64>()
            + stats.output_ports * size_of::<usize>()
            + self.state_changes.buffer_bytes()
            + size_of_val(self.memories.as_slice())
    }
}

impl Template {
    pub(crate) fn compile(sim: &Simulator) -> Result<Self, Failure> {
        let compiled = sim.compile_combinational();
        let analysis = compiled.analysis();
        // Keep the proof barrier even for mismatches confined to interfaces,
        // state, or passive devices that never appear in an expression region.
        let barrier = analysis
            .boundaries
            .iter()
            .find(|b| {
                matches!(
                    b.reason,
                    BoundaryReason::Feedback | BoundaryReason::WidthMismatch
                )
            })
            .map(|b| (b.component, b.reason))
            .or_else(|| {
                sim.network
                    .nets
                    .iter()
                    .find(|net| net.mismatch)
                    .map(|net| (net.ports[0].0, BoundaryReason::WidthMismatch))
            });
        let input_drivers: Vec<_> = compiled
            .input_ports()
            .map(|port| sim.network.driver_indices[&port])
            .collect();
        let mut dependencies = analysis
            .regions
            .iter()
            .flat_map(|r| &r.nodes)
            .flat_map(|node| {
                node.inputs
                    .iter()
                    .flat_map(|input| input.bits.iter().flat_map(|bit| &bit.sources))
                    .flat_map(|source| {
                        node.outputs
                            .iter()
                            .map(move |&output| (source.port, output))
                    })
            })
            .collect();
        let plugins = crate::plugins::stable::Descriptor::compile(sim, &mut dependencies)?;
        let memories = memory::Descriptor::compile(sim, &mut dependencies);
        let iterative = iterative::compile(sim, analysis, &mut dependencies);
        Ok(Self {
            layout: dense::Layout::compile(sim, &compiled, &input_drivers),
            input_drivers,
            stats: compiled.stats(),
            dependencies,
            barrier,
            iterative,
            plugins,
            memories,
            compiled,
        })
    }

    pub(crate) fn expanded(
        &self,
        sim: &Simulator,
        frames: &[crate::combinational::InlineFrame<'_>],
    ) -> Arc<Self> {
        let compiled = crate::combinational::CompiledCircuit::inline(frames);
        let input_drivers: Vec<_> = compiled
            .input_ports()
            .map(|p| sim.network.driver_indices[&p])
            .collect();
        Arc::new(Self {
            layout: dense::Layout::compile(sim, &compiled, &input_drivers),
            input_drivers,
            stats: compiled.stats(),
            compiled,
            // The original templates carry the preflight graph.
            dependencies: BTreeSet::new(),
            barrier: self.barrier,
            iterative: self.iterative.clone(),
            plugins: self.plugins.clone(),
            memories: self.memories.clone(),
        })
    }

    fn tracks_changes(&self, plan: &crate::execution::Plan) -> bool {
        !plan.storage.is_empty()
            || !self.memories.is_empty()
            || !plan.terminals.is_empty()
            || !plan.persistent_matrices.is_empty()
            || !plan.decoders.is_empty()
            || !self.iterative.is_empty()
    }

    fn bind(self: &Arc<Self>, sim: &Simulator) -> Result<Plan, Failure> {
        Ok(Plan {
            template: self.clone(),
            evaluator: self.compiled.evaluator(),
            plugins: self
                .plugins
                .iter()
                .map(|(&id, d)| Ok((id, d.bind(sim, id)?)))
                .collect::<Result<_, Failure>>()?,
            plugin_drives: Vec::new(),
            memories: self.memories.iter().map(memory::Descriptor::bind).collect(),
            materialized: false,
            state_changes: WorkSet::new(sim.network.nets.len()),
            sample_all: true,
            track_changes: self.tracks_changes(&sim.plan),
            repeat_levels: false,
            switch_closed: false,
        })
    }
}

impl Simulator {
    /// Parking can happen between stimuli, when the hierarchy has finished
    /// settling but dense storage still owns committed and pending drives.
    pub(crate) fn release_stable(&mut self) {
        self.release_dense();
        self.stable_plan = None;
        self.stable_template = None;
        self.changed_nets = WorkSet::new(self.network.nets.len());
    }

    pub(crate) fn reset_stable_caches(&mut self) {
        self.dense = None;
        if self.runtime_plugin_failure().is_some() || matches!(self.stable_plan, Some(Err(_))) {
            self.stable_plan = None;
        }
        self.invalidate_stable_values();
        if let Some(Ok(plan)) = &mut self.stable_plan {
            plan.state_changes.clear();
            plan.evaluator = plan.template.compiled.evaluator();
        }
    }

    pub(crate) fn invalidate_stable_values(&mut self) {
        if let Some(Ok(plan)) = &mut self.stable_plan {
            plan.materialized = false;
            plan.sample_all = true;
            for plugin in plan.plugins.values_mut() {
                plugin.invalidate();
            }
            for memory in &mut plan.memories {
                memory.invalidate();
            }
        }
    }
    pub(crate) fn compile_stable(&mut self) -> Result<Arc<Template>, Failure> {
        if self.stable_template.is_none() {
            self.stable_template = Some(Template::compile(self).map(Arc::new));
        }
        self.stable_template.as_ref().unwrap().clone()
    }
    pub(crate) fn prepare_stable(&mut self) -> Result<CompileStats, Failure> {
        self.prepare_stable_program(None)
    }

    pub(crate) fn prepare_stable_program(
        &mut self,
        program: Option<&Arc<Template>>,
    ) -> Result<CompileStats, Failure> {
        if let Some(failure) = self.stable_plugin_error() {
            return Err(failure);
        }
        if self.stable_plan.is_none() {
            let template = program.map_or_else(|| self.compile_stable(), |t| Ok(t.clone()));
            self.stable_plan = Some(template.and_then(|t| t.bind(self)));
        }
        match self.stable_plan.as_ref().unwrap() {
            Ok(plan) => Ok(plan.template.stats),
            Err(reason) => Err(reason.clone()),
        }
    }

    pub(crate) fn stable_values(&self) -> Option<&Evaluator> {
        let plan = self.stable_plan.as_ref()?.as_ref().ok()?;
        plan.evaluator.stats().map(|_| &plan.evaluator)
    }

    /// One expression pass, without any state evaluation. All node drives are
    /// materialized for wire and port views.
    pub(crate) fn stable_combinational_pass(&mut self) -> usize {
        // Track the union of both commits in this pass for plugin readers
        // and directional links. Storage keeps its separate closure-wide set.
        if let Some(dense) = &mut self.dense {
            dense.changed.clear();
        }
        self.update_stable_expressions()
    }

    /// Consume a pure RAM/plugin drive before forwarding bridges, retaining
    /// earlier net changes in this visit for sparse link and plugin readers.
    pub(crate) fn update_stable_expressions(&mut self) -> usize {
        let plan = self.stable_plan.as_ref().unwrap().as_ref().unwrap();
        if plan.materialized && self.pending_count() == 0 {
            return 0;
        }
        let initial = !plan.materialized;
        let iterative = !plan.template.iterative.is_empty();
        if iterative && self.needs_feedback_seed() {
            self.seed_feedback();
            if let Some(Ok(plan)) = &mut self.stable_plan {
                plan.switch_closed = false;
            }
        }
        let plan = self.stable_plan.as_ref().unwrap().as_ref().unwrap();
        if initial
            && self.dense.is_none()
            && let Some(dense) = Dense::compile(self, plan)
        {
            self.drives.clear();
            self.pending.clear();
            self.dense = Some(dense);
        }
        self.stable_commit();
        let evaluated = self.evaluate_expressions();
        if iterative {
            self.evaluate_iterative(initial);
        }
        self.initial_batch = false;
        self.needs_evaluation = false;
        evaluated
    }

    fn evaluate_expressions(&mut self) -> usize {
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        let dirty = self
            .dense
            .as_ref()
            .filter(|_| plan.materialized)
            .map(|d| d.dirty_inputs.as_slice());
        if !plan.materialized
            && let Some(changes) = &mut self.changes
        {
            changes.refresh_children();
        }
        let evaluated = plan
            .evaluator
            .evaluate_bound(
                dirty,
                |slot| {
                    if let Some(changes) = &mut self.changes {
                        changes.slot(slot);
                    }
                },
                |index, width| {
                    self.resolution
                        .drive(plan.template.input_drivers[index])
                        .unwrap_or_else(|| Value::filled(width, Bit::Unknown))
                },
            )
            .expect("runtime drive widths match compiled topology");
        if !evaluated && plan.materialized {
            return 0;
        }
        let stats = plan.evaluator.stats().unwrap();
        if let Some(dense) = &mut self.dense {
            if plan.materialized {
                if stats.changed_outputs != 0 {
                    dense.commit_outputs(
                        &plan.evaluator,
                        &self.network,
                        &mut self.resolution,
                        &mut self.values,
                        &mut self.changed_nets,
                    );
                    self.record_commit();
                }
                return stats.instructions;
            }
            for (port, value) in plan.evaluator.values() {
                dense.schedule(&self.resolution, self.network.driver_indices[&port], value);
            }
        } else {
            let mut materialize = |(port, value)| {
                if self.drives.get(&port) == Some(&value) {
                    self.pending.remove(&port);
                } else {
                    self.pending.insert(port, value);
                }
            };
            if plan.materialized {
                plan.evaluator.changed_values().for_each(&mut materialize);
            } else {
                plan.evaluator.values().for_each(&mut materialize);
            }
        }
        plan.materialized = true;
        self.stable_commit();
        stats.instructions
    }

    pub(crate) fn stable_commit(&mut self) {
        if self.commit_pending() {
            self.record_commit();
        }
    }

    fn record_commit(&mut self) {
        if let Some(changes) = &mut self.changes {
            changes.commit(&self.changed_nets.items);
        }
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        // A hierarchy closure can commit several batches before sampling.
        // Keep their union; the final batch alone can omit a clock or reset.
        if plan.track_changes {
            for &net in &self.changed_nets.items {
                plan.state_changes.insert(net);
            }
        }
        // The stable coordinator owns the convergence limit, including bridges.
        self.progress.record_batch(false);
    }

    pub(crate) fn stable_sample_state(&mut self) -> (usize, StateChanges) {
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        if !plan.sample_all && !plan.repeat_levels && plan.state_changes.items.is_empty() {
            return (0, StateChanges::default());
        }
        let mut changes = std::mem::take(&mut plan.state_changes);
        let all = std::mem::replace(&mut plan.sample_all, false);
        let dirty = (!all).then_some(&changes);
        let (mut sampled, mut state) = self.schedule_storage(dirty);
        let repeat = state.needs_pass;
        let (memories, written) = self.stable_sample_memories(dirty);
        sampled += memories;
        state.mutated |= written;
        state.needs_pass |= written;
        if !self.plan.terminals.is_empty() {
            let (terminals, terminal) = self.schedule_terminals(dirty);
            sampled += terminals;
            state.mutated |= terminal.mutated;
            state.needs_pass |= terminal.needs_pass;
        }
        if !self.matrices.is_empty() {
            let (displays, changed) = self.update_displays(dirty);
            sampled += displays;
            state.mutated |= changed;
        }
        if !self.plan.decoders.is_empty() {
            let (decoders, changed) = self.schedule_decoders(false, dirty);
            sampled += decoders;
            state.mutated |= changed;
        }
        changes.clear();
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        plan.state_changes = changes;
        plan.repeat_levels = repeat;
        // Both coordinators also test the drive queue before declaring convergence.
        (sampled, state)
    }

    pub(crate) fn stable_limit(&mut self) {
        self.limited = true;
        self.enabled = false;
    }

    /// Settle one stimulus, even when paused, without advancing clocks.
    /// A convergence failure retains the last bounded state and sets the limit.
    pub fn settle(&mut self) -> Result<Report, Error> {
        let run = |sim: &mut Self| -> Result<Report, Failure> {
            if let Some(c) = sim
                .circuit
                .components
                .iter()
                .find(|c| matches!(c.kind, Kind::Subcircuit(_)))
            {
                return Err(Failure::HierarchyRequiresProject(c.id));
            }
            let mut report = Report::default();
            report.include(sim.prepare_stable()?);
            if sim.limited {
                return Err(Failure::PropagationLimit);
            }
            for _ in 0..PROPAGATION_LIMIT {
                report.evaluated_instructions += sim.stable_combinational_pass();
                report.evaluated_plugins += sim.stable_plugin_outputs()?;
                report.evaluated_memories += sim.stable_memory_outputs();
                report.combinational_passes += 1;
                if sim.pending_count() == 0 {
                    let sampled = sim
                        .stage_stable_plugins()
                        .inspect_err(|_| sim.discard_stable_plugin_samples())?;
                    report.sampled_plugins += sampled;
                    let (builtins, state) = sim.stable_sample_state();
                    report.sampled_components += sampled + builtins;
                    report.state_samples += 1;
                    let plugins = sim.commit_stable_plugins();
                    if sim.pending_count() == 0 && !plugins.needs_pass && !state.needs_pass {
                        sim.observe_breakpoints(&[]);
                        return Ok(report);
                    }
                }
            }
            sim.stable_limit();
            Err(Failure::PropagationLimit)
        };
        run(self)
            .inspect_err(|reason| {
                if matches!(reason, Failure::Plugin { .. }) {
                    self.enabled = false;
                }
            })
            .map_err(|reason| Error {
                path: vec![],
                reason,
            })
    }
}
