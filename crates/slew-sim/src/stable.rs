//! Opt-in stable-state execution. Propagation debugging continues to use `step`.
//!
//! A stimulus is fully settled before every simultaneous state sample. Combinational
//! path lengths therefore cannot change that sample. This is a different timing
//! model from observing intermediate propagation batches, not a claim that those
//! batches are equivalent. Unsupported circuits are rejected before advancing them.
mod dense;
mod memory;
pub(crate) use dense::Dense;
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
    UnsupportedComponent(Id),
    LevelTriggered(Id),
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
    memories: Vec<memory::Plan>,
    materialized: bool,
    state_changes: WorkSet,
    sample_all: bool,
    track_changes: bool,
    repeat_levels: bool,
}
impl Template {
    pub(crate) fn buffer_bytes(&self) -> usize {
        size_of::<Self>()
            + self.compiled.buffer_bytes()
            + size_of_val(self.input_drivers.as_slice())
            + self.layout.as_ref().map_or(0, |l| l.buffer_bytes())
            + self.dependencies.len() * 2 * size_of::<(Port, Port)>()
            + self.plugins.len() * size_of::<crate::plugins::stable::Descriptor>()
            + self.memories.len() * size_of::<memory::Descriptor>()
    }
}
impl Plan {
    pub(crate) fn buffer_bytes(&self) -> usize {
        let stats = self.template.stats;
        self.plugins.len()
            * (crate::plugins::STORE_BYTES + size_of::<crate::plugins::stable::Plan>())
            + stats.value_slots * size_of::<crate::packed::Packed>()
            + (stats.instructions + stats.output_ports) * size_of::<usize>()
            + self.state_changes.buffer_bytes()
            + size_of_val(self.memories.as_slice())
    }
}

impl Template {
    pub(crate) fn compile(sim: &Simulator) -> Result<Self, Failure> {
        let compiled = sim.compile_combinational();
        let analysis = compiled.analysis();
        for b in &analysis.boundaries {
            if matches!(
                b.reason,
                BoundaryReason::Feedback | BoundaryReason::WidthMismatch
            ) {
                return Err(Failure::Topology {
                    component: b.component,
                    reason: b.reason,
                });
            }
        }
        let nodes: BTreeSet<_> = analysis
            .regions
            .iter()
            .flat_map(|r| &r.nodes)
            .map(|n| n.component)
            .collect();
        for c in &sim.circuit.components {
            if nodes.contains(&c.id) {
                continue;
            }
            match c.kind {
                Kind::Pin
                | Kind::Button
                | Kind::Clock
                | Kind::Plugin
                | Kind::Subcircuit(_)
                | Kind::Text
                | Kind::Tunnel
                | Kind::Splitter
                | Kind::PullResistor
                | Kind::Probe
                | Kind::Led
                | Kind::RgbLed
                | Kind::SevenSegment
                | Kind::HexDisplay => {}
                Kind::Ram
                | Kind::DipSwitch
                | Kind::Joystick
                | Kind::Slider
                | Kind::Keyboard
                | Kind::Tty
                | Kind::DotMatrix
                | Kind::Plexer(slew_core::Plexer::DisplayDecoder)
                | Kind::Latch(_)
                | Kind::FlipFlop(_)
                | Kind::Register
                | Kind::Counter
                | Kind::ShiftRegister
                | Kind::Random => {}
                _ => return Err(Failure::UnsupportedComponent(c.id)),
            }
        }
        // State-only and interface-only connections may never touch an expression
        // node. Width errors still reject the whole design before any state changes.
        for (&port, &net) in &sim.network.ports {
            if sim.network.nets[net].mismatch {
                return Err(Failure::Topology {
                    component: port.0,
                    reason: BoundaryReason::WidthMismatch,
                });
            }
        }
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
        check_feedback(&dependencies)?;
        Ok(Self {
            layout: dense::Layout::compile(sim, &compiled, &input_drivers),
            input_drivers,
            stats: compiled.stats(),
            dependencies,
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
            plugins: self.plugins.clone(),
            memories: self.memories.clone(),
        })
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
            memories: self.memories.iter().map(memory::Descriptor::bind).collect(),
            materialized: false,
            state_changes: WorkSet::new(sim.network.nets.len()),
            sample_all: true,
            track_changes: !sim.plan.storage.is_empty()
                || !self.memories.is_empty()
                || !sim.plan.terminals.is_empty()
                || !sim.plan.matrices.is_empty()
                || !sim.plan.decoders.is_empty(),
            repeat_levels: false,
        })
    }
}

/// RAM reads and plugin declarations can close cycles through expression boundaries. Check raw
/// driver ports, keeping state-only inputs out of the combinational dependency graph.
fn check_feedback(dependencies: &BTreeSet<(Port, Port)>) -> Result<(), Failure> {
    let ports: Vec<_> = dependencies
        .iter()
        .flat_map(|&(a, b)| [a, b])
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let indices: BTreeMap<_, _> = ports.iter().enumerate().map(|(i, &p)| (p, i)).collect();
    let mut edges = vec![vec![]; ports.len()];
    for &(from, to) in dependencies {
        edges[indices[&from]].push(indices[&to]);
    }
    let (feedback, _) = crate::combinational::graph::partition(&edges);
    if let Some(&i) = feedback.first() {
        return Err(Failure::Topology {
            component: ports[i].0,
            reason: BoundaryReason::Feedback,
        });
    }
    Ok(())
}

impl Simulator {
    /// Parking can happen between stimuli, when the hierarchy has finished
    /// settling but dense storage still owns committed and pending drives.
    pub(crate) fn release_stable(&mut self) {
        self.restore_event_drives();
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
    /// materialized so ordinary wire/port views and subsequent `step` remain valid.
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
        if !plan.materialized
            && self.dense.is_none()
            && let Some(dense) = Dense::compile(self, plan)
        {
            self.drives.clear();
            self.pending.clear();
            self.dense = Some(dense);
        }
        self.stable_commit();
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        let dirty = self
            .dense
            .as_ref()
            .filter(|_| plan.materialized)
            .map(|d| d.dirty_inputs.as_slice());
        let evaluated = plan
            .evaluator
            .evaluate_bound(dirty, |index, width| {
                self.resolution
                    .drive(plan.template.input_drivers[index])
                    .unwrap_or_else(|| Value::filled(width, Bit::Unknown))
            })
            .expect("runtime drive widths match compiled topology");
        if !evaluated && plan.materialized {
            return 0;
        }
        if let Some(dense) = &mut self.dense {
            if plan.materialized {
                for (slot, value) in plan.evaluator.changed_slots() {
                    dense.schedule(&self.resolution, dense.layout.outputs[slot], value);
                }
            } else {
                for (port, value) in plan.evaluator.values() {
                    dense.schedule(&self.resolution, self.network.driver_indices[&port], value);
                }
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
        let evaluated = plan.evaluator.stats().unwrap().instructions;
        plan.materialized = true;
        self.stable_commit();
        self.initial_batch = false;
        evaluated
    }

    pub(crate) fn stable_commit(&mut self) {
        if self.commit_pending() {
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
    }

    pub(crate) fn stable_sample_state(&mut self) -> (usize, bool) {
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        if !plan.sample_all && !plan.repeat_levels && plan.state_changes.items.is_empty() {
            return (0, false);
        }
        let mut changes = std::mem::take(&mut plan.state_changes);
        let all = std::mem::replace(&mut plan.sample_all, false);
        let dirty = (!all).then_some(&changes);
        let (mut sampled, repeat) = self.schedule_storage(dirty);
        let (memories, mut changed) = self.stable_sample_memories(dirty);
        sampled += memories;
        if !self.plan.terminals.is_empty() {
            let (terminals, popped) = self.schedule_terminals(dirty);
            sampled += terminals;
            changed |= popped;
        }
        if !self.plan.matrices.is_empty() {
            sampled += self.update_displays(dirty);
        }
        if !self.plan.decoders.is_empty() {
            sampled += self.schedule_decoders(false, dirty);
        }
        changes.clear();
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        plan.state_changes = changes;
        plan.repeat_levels = repeat;
        // Both coordinators also test the drive queue before declaring convergence.
        (sampled, changed || repeat)
    }

    pub(crate) fn stable_limit(&mut self) {
        self.limited = true;
        self.enabled = false;
    }

    /// Explicitly settle one stimulus with four-state expressions and simultaneous
    /// state sampling. Like `step`, works while paused and never advances clocks.
    /// Reuses a document-derived plan, invalidated by electrical edits. It is not
    /// selected by `advance`; the desktop uses the project batch API. Unsupported contents leave pending
    /// drives and state untouched; callers can continue with the propagation engine.
    /// A convergence failure retains the last bounded state and sets `limited`.
    pub fn settle_compiled(&mut self) -> Result<Report, Error> {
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
                    let (builtins, state_changed) = sim.stable_sample_state();
                    report.sampled_components += sampled + builtins;
                    report.state_samples += 1;
                    let changed = sim.commit_stable_plugins();
                    if sim.pending_count() == 0 && !changed && !state_changed {
                        return Ok(report);
                    }
                }
            }
            sim.stable_limit();
            Err(Failure::PropagationLimit)
        };
        run(self).map_err(|reason| Error {
            path: vec![],
            reason,
        })
    }
}
