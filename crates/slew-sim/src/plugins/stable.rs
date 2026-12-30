//! ABI capabilities and phase caches; the scheduler remains library-independent.
#[cfg(test)]
mod tests;
use super::*;
use crate::combinational::Port;
use crate::stable::Failure;
use slew_plugin::StableInstance;
#[cfg(feature = "plugin-metrics")]
use slew_plugin::metrics;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Descriptor {
    binding: Arc<slew_plugin::StableBinding>,
    electrical_output_ports: Vec<usize>,
    output_ports: Vec<usize>,
    sample_ports: Option<Vec<usize>>,
}
pub(crate) struct Plan {
    vm: StableInstance,
    descriptor: Arc<Descriptor>,
    output_inputs: Inputs,
    sample_inputs: Inputs,
    next_state: Option<(api::StateTransition, audio::AudioBatch)>,
}

#[derive(Default)]
pub(crate) struct PluginChanges {
    pub active: bool,
    pub history_mutated: bool,
    pub needs_pass: bool,
}

impl Descriptor {
    pub fn compile(
        sim: &Simulator,
        dependencies: &mut BTreeSet<(Port, Port)>,
    ) -> Result<BTreeMap<Id, Arc<Self>>, Failure> {
        let mut plans = BTreeMap::new();
        for c in sim
            .circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Plugin)
        {
            let definition = c.plugin.as_ref().ok_or_else(|| {
                Failure::InvalidProject(format!(
                    "Missing plugin definition for component {}.",
                    c.id
                ))
            })?;
            if !sim.plugins.has_component(definition) {
                continue;
            }
            let binding = sim
                .plugins
                .stable_binding(definition)
                .map_err(|message| failure(c.id, message))?;
            let contract = binding.contract();
            for output in &contract.outputs {
                for &input in &output.inputs {
                    for (_, source, _) in sim.network.port_sources((c.id, usize::from(input))) {
                        dependencies.insert((source, (c.id, usize::from(output.port))));
                    }
                }
            }
            let mut ports = contract
                .outputs
                .iter()
                .flat_map(|o| &o.inputs)
                .map(|&i| usize::from(i))
                .collect::<BTreeSet<_>>();
            let electrical_output_ports = ports.iter().copied().collect();
            ports.extend(contract.graphics_inputs.iter().copied().map(usize::from));
            let output_ports = ports.into_iter().collect();
            let sample_ports = contract
                .state_inputs
                .as_ref()
                .map(|ports| ports.iter().map(|&i| usize::from(i)).collect());
            plans.insert(
                c.id,
                Arc::new(Self {
                    binding,
                    electrical_output_ports,
                    output_ports,
                    sample_ports,
                }),
            );
        }
        Ok(plans)
    }

    pub(crate) fn buffer_bytes(&self) -> usize {
        size_of::<Self>()
            + (self.electrical_output_ports.capacity()
                + self.output_ports.capacity()
                + self.sample_ports.as_ref().map_or(0, Vec::capacity))
                * size_of::<usize>()
    }

    pub fn bind(self: &Arc<Self>, sim: &Simulator, id: Id) -> Result<Plan, Failure> {
        let state = sim.plugin_states.get(&id).ok_or_else(|| {
            Failure::InvalidProject(format!("Missing plugin state for component {id}."))
        })?;
        self.binding
            .contract()
            .validate_state(&state.state)
            .map_err(|message| failure(id, message))?;
        Ok(Plan {
            vm: self
                .binding
                .instantiate()
                .map_err(|message| failure(id, message))?,
            descriptor: self.clone(),
            output_inputs: Inputs::default(),
            sample_inputs: Inputs::default(),
            next_state: None,
        })
    }
}
impl Plan {
    pub(crate) fn buffer_bytes(&self) -> usize {
        size_of::<Self>()
            + STORE_BYTES
            + self.output_inputs.buffer_bytes()
            + self.sample_inputs.buffer_bytes()
    }

    pub fn invalidate(&mut self) {
        self.output_inputs.valid = false;
        self.sample_inputs.valid = false;
        self.next_state = None;
    }
}
fn failure(component: Id, message: String) -> Failure {
    Failure::Plugin { component, message }
}

/// Outputs and transitions can sample different snapshots. Check just the
/// declared dependencies, but supply every port on an actual guest call.
#[derive(Default)]
struct Inputs {
    valid: bool,
    raw: Vec<Value>,
    signals: Vec<api::Signal>,
}

impl Inputs {
    fn buffer_bytes(&self) -> usize {
        self.raw.capacity() * size_of::<Value>()
            + self.signals.capacity() * size_of::<api::Signal>()
    }

    fn unchanged(
        &self,
        ports: &[usize],
        entry: &crate::execution::Entry,
        values: &[Value],
    ) -> bool {
        self.valid
            && ports
                .iter()
                .all(|&port| self.raw[port] == entry.port(port, values))
    }

    fn refresh(&mut self, entry: &crate::execution::Entry, values: &[Value]) -> &[api::Signal] {
        self.valid = false;
        if self.raw.is_empty() {
            self.raw.extend(entry.values(values));
            self.signals
                .extend(self.raw.iter().copied().map(api::Signal::from));
        } else {
            for (port, raw) in self.raw.iter_mut().enumerate() {
                let value = entry.port(port, values);
                if *raw != value {
                    *raw = value;
                    self.signals[port] = value.into();
                }
            }
        }
        &self.signals
    }
}

impl Simulator {
    /// Mirror deferred drawing dependencies without invoking a guest or
    /// refreshing the visual cache. State-only inputs need no presentation.
    pub(crate) fn hash_plugin_outputs(&self, hash: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        for entry in &self.plan.plugins {
            let id = self.circuit.components[entry.component].id;
            let state = &self.plugin_states[&id];
            state.error.is_some().hash(hash);
            for signal in &state.outputs {
                (signal.width, signal.value, signal.unknown, signal.error).hash(hash);
            }
            if let Some(vm) = &state.instance {
                let contract = vm.contract();
                for &port in contract
                    .outputs
                    .iter()
                    .flat_map(|o| &o.inputs)
                    .chain(&contract.graphics_inputs)
                {
                    crate::packed::Packed::from(entry.port(usize::from(port), &self.values))
                        .hash(hash);
                }
            }
        }
    }

    pub(super) fn invalidate_plugin_outputs(&mut self) {
        if let Some(Ok(plan)) = &mut self.stable_plan {
            for phase in plan.plugins.values_mut() {
                phase.output_inputs.valid = false;
            }
        }
    }
    pub(crate) fn stable_plugin_error(&self) -> Option<Failure> {
        self.plugin_states.iter().find_map(|(&id, state)| {
            state
                .runtime_failure(&self.plugins)
                .map(|message| failure(id, message.into()))
        })
    }
    /// Resolve pure outputs against committed explicit state. Drives remain pending
    /// so later plugins in this pass cannot observe earlier plugins' new outputs.
    pub(crate) fn stable_plugin_outputs(&mut self) -> Result<usize, Failure> {
        #[cfg(feature = "plugin-metrics")]
        let _span = metrics::timer("output_schedule");
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        let mut evaluated = 0;
        let drives = &mut plan.plugin_drives;
        let mut fault = None;
        for entry in &self.plan.plugins {
            let id = self.circuit.components[entry.component].id;
            let Some(phase) = plan.plugins.get_mut(&id) else {
                continue;
            };
            let electrical_only = self.headless || self.defer_visuals;
            let ports = if electrical_only {
                if phase.vm.contract().outputs.is_empty() {
                    // Reset and actions still use Event. Drop any drawing they produced.
                    if self.headless && !phase.output_inputs.valid {
                        let state = self.plugin_states.get_mut(&id).unwrap();
                        state.graphics = Vec::new();
                        phase.output_inputs.valid = true;
                    }
                    continue;
                }
                &phase.descriptor.electrical_output_ports
            } else {
                &phase.descriptor.output_ports
            };
            // Even a clean net set must respect explicit state invalidation.
            // If a port changed twice, compare the final declared inputs.
            let clean = phase.output_inputs.valid
                && self
                    .dense
                    .as_ref()
                    .is_some_and(|dense| !entry.affected(Some(&dense.changed)));
            if clean || phase.output_inputs.unchanged(ports, entry, &self.values) {
                #[cfg(feature = "plugin-metrics")]
                metrics::count("output_cache_hit");
                continue;
            }
            let inputs = phase.output_inputs.refresh(entry, &self.values);
            let state = self.plugin_states.get_mut(&id).unwrap();
            evaluated += 1;
            let result = if electrical_only {
                phase
                    .vm
                    .outputs_headless(inputs, &state.state)
                    .map(|output| (output, None))
            } else {
                phase.vm.outputs(inputs, &state.state).and_then(|output| {
                    phase
                        .vm
                        .raster(&state.state, state.raster.as_ref())
                        .map(|image| (output, image))
                })
            };
            match result {
                Ok((update, image)) => {
                    state.outputs = update.outputs;
                    if !self.defer_visuals || self.headless {
                        state.raster = image;
                        state.graphics = update.graphics;
                    }
                    phase.output_inputs.valid = true;
                }
                Err(message) => {
                    state.fail(message.clone());
                    fault = Some(failure(id, message));
                    drives.clear();
                }
            }
            drives.extend(state.drives().map(|(i, v)| ((id, i), v)));
            if fault.is_some() {
                break;
            }
        }
        if drives.is_empty() && fault.is_none() {
            return Ok(evaluated);
        }
        let mut drives = std::mem::take(drives);
        if let Some(fault) = fault {
            self.publish_plugin_faults(drives);
            return Err(fault);
        }
        for (port, value) in drives.drain(..) {
            self.drive_port(port, value);
        }
        self.stable_plan
            .as_mut()
            .unwrap()
            .as_mut()
            .unwrap()
            .plugin_drives = drives;
        Ok(evaluated)
    }
    /// Read committed state without changing electrical drives, phase caches,
    /// audio cursors or pending work. Use the instance VM so this also works
    /// before the first Stable pass after reset, restore or reconfiguration.
    pub fn sync_visuals(&mut self) -> Result<(), crate::stable::Error> {
        if self.headless || !self.defer_visuals {
            return Ok(());
        }
        for entry in &self.plan.plugins {
            let id = self.circuit.components[entry.component].id;
            let Some(state) = self.plugin_states.get_mut(&id) else {
                continue;
            };
            if state.error.is_some() {
                continue;
            }
            let vm = state.instance.as_mut().expect("valid plugin instance");
            let contract = vm.contract();
            // Compare the union of electrical and graphics dependencies against
            // the last snapshot, even if multiple changes cancelled between them.
            if let Some(old) = &state.visual_inputs
                && contract
                    .outputs
                    .iter()
                    .flat_map(|output| &output.inputs)
                    .chain(&contract.graphics_inputs)
                    .all(|&port| {
                        let i = usize::from(port);
                        old[i] == api::Signal::from(entry.port(i, &self.values))
                    })
            {
                continue;
            }
            let inputs: Vec<_> = entry.values(&self.values).map(Into::into).collect();
            let frame = vm.outputs(&inputs, &state.state).and_then(|update| {
                vm.raster(&state.state, state.raster.as_ref())
                    .map(|image| (update.graphics, image))
            });
            match frame {
                Ok((graphics, image)) => {
                    state.graphics = graphics;
                    state.raster = image;
                    state.visual_inputs = Some(inputs);
                }
                Err(message) => {
                    state.fail(message.clone());
                    let drives = state.drives().map(|(i, v)| ((id, i), v)).collect();
                    self.publish_plugin_faults(drives);
                    self.enabled = false;
                    return Err(crate::stable::Error {
                        path: vec![],
                        reason: failure(id, message),
                    });
                }
            }
        }
        Ok(())
    }

    /// Stage all plugin state transitions without changing any explicit state or drive.
    /// The project coordinator calls this on every instance before built-in sampling.
    pub(crate) fn stage_stable_plugins(&mut self) -> Result<usize, Failure> {
        #[cfg(feature = "plugin-metrics")]
        let _span = metrics::timer("transition_schedule");
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        let mut sampled = 0;
        let mut fault = None;
        for entry in &self.plan.plugins {
            let id = self.circuit.components[entry.component].id;
            let Some(phase) = plan.plugins.get_mut(&id) else {
                continue;
            };
            let Some(ports) = &phase.descriptor.sample_ports else {
                #[cfg(feature = "plugin-metrics")]
                metrics::count("stateless_skip");
                continue;
            };
            if phase.sample_inputs.unchanged(ports, entry, &self.values) {
                #[cfg(feature = "plugin-metrics")]
                metrics::count("transition_cache_hit");
                continue;
            }
            let state = self.plugin_states.get_mut(&id).unwrap();
            let inputs = phase.sample_inputs.refresh(entry, &self.values);
            sampled += 1;
            let result = phase.vm.transition(inputs, &state.state).and_then(|next| {
                if next.state == state.state {
                    return Ok(None);
                }
                // History-only transitions can contain commands even when no
                // electrical or graphical output requires another pass.
                let audio = if self.headless {
                    None
                } else {
                    state.stage_audio(&next.state)?
                };
                Ok(Some((next, audio)))
            });
            match result {
                Ok(next) => {
                    phase.next_state = next;
                    phase.sample_inputs.valid = true;
                }
                Err(message) => {
                    state.fail(message.clone());
                    fault = Some((
                        failure(id, message),
                        state
                            .drives()
                            .map(|(i, v)| ((id, i), v))
                            .collect::<Vec<_>>(),
                    ));
                    break;
                }
            }
        }
        if let Some((error, drives)) = fault {
            self.publish_plugin_faults(drives);
            return Err(error);
        }
        Ok(sampled)
    }
    pub(crate) fn discard_stable_plugin_samples(&mut self) {
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        for phase in plan.plugins.values_mut() {
            if phase.next_state.take().is_some() {
                phase.sample_inputs.valid = false;
            }
        }
    }
    pub(crate) fn commit_stable_plugins(&mut self) -> PluginChanges {
        #[cfg(feature = "plugin-metrics")]
        let _span = metrics::timer("commit_schedule");
        let plan = self.stable_plan.as_mut().unwrap().as_mut().unwrap();
        let mut changes = PluginChanges::default();
        for (&id, phase) in &mut plan.plugins {
            if let Some((next, audio)) = phase.next_state.take() {
                // Only silent, output-preserving fixed points can be periodic
                // history. Audio prevents sleep but needs no extra Stable pass.
                let needs_pass = next.outputs_changed || !next.fixed_point;
                let active = needs_pass || audio.is_some();
                changes.active |= active;
                changes.history_mutated |= !active;
                changes.needs_pass |= needs_pass;
                #[cfg(feature = "plugin-metrics")]
                metrics::count("state_commits");
                let state = self.plugin_states.get_mut(&id).unwrap();
                state.state = next.state;
                self.audio_events.publish(id, state, audio);
                if next.outputs_changed {
                    phase.output_inputs.valid = false;
                    state.visual_inputs = None;
                }
                if !next.fixed_point {
                    phase.sample_inputs.valid = false;
                }
            }
        }
        changes
    }
}
