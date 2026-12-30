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

pub(crate) struct State {
    definition: api::Component,
    instance: Option<StableInstance>,
    wall_clock_action: Option<String>,
    audio_seq: u64,
    rebase_audio: bool,
    state: Vec<u8>,
    initialized: bool,
    outputs: Vec<api::Signal>,
    graphics: Vec<api::Shape>,
    // Inputs of the last deferred frame. A state change that can affect
    // presentation invalidates this even for devices with no drives.
    visual_inputs: Option<Vec<api::Signal>>,
    raster: Option<Arc<api::raster::Image>>,
    error: Option<String>,
}
/// Explicit ABI state only. A checkpoint never transports a Store or guest memory.
pub(crate) struct Snapshot {
    state: Vec<u8>,
    initialized: bool,
    outputs: Vec<api::Signal>,
    error: Option<String>,
    instantiated: bool,
}
impl Snapshot {
    pub fn buffer_bytes(&self) -> usize {
        self.state.capacity()
            + self.error.as_ref().map_or(0, String::capacity)
            + self.outputs.capacity() * size_of::<api::Signal>()
    }
}
/// Estimated resident overhead per instantiated VM, excluding virtual guards.
pub(crate) const STORE_BYTES: usize = 256 * 1024;

impl State {
    pub(crate) fn state_bytes(&self) -> &[u8] {
        &self.state
    }

    pub(crate) fn buffer_bytes(&self) -> usize {
        self.state.capacity()
            + self.visual_inputs.as_ref().map_or(0, Vec::capacity) * size_of::<api::Signal>()
            + graphics_bytes(&self.graphics)
            + self
                .raster
                .as_ref()
                .map_or(0, |image| image.pixels.capacity())
            + self.error.as_ref().map_or(0, String::capacity)
            + self.outputs.capacity() * size_of::<api::Signal>()
            + usize::from(self.instance.is_some()) * STORE_BYTES
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            state: self.state.clone(),
            initialized: self.initialized,
            outputs: self.outputs.clone(),
            error: self.error.clone(),
            instantiated: self.instance.is_some(),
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
        self.initialized = saved.initialized;
        self.outputs.clone_from(&saved.outputs);
        self.error.clone_from(&saved.error);
        self.visual_inputs = None;
        self.graphics.clear();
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
            initialized: false,
            outputs,
            graphics: vec![],
            visual_inputs: None,
            raster: None,
            error,
        }
    }
    fn apply_event(
        &mut self,
        id: Id,
        inputs: Vec<api::Signal>,
        event: Event,
        headless: bool,
        defer_visuals: bool,
        audio_events: &mut audio::AudioQueue,
    ) -> bool {
        if self.error.is_some() {
            return false;
        }
        let reset = matches!(event, Event::Reset);
        let action = !reset;
        if reset {
            self.audio_seq = 0;
            self.rebase_audio = false;
            self.raster = None;
        }
        let vm = self.instance.as_mut().expect("valid plugin instance");
        let result = match event {
            Event::Reset => vm.reset(&inputs),
            Event::Action { id, argument } => vm.action(&inputs, &self.state, id, argument),
        };
        self.initialized = true;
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
                let image = if defer_visuals && !headless {
                    self.raster.clone()
                } else if headless {
                    None
                } else {
                    let vm = self.instance.as_mut().expect("valid plugin instance");
                    match vm.raster(&update.state, self.raster.as_ref()) {
                        Ok(image) => image,
                        Err(error) => {
                            self.fail(error);
                            return true;
                        }
                    }
                };
                let raster_changed = action
                    && self.raster.as_ref().map(|i| i.revision)
                        != image.as_ref().map(|i| i.revision);
                if changed || reset {
                    self.visual_inputs = None;
                }
                self.state = update.state;
                self.outputs = update.outputs;
                self.graphics = update.graphics;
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
    fn fail(&mut self, error: String) {
        self.error = Some(error);
        self.visual_inputs = None;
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
        self.needs_evaluation |= !self.plugin_states.is_empty();
        for state in self.plugin_states.values_mut() {
            state.visual_inputs = None;
            state.raster = None;
            if !headless {
                state.invalidate_audio();
            }
        }
    }

    /// Keep live audio but materialize Stable graphics and rasters only on
    /// `sync_visuals`. Headless mode always suppresses both.
    pub fn set_defer_visuals(&mut self, defer: bool) {
        if self.defer_visuals == defer {
            return;
        }
        self.defer_visuals = defer;
        self.invalidate_plugin_outputs();
        self.needs_evaluation |= !self.plugin_states.is_empty();
        for state in self.plugin_states.values_mut() {
            state.visual_inputs = None;
        }
    }

    pub fn set_plugins(&mut self, plugins: Registry) {
        if self.plugins.same(&plugins) {
            return;
        }
        self.plugin_states
            .retain(|_, state| self.plugins.same_plugin(&plugins, &state.definition));
        self.release_stable();
        self.plugins = plugins;
        self.synchronize_plugins(&self.circuit.clone());
        self.initialize_plugins();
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
                                s.visual_inputs = None;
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
    pub(crate) fn initialize_plugins(&mut self) {
        self.needs_evaluation |= !self.plugin_states.is_empty();
        self.apply_plugin_events(|_, _| Some(Event::Reset));
    }

    // Reset only new guests. A retained instance can have committed state and
    // pending drives when another component changes or a module is relinked.
    fn apply_plugin_events(&mut self, event_for: impl Fn(Id, &State) -> Option<Event>) -> bool {
        let mut changed = false;
        let mut faults = Vec::new();
        let mut drives = Vec::new();
        for entry in &self.plan.plugins {
            let id = self.circuit.components[entry.component].id;
            let Some(state) = self.plugin_states.get_mut(&id) else {
                continue;
            };
            let Some(event) = event_for(id, state) else {
                continue;
            };
            if !state.initialized || matches!(event, Event::Action { .. }) {
                let inputs = entry.values(&self.values).map(Into::into).collect();
                changed |= state.apply_event(
                    id,
                    inputs,
                    event,
                    self.headless,
                    self.defer_visuals,
                    &mut self.audio_events,
                );
            }
            // Missing modules have no phase plan. Their diagnostic and error
            // drives persist until a registry change creates a fresh instance.
            let target = if state.runtime_failure(&self.plugins).is_some() {
                &mut faults
            } else {
                &mut drives
            };
            target.extend(state.drives().map(|(i, v)| ((id, i), v)));
        }
        for (port, value) in drives {
            self.drive_port(port, value);
        }
        self.publish_plugin_faults(faults);
        changed
    }

    // Make only the failed component's error drives visible. Other queued
    // inputs and outputs still belong to the unfinished batch.
    fn publish_plugin_faults(&mut self, faults: Vec<(crate::network::Port, Value)>) {
        if !faults.is_empty() {
            self.release_dense();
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
        let changed = self.apply_plugin_events(|_, state| {
            Some(Event::Action {
                id: state.wall_clock_action.clone()?,
                argument: argument.clone(),
            })
        });
        if changed {
            self.invalidate_stable_values();
            self.needs_evaluation = true;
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
        let changed = self.apply_plugin_events(|target, _| {
            (target == id).then(|| Event::Action {
                id: action.clone(),
                argument: argument.clone(),
            })
        });
        if changed {
            self.invalidate_stable_values();
            self.needs_evaluation = true;
        }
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
                // Checkpoints store explicit guest state, never presentation caches.
                let inputs: Vec<_> = entry.values(&self.values).map(Into::into).collect();
                let graphics = vm.outputs(&inputs, &state.state)?.graphics;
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
    pub(crate) fn plugin_error(&self, id: Id) -> Option<&str> {
        self.plugin_states.get(&id)?.error.as_deref()
    }
    pub fn plugin_errors(&self) -> impl Iterator<Item = (Id, &str)> {
        self.plugin_states
            .iter()
            .filter_map(|(id, s)| s.error.as_deref().map(|e| (*id, e)))
    }
}
