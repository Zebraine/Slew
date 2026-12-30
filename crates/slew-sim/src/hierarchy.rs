//! Isolated circuit instances linked by directional, four-state interface signals.
pub(crate) mod changes;
mod checkpoint;
pub mod explain;
pub use checkpoint::{ProjectCheckpoint, Savepoint};
mod control;
mod quiescence;
pub use quiescence::PluginStateSnapshot;
mod schedule;
mod selection;
pub use selection::SignalSelection;
mod template;
mod views;
use std::sync::Arc;
pub use template::CompiledTemplate;
mod links;
mod stable;
#[cfg(test)]
mod tests;
use crate::{CircuitSnapshot, Diagnostic, Problem, Simulator, Value};
use slew_core::{Id, Kind, Project};
use std::collections::BTreeMap;

type Path = Vec<Id>;
struct Instance {
    definition: Id,
    sim: Simulator,
}
struct CachedRoot {
    states: BTreeMap<Path, Instance>,
    ticks: u64,
}
struct Bridge {
    parent: Path,
    instance: Id,
    index: usize,
    child: Path,
    pin: Id,
    output: bool,
}

impl Bridge {
    fn endpoints(&self) -> (&Path, crate::network::Port, &Path, crate::network::Port) {
        let external = (self.instance, self.index);
        let internal = (self.pin, 0);
        if self.output {
            (&self.child, internal, &self.parent, external)
        } else {
            (&self.parent, external, &self.child, internal)
        }
    }
}

pub struct ProjectSimulator {
    audio_events: crate::plugins::audio::AudioQueue,
    headless: bool,
    defer_visuals: bool,
    plugins: slew_plugin::Registry,
    project: Arc<Project>,
    template: Option<CompiledTemplate>,
    root: Id,
    states: BTreeMap<Path, Instance>,
    bridges: Arc<Vec<Bridge>>,
    links: links::Cache,
    cached_roots: BTreeMap<Id, CachedRoot>,
    ticks: u64,
    enabled: bool,
    progress: crate::progress::Propagation,
    limited: bool,
    error: Option<String>,
    views: views::Views,
    stable_active: bool,
    state_mutated: bool,
    plugin_history_mutated: bool,
}
impl Default for ProjectSimulator {
    fn default() -> Self {
        Self {
            audio_events: Default::default(),
            headless: false,
            defer_visuals: false,
            plugins: Default::default(),
            project: Arc::default(),
            template: None,
            root: 0,
            states: BTreeMap::new(),
            bridges: Arc::default(),
            links: links::Cache::default(),
            cached_roots: BTreeMap::new(),
            ticks: 0,
            enabled: true,
            progress: crate::progress::Propagation::default(),
            limited: false,
            error: None,
            views: views::Views::default(),
            stable_active: false,
            state_mutated: false,
            plugin_history_mutated: false,
        }
    }
}
pub(crate) fn visit_hierarchy(
    project: &Project,
    root: Id,
    context: &mut slew_core::ValidationContext,
    mut visit: impl FnMut(Path, usize, &slew_core::CircuitDefinition),
) -> Result<(), String> {
    let mut stack = vec![(vec![], root)];
    let (mut items, mut instances) = (0, 0);
    while let Some((path, id)) = stack.pop() {
        context.at(Some(id), None, "hierarchy");
        instances += 1;
        if path.len() > 32 || instances > 1024 {
            if path.len() > 32 {
                context.limit("hierarchy.depth", path.len(), 32);
            } else {
                context.limit("hierarchy.instances", instances, 1024);
            }
            context.path = path;
            return Err("Hierarchy exceeds 32 levels or 1024 instances.".into());
        }
        let (index, definition) = project
            .circuits
            .iter()
            .enumerate()
            .find(|(_, d)| d.id == id)
            .ok_or_else(|| {
                context.path = path.clone();
                "Missing circuit"
            })?;
        let circuit = &definition.circuit;
        items += circuit.components.len() + circuit.wires.len();
        if items > slew_core::MAX_PROJECT_ITEMS {
            context.limit("hierarchy.items", items, slew_core::MAX_PROJECT_ITEMS);
            context.path = path;
            return Err("Expanded hierarchy exceeds 65536 items.".into());
        }
        for component in &circuit.components {
            if let Kind::Subcircuit(child) = component.kind {
                let mut next = path.clone();
                next.push(component.id);
                stack.push((next, child));
            }
        }
        visit(path, index, definition);
    }
    Ok(())
}

fn append_bridges(bridges: &mut Vec<Bridge>, path: &[Id], circuit: &slew_core::Circuit) {
    for c in &circuit.components {
        if let Kind::Subcircuit(_) = c.kind {
            let mut child = path.to_vec();
            child.push(c.id);
            for (index, port) in c.interface.ports.iter().enumerate() {
                bridges.push(Bridge {
                    parent: path.to_vec(),
                    instance: c.id,
                    index,
                    child: child.clone(),
                    pin: port.pin,
                    output: port.output,
                });
            }
        }
    }
}

impl ProjectSimulator {
    /// Check expansion budgets for one root of a validated project without creating runtime state.
    pub fn check_hierarchy(project: &Project, root: Id) -> Result<(), String> {
        Self::check_hierarchy_with(project, root, &mut Default::default())
    }

    pub fn check_hierarchy_with(
        project: &Project,
        root: Id,
        context: &mut slew_core::ValidationContext,
    ) -> Result<(), String> {
        visit_hierarchy(project, root, context, |_, _, _| {})
    }

    /// First execution fault across active instances, excluding missing modules.
    pub fn runtime_plugin_failure(&self) -> Option<&str> {
        self.states
            .values()
            .find_map(|s| s.sim.runtime_plugin_failure())
    }
    pub fn plugin_failures(&self) -> Vec<(Vec<Id>, Id, String)> {
        self.states
            .iter()
            .flat_map(|(path, instance)| {
                instance
                    .sim
                    .plugin_errors()
                    .map(|(id, e)| (path.clone(), id, e.into()))
            })
            .collect()
    }
    /// Select the presentation policy for this hierarchy, including inactive roots.
    pub fn set_headless(&mut self, headless: bool) {
        if self.headless == headless {
            return;
        }
        self.headless = headless;
        self.views.clear_cache();
        for instance in self.states.values_mut().chain(
            self.cached_roots
                .values_mut()
                .flat_map(|root| root.states.values_mut()),
        ) {
            instance.sim.set_headless(headless);
        }
    }
    /// Defer only plugin drawing. Audio and electrical work still run at every commit.
    pub fn set_defer_visuals(&mut self, defer: bool) {
        if self.defer_visuals == defer {
            return;
        }
        self.defer_visuals = defer;
        self.views.clear_cache();
        for instance in self.states.values_mut().chain(
            self.cached_roots
                .values_mut()
                .flat_map(|root| root.states.values_mut()),
        ) {
            instance.sim.set_defer_visuals(defer);
        }
    }

    /// Refresh only the visible instance, including when paused between batches.
    /// Inlined instances contain pure logic only and have no plugin state.
    pub fn sync_visuals(&mut self, path: &[Id]) -> Result<(), crate::stable::Error> {
        if let Some(instance) = self.states.get_mut(path)
            && let Err(mut error) = instance.sim.sync_visuals()
        {
            self.enabled = false;
            error.path = path.to_vec();
            return Err(error);
        }
        Ok(())
    }

    pub fn set_plugins(&mut self, plugins: slew_plugin::Registry) {
        if self.plugins.same(&plugins) {
            return;
        }
        self.clear_signal_changes();
        self.materialize_views();
        self.links = links::Cache::default();
        self.stable_active = false;
        self.plugins = plugins;
        self.template = None;
        for instance in self.states.values_mut().chain(
            self.cached_roots
                .values_mut()
                .flat_map(|c| c.states.values_mut()),
        ) {
            instance.sim.set_plugins(self.plugins.clone());
        }
        self.progress.restart();
        self.limited = false;
    }
    /// Consume events once, in commit order across all active instance paths.
    pub fn drain_audio(&mut self) -> Vec<crate::PluginAudioEvent> {
        self.audio_events.drain()
    }

    pub fn has_wall_clock_plugins(&self) -> bool {
        self.states.values().any(|s| s.sim.has_wall_clock_plugins())
    }

    pub fn sync_wall_clock(&mut self, unix_seconds: u64) -> bool {
        let mut changed = false;
        for instance in self.states.values_mut() {
            changed |= instance.sim.sync_wall_clock(unix_seconds);
        }
        if changed {
            self.state_mutated = true;
            self.progress.restart();
            self.limited = false;
        }
        changed
    }

    pub fn plugin_action(&mut self, path: &[Id], id: Id, action: String, argument: String) -> bool {
        if let Some(instance) = self.states.get_mut(path) {
            let changed = instance.sim.plugin_action(id, action, argument);
            self.progress.restart();
            self.limited = false;
            changed
        } else {
            false
        }
    }
    pub fn synchronize(&mut self, project: &Project, root: Id) -> bool {
        let snapshot = if *self.project == *project {
            self.project.clone()
        } else {
            Arc::new(project.clone())
        };
        self.synchronize_shared(snapshot, root)
    }

    // A parked instance needs its old circuit for state adaptation on return.
    // Move unchanged definitions to the new snapshot and detach only changed
    // or removed ones, once per definition, so no old project stays pinned.
    fn rebind_parked(&mut self, project: &Arc<Project>) {
        let mut definitions = BTreeMap::new();
        for root in self.cached_roots.values_mut() {
            for instance in root.states.values_mut() {
                let old = &mut instance.sim.circuit;
                if matches!(old, CircuitSnapshot::Shared(..)) {
                    let next = definitions.entry(instance.definition).or_insert_with(|| {
                        match project
                            .circuits
                            .iter()
                            .position(|d| d.id == instance.definition && d.circuit == **old)
                        {
                            Some(i) => CircuitSnapshot::Shared(project.clone(), i),
                            None => CircuitSnapshot::Standalone(Arc::new((**old).clone())),
                        }
                    });
                    *old = next.clone();
                }
            }
        }
    }

    /// Reuse the caller's immutable project across all active instances.
    /// Inputs, storage and execution state remain local to each instance.
    pub fn synchronize_shared(&mut self, project: Arc<Project>, root: Id) -> bool {
        let same_project = Arc::ptr_eq(&self.project, &project);
        if same_project && self.root == root {
            return false;
        }
        self.state_mutated = false;
        self.plugin_history_mutated = false;
        self.audio_events.clear();
        self.clear_signal_changes();
        self.materialize_views();
        self.links = links::Cache::default();
        let same_root = self.root == root;
        let mut old = if same_root {
            std::mem::take(&mut self.states)
        } else {
            if !self.states.is_empty() && project.circuit(self.root).is_some() {
                // A state-only transition can require another pass without
                // leaving any pending drives to wake the restored root.
                if self.stable_active {
                    self.states.get_mut(&[][..]).unwrap().sim.needs_evaluation = true;
                }
                for instance in self.states.values_mut() {
                    instance.sim.release_stable();
                }
                self.cached_roots.insert(
                    self.root,
                    CachedRoot {
                        states: std::mem::take(&mut self.states),
                        ticks: self.ticks,
                    },
                );
            }
            let cached = self.cached_roots.remove(&root);
            self.ticks = cached.as_ref().map_or(0, |c| c.ticks);
            cached.map_or_else(BTreeMap::new, |c| c.states)
        };
        self.cached_roots
            .retain(|id, _| project.circuit(*id).is_some());
        if !same_project {
            self.rebind_parked(&project);
        }
        self.project = project.clone();
        self.template = None;
        self.root = root;
        self.states.clear();
        self.bridges = Arc::default();
        self.error = None;
        let compiled = (|| {
            project.validate()?;
            if project.circuit(root).is_none() {
                return Err("Missing simulation root.".into());
            }
            let mut changed = !same_root;
            visit_hierarchy(
                &project,
                root,
                &mut Default::default(),
                |path, index, entry| {
                    let definition = entry.id;
                    let mut instance = old
                        .remove(&path)
                        .filter(|s| s.definition == definition)
                        .unwrap_or_else(|| {
                            changed = true;
                            Instance {
                                definition,
                                sim: Simulator {
                                    headless: self.headless,
                                    defer_visuals: self.defer_visuals,
                                    audio_events: self.audio_events.at(&path),
                                    ..Simulator::default()
                                },
                            }
                        });
                    instance.sim.set_plugins(self.plugins.clone());
                    changed |= instance
                        .sim
                        .synchronize_snapshot(CircuitSnapshot::Shared(project.clone(), index));
                    append_bridges(
                        Arc::get_mut(&mut self.bridges).unwrap(),
                        &path,
                        &entry.circuit,
                    );
                    self.states.insert(path, instance);
                },
            )?;
            changed |= !old.is_empty();
            Ok(changed)
        })();
        match compiled {
            Ok(changed) => {
                if changed {
                    self.stable_active = false;
                    // A descendant edit can change its ancestor's expression program.
                    // A shared convergence stop also marked unchanged instances.
                    for state in self.states.values_mut() {
                        state.sim.release_stable();
                        if state.sim.limited {
                            state.sim.limited = false;
                            state.sim.progress.restart();
                        }
                    }
                    self.progress.reset();
                    self.limited = false;
                }
                self.refresh_bridges();
                changed
            }
            Err(e) => {
                self.stable_active = false;
                self.states.clear();
                self.bridges = Arc::default();
                self.error = Some(e);
                true
            }
        }
    }
    fn refresh_bridges(&mut self) {
        // Gather before mutating: one deterministic boundary batch, independent of tree order.
        let values: Vec<_> = self
            .bridges
            .iter()
            .map(|b| {
                if b.output {
                    self.states[&b.child].sim.port_value(b.pin, 0)
                } else {
                    self.states[&b.parent].sim.port_value(b.instance, b.index)
                }
            })
            .collect();
        for (bridge, value) in self.bridges.iter().zip(values) {
            if let Some(value) = value {
                if bridge.output {
                    self.states
                        .get_mut(&bridge.parent)
                        .unwrap()
                        .sim
                        .drive_port((bridge.instance, bridge.index), value);
                } else {
                    self.states
                        .get_mut(&bridge.child)
                        .unwrap()
                        .sim
                        .external_input(bridge.pin, value);
                }
            }
        }
    }
    /// Circuit selected by the last synchronization, including failed preflight.
    pub fn root(&self) -> Id {
        self.root
    }

    pub fn view(&self, path: &[Id]) -> Option<&Simulator> {
        let state = self.states.get(path)?;
        Some(self.projected_view(path, state).unwrap_or(&state.sim))
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn limited(&self) -> bool {
        self.limited
    }
    pub fn steps(&self) -> u64 {
        self.progress.steps()
    }
    pub fn pending_count(&self) -> usize {
        self.pending_drives() + usize::from(self.stable_active)
    }
    fn pending_drives(&self) -> usize {
        if self.views.active {
            let schedule = self.template.as_ref().unwrap().schedule().unwrap();
            return schedule
                .active
                .iter()
                .map(|a| self.states[&a.path].sim.pending_count())
                .sum();
        }
        self.states.values().map(|s| s.sim.pending_count()).sum()
    }
    pub fn set_enabled(&mut self, enabled: bool) {
        self.views.clear_cache();
        self.enabled = enabled;
        if enabled {
            self.limited = false;
            self.progress.restart();
            for state in self.states.values_mut() {
                state.sim.set_enabled(true);
            }
        }
    }
    pub fn reset(&mut self) {
        self.state_mutated = false;
        self.plugin_history_mutated = false;
        self.views = views::Views::default();
        self.links = links::Cache::default();
        self.stable_active = false;
        self.cached_roots.clear();
        self.ticks = 0;
        self.audio_events.clear();
        for state in self.states.values_mut() {
            state.sim.reset_devices();
            if let Some(changes) = &mut state.sim.changes {
                changes.reset();
            }
        }
        self.progress.reset();
        self.limited = false;
        self.refresh_bridges();
    }
    pub fn ticks(&self) -> u64 {
        self.ticks
    }
    /// True for actual clock sources in the active hierarchy. A persistence display can
    /// consume desktop ticks on its own, but is not a clock source for headless controls.
    pub fn has_clock_source(&self) -> bool {
        self.states
            .values()
            .any(|s| !s.sim.plan.clocks.is_empty() || s.sim.instruments.has_pulses())
    }
    pub fn has_clocks(&self) -> bool {
        self.states.values().any(|s| s.sim.has_clocks())
    }
    pub fn tick(&mut self) -> bool {
        if self.limited || self.error.is_some() || self.pending_count() > 0 || !self.has_clocks() {
            return false;
        }
        for state in self.states.values_mut() {
            self.state_mutated |= state.sim.tick_clocks();
        }
        self.ticks = self.ticks.saturating_add(1);
        true
    }
    pub fn diagnostics(&self, path: &[Id]) -> Vec<Diagnostic> {
        let mut out = vec![];
        for (child, state) in &self.states {
            if child == path {
                out.extend(self.view(child).unwrap().diagnostics());
            } else if child.starts_with(path)
                && let Some(instance) = child.get(path.len())
            {
                self.descendant_problems(child, &state.sim, |problem| {
                    out.push(Diagnostic {
                        problem,
                        components: vec![*instance],
                        wires: vec![],
                    });
                });
            }
        }
        if self.limited {
            out.push(Diagnostic {
                problem: Problem::PropagationLimit,
                components: vec![],
                wires: vec![],
            });
        }
        out
    }
}
