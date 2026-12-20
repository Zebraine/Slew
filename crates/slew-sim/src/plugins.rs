//! Generic plugin scheduling. No library-specific component behavior or drawing.
pub(crate) mod audio;
pub(crate) mod stable;
use crate::{Bit, Simulator, Value};
use slew_core::{
    Circuit, Id, Kind,
    plugin::api::{self, Event},
};
use slew_plugin::{Registry, StableInstance};
use std::sync::Arc;

/// A presentation-only read of one plugin's committed state.
pub struct PluginFrame {
    pub id: Id,
    pub graphics: Vec<api::Shape>,
    pub raster: Option<Arc<api::raster::Image>>,
}

fn graphics_bytes(graphics: &Vec<api::Shape>) -> usize {
    graphics.capacity() * size_of::<api::Shape>()
        + graphics
            .iter()
            .map(|shape| match shape {
                api::Shape::Text { text, .. } => text.capacity(),
                _ => 0,
            })
            .sum::<usize>()
}

impl PluginFrame {
    pub fn estimated_bytes(&self) -> usize {
        graphics_bytes(&self.graphics) + self.raster.as_ref().map_or(0, |i| i.pixels.capacity())
    }
}

enum Operation {
    Transition,
    Event(Event),
}

pub(crate) struct State {
    definition: api::Component,
    instance: Option<StableInstance>,
    wall_clock_action: Option<String>,
    audio_seq: u64,
    rebase_audio: bool,
    state: Vec<u8>,
    inputs: Option<Vec<api::Signal>>,
    outputs: Vec<api::Signal>,
    graphics: Vec<api::Shape>,
    raster: Option<Arc<api::raster::Image>>,
    error: Option<String>,
    event_dirty: bool,
}
/// Explicit ABI state only. A checkpoint never transports a Store or guest memory.
pub(crate) struct Snapshot {
    state: Vec<u8>,
    inputs: Option<Vec<api::Signal>>,
    outputs: Vec<api::Signal>,
    error: Option<String>,
    event_dirty: bool,
    instantiated: bool,
    // Event snapshots preserve the last published drawing between batches.
    event_graphics: Vec<api::Shape>,
}
impl Snapshot {
    pub fn buffer_bytes(&self) -> usize {
        self.state.capacity()
            + graphics_bytes(&self.event_graphics)
            + self.error.as_ref().map_or(0, String::capacity)
            + (self.inputs.as_ref().map_or(0, Vec::capacity) + self.outputs.capacity())
                * size_of::<api::Signal>()
    }
}
/// Estimated resident overhead per instantiated VM, excluding virtual guards.
pub(crate) const STORE_BYTES: usize = 256 * 1024;

impl State {
    pub(crate) fn buffer_bytes(&self) -> usize {
        self.state.capacity()
            + graphics_bytes(&self.graphics)
            + self
                .raster
                .as_ref()
                .map_or(0, |image| image.pixels.capacity())
            + self.error.as_ref().map_or(0, String::capacity)
            + (self.inputs.as_ref().map_or(0, Vec::capacity) + self.outputs.capacity())
                * size_of::<api::Signal>()
            + usize::from(self.instance.is_some()) * STORE_BYTES
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            state: self.state.clone(),
            inputs: self.inputs.clone(),
            outputs: self.outputs.clone(),
            error: self.error.clone(),
            event_dirty: self.event_dirty,
            instantiated: self.instance.is_some(),
            event_graphics: if self.event_dirty {
                Vec::new()
            } else {
                self.graphics.clone()
            },
        }
    }
    pub(crate) fn restore(&mut self, saved: &Snapshot, registry: &Registry) -> Result<(), String> {
        // Restoring explicit bytes cannot clear a sticky execution VM fault.
        if saved.instantiated && saved.error.is_none() && self.error.is_some() {
            self.instance = Some(registry.instantiate_stable(&self.definition)?);
        }
        if saved.instantiated && self.instance.is_none() {
            return Err(self
                .error
                .clone()
                .unwrap_or_else(|| "Missing plugin instance.".into()));
        }
        if !saved.instantiated {
            self.instance = None;
        }
        self.state.clone_from(&saved.state);
        self.inputs.clone_from(&saved.inputs);
        self.outputs.clone_from(&saved.outputs);
        self.error.clone_from(&saved.error);
        self.event_dirty = saved.event_dirty;
        self.graphics.clone_from(&saved.event_graphics);
        self.raster = None;
        self.invalidate_audio();
        Ok(())
    }

    fn new(definition: api::Component, registry: &Registry) -> Self {
        let instance = registry.instantiate_stable(&definition);
        let error = instance.as_ref().err().cloned();
        let outputs = definition
            .tool
            .ports
            .iter()
            .map(|p| api::Signal::from(Value::filled(p.width, Bit::Error)))
            .collect();
        Self {
            wall_clock_action: registry
                .wall_clock_binding(&definition)
                .map(|c| c.action.clone()),
            definition,
            instance: instance.ok(),
            audio_seq: 0,
            rebase_audio: false,
            state: vec![],
            inputs: None,
            outputs,
            graphics: vec![],
            raster: None,
            error,
            event_dirty: false,
        }
    }
    fn evaluate(
        &mut self,
        id: Id,
        inputs: Vec<api::Signal>,
        event: Operation,
        headless: bool,
        audio_events: &mut audio::AudioQueue,
    ) -> bool {
        if self.error.is_some()
            || (matches!(event, Operation::Transition)
                && !self.event_dirty
                && self.inputs.as_ref() == Some(&inputs))
        {
            return false;
        }
        let action = matches!(event, Operation::Event(Event::Action { .. }));
        let reset = matches!(event, Operation::Event(Event::Reset));
        if reset {
            self.audio_seq = 0;
            self.rebase_audio = false;
            self.raster = None;
        }
        let vm = self.instance.as_mut().expect("valid plugin instance");
        let result = match event {
            Operation::Event(Event::Reset) => vm.reset(&inputs),
            Operation::Event(Event::Action { id, argument }) => {
                vm.action(&inputs, &self.state, id, argument)
            }
            Operation::Transition => vm.transition(&inputs, &self.state).and_then(|next| {
                let output = if headless {
                    vm.outputs_headless(&inputs, &next.state)?
                } else {
                    vm.outputs(&inputs, &next.state)?
                };
                Ok(api::Update {
                    outputs: output.outputs,
                    graphics: output.graphics,
                    state: next.state,
                })
            }),
        };
        self.inputs = Some(inputs);
        self.event_dirty = false;
        match result {
            Ok(update) => {
                // Only explicit actions need a change result. Include opaque state even
                // when the addressed register or other storage is not driving a port.
                let changed = action
                    && (self.state != update.state
                        || self.outputs != update.outputs
                        || (!headless && self.graphics != update.graphics));
                let batch = if !headless && (reset || self.state != update.state) {
                    match self.stage_audio(&update.state) {
                        Ok(batch) => batch,
                        Err(message) => {
                            self.fail(message);
                            return true;
                        }
                    }
                } else {
                    None
                };
                self.state = update.state;
                self.outputs = update.outputs;
                self.graphics = update.graphics;
                if headless {
                    self.raster = None;
                    return changed;
                }
                match self.render_raster() {
                    Ok(image) => {
                        let raster_changed = action
                            && self.raster.as_ref().map(|i| i.revision)
                                != image.as_ref().map(|i| i.revision);
                        self.raster = image;
                        audio_events.publish(id, self, batch);
                        changed || raster_changed
                    }
                    Err(error) => {
                        self.fail(error);
                        true
                    }
                }
            }
            Err(error) => {
                self.fail(error);
                true
            }
        }
    }
    fn refresh_event_graphics(&mut self) -> Result<(), String> {
        if !self.event_dirty
            && let Some(inputs) = &self.inputs
        {
            let vm = self.instance.as_mut().expect("valid plugin instance");
            self.graphics = vm.outputs(inputs, &self.state)?.graphics;
        }
        Ok(())
    }
    fn render_raster(&mut self) -> Result<Option<Arc<api::raster::Image>>, String> {
        self.instance
            .as_mut()
            .expect("valid plugin instance")
            .raster(&self.state, self.raster.as_ref())
    }
    fn fail(&mut self, error: String) {
        self.error = Some(error);
        self.graphics.clear();
        self.raster = None;
        for (v, p) in self.outputs.iter_mut().zip(&self.definition.tool.ports) {
            *v = Value::filled(p.width, Bit::Error).into();
        }
    }
    fn runtime_failure(&self, registry: &Registry) -> Option<&str> {
        let error = self.error.as_deref()?;
        (self.instance.is_some() || registry.has_component(&self.definition)).then_some(error)
    }
    fn drives(&self) -> impl Iterator<Item = (usize, Value)> + '_ {
        self.outputs
            .iter()
            .zip(&self.definition.tool.ports)
            .enumerate()
            .filter(|(_, (_, p))| p.output)
            .map(|(i, (v, _))| (i, Value::from(*v)))
    }
}
impl Simulator {
    /// Skip presentation without resetting guest state or resampling clock edges.
    pub fn set_headless(&mut self, headless: bool) {
        if self.headless == headless {
            return;
        }
        self.headless = headless;
        if headless {
            self.audio_events.clear();
        }
        self.invalidate_plugin_outputs();
        self.refresh_event_rasters = !headless && !self.plugin_states.is_empty();
        for state in self.plugin_states.values_mut() {
            state.raster = None;
            if !headless {
                state.invalidate_audio();
            }
        }
    }

    // Restore hidden drawings from the last sample without consuming another edge.
    pub(crate) fn refresh_event_rasters(&mut self) {
        let mut failed = Vec::new();
        for (&id, state) in &mut self.plugin_states {
            if state.error.is_some() || state.raster.is_some() {
                continue;
            }
            match state
                .refresh_event_graphics()
                .and_then(|()| state.render_raster())
            {
                Ok(image) => state.raster = image,
                Err(message) => {
                    state.fail(message);
                    failed.extend(state.drives().map(|(i, v)| ((id, i), v)));
                }
            }
        }
        for (port, value) in failed {
            self.drive_port(port, value);
        }
    }

    pub fn set_plugins(&mut self, plugins: Registry) {
        if self.plugins.same(&plugins) {
            return;
        }
        self.plugin_states
            .retain(|_, state| self.plugins.same_plugin(&plugins, &state.definition));
        self.restore_event_drives();
        self.plugins = plugins;
        self.stable_plan = None;
        self.stable_template = None;
        self.synchronize_plugins(&self.circuit.clone());
        self.schedule_plugins(None, None);
        self.progress.restart();
        self.limited = false;
    }
    pub(crate) fn synchronize_plugins(&mut self, circuit: &Circuit) {
        self.plugin_states = circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Plugin)
            .filter_map(|c| c.plugin.as_ref().map(|p| (c.id, p)))
            .map(|(id, p)| {
                let state = match self.plugin_states.remove(&id) {
                    Some(s) if s.definition == *p && s.instance.is_some() => s,
                    Some(mut s)
                        if s.error.is_none()
                            && s.instance.is_some()
                            && self.plugins.preserves_state(&s.definition, p) =>
                    {
                        match self.plugins.instantiate_stable(p) {
                            Ok(instance) => {
                                s.definition = p.clone();
                                s.instance = Some(instance);
                                s.event_dirty = true;
                                s.raster = None;
                                s.invalidate_audio();
                                s
                            }
                            Err(_) => State::new(p.clone(), &self.plugins),
                        }
                    }
                    _ => State::new(p.clone(), &self.plugins),
                };
                (id, state)
            })
            .collect();
    }
    pub(crate) fn schedule_plugins(
        &mut self,
        action: Option<(Id, Event)>,
        changed: Option<&crate::work::WorkSet>,
    ) -> bool {
        self.schedule_plugin_events(changed, |id, _| {
            Some(
                action
                    .as_ref()
                    .filter(|(target, _)| *target == id)
                    .map_or(Operation::Transition, |(_, event)| {
                        Operation::Event(event.clone())
                    }),
            )
        })
    }

    fn schedule_plugin_events(
        &mut self,
        changed: Option<&crate::work::WorkSet>,
        event_for: impl Fn(Id, &State) -> Option<Operation>,
    ) -> bool {
        let samples: Vec<_> = self
            .plan
            .plugins
            .iter()
            .filter(|entry| entry.affected(changed))
            .map(|entry| {
                let c = &self.circuit.components[entry.component];
                let values = entry
                    .values(&self.values)
                    .map(Into::into)
                    .collect::<Vec<_>>();
                (c.id, values)
            })
            .collect();
        let mut action_changed = false;
        let mut faults = Vec::new();
        for (id, inputs) in samples {
            let Some(state) = self.plugin_states.get_mut(&id) else {
                continue;
            };
            let Some(mut event) = event_for(id, state) else {
                continue;
            };
            if state.inputs.is_none() {
                event = Operation::Event(Event::Reset);
            }
            action_changed |=
                state.evaluate(id, inputs, event, self.headless, &mut self.audio_events);
            if state.runtime_failure(&self.plugins).is_some() {
                faults.extend(state.drives().map(|(i, v)| ((id, i), v)));
            } else {
                let drives: Vec<_> = state.drives().collect();
                for (i, v) in drives {
                    self.drive_port((id, i), v);
                }
            }
        }
        if !faults.is_empty() {
            // A fault pauses the host immediately. Resolve only its error drives
            // without committing other queued inputs or advancing a batch.
            self.restore_event_drives();
            self.resolution.update(
                &self.network,
                faults.iter().map(|&(port, value)| (port, Some(value))),
                &mut self.values,
                &mut crate::work::WorkSet::new(self.network.nets.len()),
            );
            for (port, value) in faults {
                self.pending.remove(&port);
                self.drives.insert(port, value);
            }
        }
        action_changed
    }
    pub fn has_wall_clock_plugins(&self) -> bool {
        self.plugin_states
            .values()
            .any(|s| s.wall_clock_action.is_some())
    }

    /// Only an explicit host request can advance a plugin's wall clock.
    pub fn sync_wall_clock(&mut self, unix_seconds: u64) -> bool {
        if !self.has_wall_clock_plugins() {
            return false;
        }
        let argument = api::wall_clock::WallClockEvent { unix_seconds }.argument();
        let changed = self.schedule_plugin_events(None, |_, state| {
            Some(Operation::Event(Event::Action {
                id: state.wall_clock_action.clone()?,
                argument: argument.clone(),
            }))
        });
        if changed {
            self.invalidate_stable_values();
            self.progress.restart();
            self.limited = false;
        }
        changed
    }

    pub fn plugin_action(&mut self, id: Id, action: String, argument: String) -> bool {
        let Some(state) = self.plugin_states.get(&id) else {
            return false;
        };
        if argument.len() > 1024 || !state.definition.tool.actions.iter().any(|a| a.id == action) {
            return false;
        }
        self.invalidate_stable_values();
        let changed = self.schedule_plugins(
            Some((
                id,
                Event::Action {
                    id: action,
                    argument,
                },
            )),
            None,
        );
        self.progress.restart();
        self.limited = false;
        changed
    }
    /// Materialize visuals on demand without touching the scheduler, phase
    /// caches, live guest stores, audio queue or pending clock edges.
    pub fn plugin_frames(&self) -> impl Iterator<Item = Result<PluginFrame, String>> {
        self.plan.plugins.iter().filter_map(|entry| {
            let id = self.circuit.components[entry.component].id;
            let state = self.plugin_states.get(&id)?;
            if state.error.is_some() {
                return None;
            }
            let frame = || {
                let def = &state.definition;
                let mut vm = self.plugins.instantiate_stable(def)?;
                let graphics = if state.event_dirty {
                    // Stable may have skipped all outputs or just graphics inputs.
                    let inputs: Vec<_> = entry.values(&self.values).map(Into::into).collect();
                    vm.outputs(&inputs, &state.state)?.graphics
                } else if self.headless
                    && let Some(inputs) = &state.inputs
                {
                    vm.outputs(inputs, &state.state)?.graphics
                } else {
                    state.graphics.clone()
                };
                let raster = vm.raster(&state.state, None)?;
                Ok::<_, String>(PluginFrame {
                    id,
                    graphics,
                    raster,
                })
            };
            Some(frame().map_err(|e| format!("Plugin #{id}: {e}")))
        })
    }

    pub fn plugin_raster(&self, id: Id) -> Option<&Arc<api::raster::Image>> {
        self.plugin_states.get(&id).and_then(|s| s.raster.as_ref())
    }
    pub fn plugin_graphics(&self, id: Id) -> Option<&[api::Shape]> {
        self.plugin_states.get(&id).map(|s| {
            if self.headless {
                &[][..]
            } else {
                s.graphics.as_slice()
            }
        })
    }
    /// A resolved module failed binding or execution. Unavailable modules remain diagnostic-only.
    pub(crate) fn runtime_plugin_failure(&self) -> Option<&str> {
        self.plugin_states
            .values()
            .find_map(|s| s.runtime_failure(&self.plugins))
    }
    pub fn plugin_errors(&self) -> impl Iterator<Item = (Id, &str)> {
        self.plugin_states
            .iter()
            .filter_map(|(id, s)| s.error.as_deref().map(|e| (*id, e)))
    }
}
