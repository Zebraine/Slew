//! Session-owned root circuit simulation and current signal observations.
pub(crate) mod batch;
mod checkpoint;
pub(crate) mod combinational;
pub(crate) use checkpoint::Saved;
pub(crate) mod condition;
pub(crate) mod control;
pub(crate) mod explain;
pub(crate) mod memory;
pub(crate) mod observe;
pub(crate) mod run;
pub(crate) mod target;
pub(crate) mod testbench;
pub(crate) mod vcd;
mod view;
use crate::Result;
use crate::memory::{Category, MemoryGovernor, MemoryLease};
use crate::plugins::load_dependencies;
use crate::project::{Cache, Compilation, Session};
use serde_json::{Value, json};
use slew_core::{Kind, Project};
use slew_sim::{Bit, Problem, ProjectSimulator, Value as Signal};
use std::sync::Arc;
use target::{Port, Scope, resolve_watch};

pub(crate) fn word(value: &Value, width: u8) -> Result<u32> {
    let number = if let Some(s) = value.as_str() {
        let (digits, radix) = if let Some(hex) = s.strip_prefix("0x") {
            (hex, 16)
        } else {
            (s.strip_prefix("0b").unwrap_or(s), 2)
        };
        if digits.is_empty() || digits.len() > 32 || digits.starts_with('+') {
            return Err(crate::Error::invalid("Invalid word literal."));
        }
        u32::from_str_radix(digits, radix).map_err(crate::Error::invalid)?
    } else {
        value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                crate::Error::invalid("Expected an unsigned word, 0x hex or binary string.")
            })?
    };
    if width == 0 || number > (u32::MAX >> (32 - width)) {
        return Err(crate::Error::invalid(format!(
            "Value exceeds {width}-bit width."
        )));
    }
    Ok(number)
}

fn value(v: Signal) -> Value {
    json!({"bits":v.width(),"binary":v.binary(),"number":v.number()})
}
fn tone(v: Option<Signal>, mismatch: bool) -> &'static str {
    if mismatch {
        return "width_mismatch";
    }
    match v {
        None => "unknown",
        Some(v) if v.contains(Bit::Error) => "error",
        Some(v) if v.width() == 0 || v.contains(Bit::Unknown) => "unknown",
        Some(v) if v.width() > 1 => "bus",
        Some(v) if v.number() == Some(1) => "high",
        Some(_) => "low",
    }
}

pub(crate) struct Runtime {
    sim: ProjectSimulator,
    template: Arc<Template>,
    lease: MemoryLease,
    failure: Option<String>,
    progress: observe::Progress,
    step_origin: u64,
}

/// Holds the admission for a compilation across cache eviction, forks and
/// worker startup. No guest store is constructed on the dispatch thread.
pub(crate) struct Template {
    compilation: Arc<Compilation>,
    project: Arc<Project>,
    registry: slew_plugin::Registry,
    plugins: Vec<Value>,
    memory: Arc<MemoryGovernor>,
    root: slew_core::Id,
}

impl Template {
    pub(crate) fn prepare(
        cache: &Cache,
        doc: &Session,
        project: &Arc<Project>,
        root: slew_core::Id,
    ) -> Result<Arc<Self>> {
        let (registry, plugins) = load_dependencies(
            project,
            doc.path.parent().expect("absolute project file"),
            doc.wasm_cache.as_deref(),
        );
        let compilation = cache.compile(project, root, &registry, &doc.source)?;
        Ok(Arc::new(Self {
            compilation,
            project: project.clone(),
            registry,
            plugins,
            memory: cache.memory.clone(),
            root,
        }))
    }
}

impl Runtime {
    pub(crate) fn open_template(template: Arc<Template>, category: Category) -> Result<Self> {
        let compiled = &template.compilation.template;
        let lease = template.memory.try_reserve(
            compiled
                .as_ref()
                .map_or(0, slew_sim::CompiledTemplate::initial_runtime_bytes),
            category,
        )?;
        let sim = match compiled {
            Ok(plan) => ProjectSimulator::from_template_with_headless(
                plan.clone(),
                template.registry.clone(),
                true,
            )
            .expect("matching module registry"),
            Err(_) => {
                // Keep the existing failed-open diagnostic envelope on invalid hierarchies.
                let mut sim = ProjectSimulator::default();
                sim.set_headless(true);
                sim.set_plugins(template.registry.clone());
                sim.synchronize(&template.project, template.root);
                sim
            }
        };
        let mut runtime = Self {
            sim,
            template,
            lease,
            failure: None,
            progress: Default::default(),
            step_origin: 0,
        };
        runtime.initialize();
        runtime.account()?;
        Ok(runtime)
    }

    /// Simulation-driven RAM, plugin and waveform growth may only be known
    /// after applying a stimulus. Restore both queued and settled state on
    /// admission failure. Isolated tests simply discard their private runtime.
    pub(crate) fn admitted(
        &mut self,
        command: impl FnOnce(&mut Self) -> Result<Value>,
    ) -> Result<Value> {
        let before = self.sim.savepoint();
        let bytes = self.lease.bytes();
        let failure = self.failure.clone();
        let origin = self.step_origin;
        let progress = self.progress.clone();
        let result = command(self);
        if result.as_ref().is_err_and(|e| e.code == "memory_limit")
            && let Some(before) = before
        {
            before
                .rollback(&mut self.sim)
                .map_err(|e| crate::Error::new("invalid_state", e))?;
            self.failure = failure;
            self.progress = progress;
            self.step_origin = origin;
            self.lease.resize(bytes)?;
        }
        result
    }

    fn reserve_growth(&mut self) -> Result<()> {
        self.lease
            .resize(self.lease.bytes().max(self.sim.estimated_bytes()))
    }

    fn account(&mut self) -> Result<()> {
        self.lease.resize(self.sim.estimated_bytes())
    }

    pub(crate) fn root(&self) -> slew_core::Id {
        self.sim.root()
    }

    fn initialize(&mut self) {
        self.progress = Default::default();
        self.failure = self.sim.error().map(str::to_owned);
        self.check_execution();
        if self.failure.is_some() {
            return;
        }
        self.propagate();
    }

    fn propagate(&mut self) {
        let outcome = self.progress.capture(self.sim.settle_report());
        self.finish_propagation(outcome);
    }

    fn finish_propagation(&mut self, outcome: std::result::Result<(), slew_sim::stable::Error>) {
        if let Err(e) = outcome {
            self.progress.fault = Some(e.clone());
            self.failure = Some(e.to_string());
        }
        self.check_execution();
    }

    fn check_execution(&mut self) {
        if self.failure.is_none() {
            self.failure = self
                .sim
                .runtime_plugin_failure()
                .map(str::to_owned)
                .or_else(|| {
                    self.sim
                        .limited()
                        .then(|| "Propagation limit reached.".into())
                });
        }
        if self.failure.is_some() {
            self.sim.set_enabled(false);
        }
    }

    pub(crate) fn state(&self, project: &Project, session: &str) -> Value {
        self.full_state(project, session, &Scope::root(project, &self.sim))
    }

    pub(crate) fn observe(
        &self,
        project: &Project,
        session: &str,
        path: Option<&[Value]>,
        watch: Option<&[Value]>,
        observe: Option<&observe::Observation>,
    ) -> Result<Value> {
        if path.is_none() && watch.is_none() && observe.is_none() {
            return Ok(self.state(project, session));
        }
        let scope = if path.is_none_or(<[Value]>::is_empty) && watch.is_none() {
            Scope::root(project, &self.sim)
        } else {
            Scope::resolve(project, &self.sim, path.unwrap_or_default())?
        };
        let mut state = if let Some(references) = watch {
            let ports = resolve_watch(project, &self.sim, &scope, references)?;
            self.compact(project, session, &scope, Some(&ports))
        } else {
            let mut state = self.full_state(project, session, &scope);
            scope.describe(&mut state);
            state
        };
        if let Some(obs) = observe {
            obs.validate()?;
            obs.attach(self, project, &scope, &mut state);
            self.attach_progress(&mut state);
        }
        Ok(state)
    }

    fn root_info(&self, project: &Project) -> Value {
        let def = project.circuit(self.root()).expect("selected circuit");
        json!({"id":def.id,"name":def.name})
    }

    fn compact(
        &self,
        project: &Project,
        session: &str,
        scope: &Scope<'_>,
        watch: Option<&[Port<'_>]>,
    ) -> Value {
        let sim = &self.sim;
        let mut data = json!({"session_id":session,"main":project.main,"root":self.root_info(project),"enabled":sim.enabled(),"limited":sim.limited(),
            "steps":sim.steps() - self.step_origin,"ticks":sim.ticks(),"pending_count":sim.pending_count(),
            "failure":self.failure,
            "diagnostics":self.diagnostics(&scope.path)});
        scope.describe(&mut data);
        if let Some(ports) = watch {
            data["watch"] = ports.iter().map(|port| port.project(sim)).collect();
        } else if let Some(view) = sim.view(&scope.path) {
            for (field, kind) in [("pins", Kind::Pin), ("probes", Kind::Probe)] {
                data[field] = scope.def.circuit.components.iter().filter(|c| c.kind == kind).map(|c| {
                    let v = view.port_value(c.id, 0);
                    json!({"id":c.id,"label":c.label,"value":v.map(value),"tone":tone(v,view.port_mismatch(c.id,0))})
                }).collect();
            }
        }
        data
    }

    fn full_state(&self, project: &Project, session: &str, scope: &Scope<'_>) -> Value {
        let sim = &self.sim;
        let mut components = Vec::new();
        let mut wires = Vec::new();
        let mut pins = Vec::new();
        let mut probes = Vec::new();
        let mut inputs = Vec::new();
        if let Some(root) = sim.view(&scope.path) {
            let circuit = &scope.def.circuit;
            for c in &circuit.components {
                let mut ports = Vec::new();
                let mut drives = Vec::new();
                for index in 0..c.local_ports().len() {
                    if let Some(v) = root.port_value(c.id, index) {
                        ports.push(json!({"index":index,"value":value(v),"tone":tone(Some(v),root.port_mismatch(c.id,index))}));
                    }
                    if let Some(drive) = root.drive_value(c.id, index) {
                        drives.push(drive);
                    }
                }
                let input = root.input(c.id);
                let observed = if matches!(c.kind, Kind::Pin | Kind::Probe | Kind::Led) {
                    root.port_value(c.id, 0)
                } else {
                    root.stored_value(c.id)
                        .or(input)
                        .or(match drives.as_slice() {
                            [only] => Some(*only),
                            _ => None,
                        })
                };
                let observed_tone = tone(
                    observed,
                    matches!(c.kind, Kind::Pin | Kind::Probe | Kind::Led)
                        && root.port_mismatch(c.id, 0),
                );
                components.push(json!({"id":c.id,"kind":c.kind.name(),"label":c.label,"value":observed.map(value),"tone":observed_tone,"ports":ports}));
                let reading = || json!({"id":c.id,"label":c.label,"value":observed.map(value),"tone":observed_tone});
                match c.kind {
                    Kind::Pin => pins.push(reading()),
                    Kind::Probe => probes.push(reading()),
                    _ => {}
                }
                if let Some(v) = input {
                    inputs.push(json!({"id":c.id,"label":c.label,"value":value(v),"tone":tone(Some(v),false)}));
                }
            }
            for w in &circuit.wires {
                let v = root.wire_value(w.id);
                let mismatch = root.wire_mismatch(w.id);
                wires.push(json!({"id":w.id,"value":v.map(value),"width_mismatch":mismatch,"tone":tone(v,mismatch)}));
            }
        }
        let diagnostics = self.diagnostics(&scope.path);
        let mut data = json!({"session_id":session,"main":project.main,"root":self.root_info(project),"enabled":sim.enabled(),"limited":sim.limited(),"steps":sim.steps() - self.step_origin,"ticks":sim.ticks(),
        "pending_count":sim.pending_count(),"error":self.failure,"components":components,"wires":wires,"pins":pins,"probes":probes,"inputs":inputs,"diagnostics":diagnostics,"plugins":self.template.plugins});
        if self.failure.is_some() {
            self.attach_progress(&mut data);
        }
        data
    }

    fn diagnostics(&self, path: &[slew_core::Id]) -> Vec<Value> {
        let sim = &self.sim;
        let mut diagnostics: Vec<_> = sim
            .diagnostics(path)
            .into_iter()
            .map(|d| {
                let problem = match d.problem {
                    Problem::WidthMismatch => "width_mismatch",
                    Problem::ErrorSignal => "error_signal",
                    Problem::PropagationLimit => "propagation_limit",
                };
                json!({"problem":problem,"components":d.components,"wires":d.wires})
            })
            .collect();
        for (path, id, message) in sim.plugin_failures() {
            diagnostics.push(json!({"problem":"plugin_error","instance_path":path,"components":[id],"wires":[],"message":message}));
        }
        diagnostics
    }
}
