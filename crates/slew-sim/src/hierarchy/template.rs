//! A validated expansion. No evaluator slots, Wasmtime stores or live signals.
use super::*;
use crate::{execution, network, stable as compiled};
use slew_core::Circuit;
use slew_plugin::Registry;

struct Definition {
    circuit: CircuitSnapshot,
    network: Arc<network::Network>,
    initial: Arc<network::Resolution>,
    plan: Arc<execution::Plan>,
    stable: Result<Arc<compiled::Template>, compiled::Failure>,
}

impl Definition {
    fn compile(circuit: CircuitSnapshot, plugins: &Registry) -> Self {
        let network = network::Network::compile(&circuit);
        let plan = execution::Plan::compile(&circuit, &network);
        let mut sim = Simulator {
            plugins: plugins.clone(),
            circuit,
            network: Arc::new(network),
            plan: Arc::new(plan),
            ..Simulator::default()
        };
        Self::capture(&mut sim)
    }

    fn capture(sim: &mut Simulator) -> Self {
        let initial = sim
            .initial_resolution
            .get_or_insert_with(|| {
                Arc::new(network::Resolution::new(&sim.network, &BTreeMap::new()))
            })
            .clone();
        Self {
            circuit: sim.circuit.clone(),
            network: sim.network.clone(),
            initial,
            plan: sim.plan.clone(),
            stable: sim.compile_stable(),
        }
    }

    // Used both for topology-only preflight and as the base for a runtime.
    fn bind(&self, plugins: &Registry) -> Simulator {
        Simulator {
            plugins: plugins.clone(),
            circuit: self.circuit.clone(),
            network: self.network.clone(),
            plan: self.plan.clone(),
            initial_resolution: Some(self.initial.clone()),
            stable_template: Some(self.stable.clone()),
            ..Simulator::default()
        }
    }
}

struct Expansion {
    project: Arc<Project>,
    root: Id,
    plugins: Registry,
    definitions: BTreeMap<Id, Definition>,
    instances: Vec<(Path, Id)>,
    bridges: Arc<Vec<Bridge>>,
    links: Option<Arc<links::Topology>>,
    schedule: Result<schedule::Schedule, compiled::Error>,
}

/// Immutable compilation for one root and its admitted plugin modules.
/// Clones share all definition data, including cached Stable rejections.
#[derive(Clone)]
pub struct CompiledTemplate(Arc<Expansion>);

impl CompiledTemplate {
    /// Shared topology and compiled programs, excluding
    /// the separately owned source project and the module cache.
    pub fn estimated_bytes(&self) -> usize {
        let t = &self.0;
        size_of::<Expansion>()
            + size_of_val(t.instances.as_slice())
            + t.instances
                .iter()
                .map(|(p, _)| size_of_val(p.as_slice()))
                .sum::<usize>()
            + size_of_val(t.bridges.as_slice())
            + t.bridges
                .iter()
                .map(|b| (b.parent.len() + b.child.len()) * size_of::<Id>())
                .sum::<usize>()
            + t.schedule.as_ref().map_or(0, |s| s.buffer_bytes())
            + t.links.as_ref().map_or(0, |l| l.buffer_bytes())
            + t.definitions
                .values()
                .map(|d| {
                    size_of::<Definition>()
                        + d.network.buffer_bytes()
                        + d.initial.buffer_bytes()
                        + d.stable.as_ref().map_or(0, |s| s.buffer_bytes())
                        + d.circuit.components.len() * size_of::<execution::Entry>()
                        + d.network.ports.len() * size_of::<(usize, Option<u8>, bool)>()
                })
                .sum::<usize>()
    }

    /// Reserve the major per-instance allocations before binding any stores.
    /// The live estimator refines this after initialization.
    pub fn initial_runtime_bytes(&self) -> usize {
        size_of::<ProjectSimulator>()
            + self
                .0
                .instances
                .iter()
                .map(|(_, id)| {
                    let d = &self.0.definitions[id];
                    size_of::<Instance>()
                        + d.initial.buffer_bytes()
                        + checkpoint::tree_bytes::<Id, [Value; 7]>(d.plan.decoders.len())
                        + d.network.nets.len() * size_of::<Value>()
                        + d.stable
                            .as_ref()
                            .map_or(d.plan.plugins.len(), |t| t.plugin_count())
                            * crate::plugins::STORE_BYTES
                })
                .sum::<usize>()
    }

    pub fn new(project: Arc<Project>, root: Id, plugins: &Registry) -> Result<Self, String> {
        project.validate()?;
        ProjectSimulator::check_hierarchy(&project, root)?;
        let mut definitions = BTreeMap::new();
        let mut bridges = Vec::new();
        let mut states = BTreeMap::new();
        visit_hierarchy(
            &project,
            root,
            &mut Default::default(),
            |path, index, entry| {
                let definition = entry.id;
                let def = definitions.entry(definition).or_insert_with(|| {
                    Definition::compile(CircuitSnapshot::Shared(project.clone(), index), plugins)
                });
                append_bridges(&mut bridges, &path, &entry.circuit);
                states.insert(
                    path,
                    Instance {
                        definition,
                        sim: def.bind(plugins),
                    },
                );
            },
        )?;
        let topology = ProjectSimulator {
            plugins: plugins.clone(),
            project,
            root,
            states,
            bridges: Arc::new(bridges),
            ..ProjectSimulator::default()
        };
        Ok(Self::assemble(&topology, definitions))
    }

    fn assemble(sim: &ProjectSimulator, definitions: BTreeMap<Id, Definition>) -> Self {
        let instances = sim
            .states
            .iter()
            .map(|(path, i)| (path.clone(), i.definition))
            .collect();
        let schedule = match sim.states.iter().find_map(|(path, instance)| {
            definitions[&instance.definition]
                .stable
                .as_ref()
                .err()
                .map(|reason| compiled::Error {
                    path: path.clone(),
                    reason: reason.clone(),
                })
        }) {
            Some(error) => Err(error),
            None => schedule::Schedule::compile(sim),
        };
        let links = schedule
            .as_ref()
            .ok()
            .and_then(|s| links::Topology::compile(&sim.states, &sim.bridges, s));
        Self(Arc::new(Expansion {
            project: sim.project.clone(),
            root: sim.root,
            plugins: sim.plugins.clone(),
            instances,
            definitions,
            bridges: sim.bridges.clone(),
            schedule,
            links,
        }))
    }

    pub(super) fn registry(&self) -> Registry {
        self.0.plugins.clone()
    }
    pub(super) fn schedule(&self) -> Result<&schedule::Schedule, compiled::Error> {
        self.0.schedule.as_ref().map_err(Clone::clone)
    }
    pub(super) fn topology(&self) -> Option<Arc<links::Topology>> {
        self.0.links.clone()
    }

    pub(crate) fn combinational_parts(
        &self,
    ) -> Result<
        (
            &Circuit,
            &network::Network,
            crate::combinational::CompiledCircuit,
        ),
        crate::combinational::CombinationalError,
    > {
        use crate::combinational::{BoundaryReason, Classification, classify};
        for (&id, d) in &self.0.definitions {
            let refusal = |component, message| crate::combinational::CombinationalError {
                path: self
                    .0
                    .instances
                    .iter()
                    .find(|(_, def)| *def == id)
                    .expect("instantiated definition")
                    .0
                    .clone(),
                component: Some(component),
                message,
            };
            for c in &d.circuit.components {
                if let Classification::Boundary(reason) = classify(c)
                    && !matches!(
                        reason,
                        BoundaryReason::Hierarchy | BoundaryReason::ExternalInput
                    )
                {
                    return Err(refusal(
                        c.id,
                        format!(
                            "Circuit {id}, component {} ({:?}): {reason:?}",
                            c.id, c.kind
                        ),
                    ));
                }
                if id != self.root()
                    && c.kind == Kind::Pin
                    && !c.output
                    && c.pin.three_state
                    && c.pin.pull != slew_core::PinPull::None
                {
                    return Err(refusal(
                        c.id,
                        format!(
                            "Circuit {id}, pulled three-state input {} retains initial state",
                            c.id
                        ),
                    ));
                }
            }
        }
        let schedule = self.schedule()?;
        schedule.require_combinational_topology()?;
        let root = &self.0.definitions[&self.root()];
        let compiled = if schedule.active.len() > 1 {
            schedule::Schedule::flatten(&self.bind(self.registry())?)?
        } else {
            schedule
                .programs
                .get(&self.root())
                .unwrap_or_else(|| root.stable.as_ref().expect("preflighted definition"))
                .compiled
                .clone()
        };
        Ok((&root.circuit, &root.network, compiled))
    }

    pub fn root(&self) -> Id {
        self.0.root
    }
    pub fn shares_compilation(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(super) fn bind(&self, plugins: Registry) -> Result<ProjectSimulator, String> {
        let t = &self.0;
        if !t.plugins.same_modules(&plugins) {
            return Err("Plugin registry differs from the compiled template.".into());
        }
        let audio_events = crate::plugins::audio::AudioQueue::default();
        let states = t
            .instances
            .iter()
            .map(|(path, id)| {
                let id = *id;
                (
                    path.clone(),
                    Instance {
                        definition: id,
                        sim: Simulator {
                            audio_events: audio_events.at(path),
                            ..t.definitions[&id].bind(&plugins)
                        },
                    },
                )
            })
            .collect();
        Ok(ProjectSimulator {
            audio_events,
            plugins,
            project: t.project.clone(),
            template: Some(self.clone()),
            root: t.root,
            states,
            bridges: t.bridges.clone(),
            ..ProjectSimulator::default()
        })
    }
}

impl ProjectSimulator {
    /// Create a fresh runtime without recompiling or sharing any guest execution state.
    pub fn from_template(template: CompiledTemplate, plugins: Registry) -> Result<Self, String> {
        Self::from_template_with_headless(template, plugins, false)
    }

    /// Choose the policy before initialization, including plugin reset events.
    pub fn from_template_with_headless(
        template: CompiledTemplate,
        plugins: Registry,
        headless: bool,
    ) -> Result<Self, String> {
        let mut runtime = template.bind(plugins)?;
        runtime.set_headless(headless);
        for state in runtime.states.values_mut() {
            let sim = &mut state.sim;
            let circuit = sim.circuit.clone();
            sim.synchronize_displays(&circuit);
            sim.synchronize_terminals(&circuit);
            sim.synchronize_plugins(&circuit);
            sim.adapt_state(&circuit);
            sim.initialize();
        }
        runtime.refresh_bridges();
        Ok(runtime)
    }

    pub(super) fn current_template(&mut self) -> CompiledTemplate {
        if let Some(template) = &self.template {
            return template.clone();
        }
        // Synchronization defers immutable compilation until the first batch.
        let mut definitions = BTreeMap::new();
        for instance in self.states.values_mut() {
            let def = definitions
                .entry(instance.definition)
                .or_insert_with(|| Definition::capture(&mut instance.sim));
            instance.sim.stable_template = Some(def.stable.clone());
        }
        let template = CompiledTemplate::assemble(self, definitions);
        self.template = Some(template.clone());
        template
    }
}
