//! Declarative tests own a fresh runtime and share immutable projects, circuit plans and Wasm modules.
use super::{
    Port, ProjectSimulator, Runtime, Scope, Signal, SimulationMode,
    condition::{Condition, MAX_PREDICATES, Test},
    control::Input,
    memory::{MemoryEdit, MemoryWrite, range_end},
    resolve_watch,
    run::MAX_TICKS,
    target::component_target,
    value,
    vcd::{Vcd, Wave},
    word,
};
use crate::{
    Error, Result, Service,
    project::{Session, reference::Reference},
    supplied,
};
use logisim_core::{Kind, Project};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::Arc};

pub(crate) const MAX_STEPS: usize = 4096;
const WINDOW: usize = 16;

fn one() -> u64 {
    1
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(default, deserialize_with = "supplied")]
    pub(super) circuit: Option<Value>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) mode: Option<SimulationMode>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) reset: Option<bool>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) auto_settle: Option<bool>,
    #[serde(default)]
    setup: Vec<Value>,
    steps: Vec<Value>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) watch: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "supplied")]
    vcd: Option<Vcd>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    SetInput {
        target: Value,
        #[serde(default, deserialize_with = "supplied")]
        value: Option<u32>,
        #[serde(default, deserialize_with = "supplied")]
        unknown: Option<bool>,
    },
    PluginAction {
        target: Value,
        action: String,
        #[serde(default)]
        argument: String,
    },
    MemoryWrite {
        target: Value,
        #[serde(flatten)]
        edit: MemoryEdit,
    },
    #[serde(rename = "step")]
    Batch {
        #[serde(default = "one")]
        count: u64,
    },
    Settle {},
    Tick {
        #[serde(default = "one")]
        count: u64,
    },
    Run {
        ticks: u64,
        #[serde(default, deserialize_with = "supplied")]
        until: Option<Value>,
    },
    Assert {
        target: Value,
        op: String,
        #[serde(default, deserialize_with = "supplied")]
        value: Option<Value>,
        #[serde(default, deserialize_with = "supplied")]
        message: Option<String>,
    },
    AssertMemory {
        target: Value,
        #[serde(default)]
        address: u32,
        words: Vec<Value>,
        #[serde(default, deserialize_with = "supplied")]
        message: Option<String>,
    },
    Reset {},
}

fn indexed(mut error: Error, setup: bool, index: usize) -> Error {
    error.details[if setup { "setup_index" } else { "step_index" }] = index.into();
    error
}

fn parse(item: &Value, setup: bool, service: &Service) -> Result<Step> {
    // A setup RAM image can use the short form {"ram": target, ...}.
    let normalized;
    let item = if setup && item.get("ram").is_some() {
        let mut fields = item.as_object().expect("named field").clone();
        let target = fields.remove("ram").unwrap();
        if fields.insert("target".into(), target).is_some() {
            return Err(Error::invalid("Specify only the ram target."));
        }
        normalized = json!({"memory_write":fields});
        &normalized
    } else {
        item
    };
    if !item
        .as_object()
        .is_some_and(|obj| obj.len() == 1 && obj.values().all(Value::is_object))
    {
        return Err(Error::invalid(
            "Each step needs one operation with named arguments.",
        ));
    }
    let mut step = Step::deserialize(item).map_err(Error::invalid)?;
    match &mut step {
        Step::MemoryWrite { target, edit } => {
            component_target(target)?;
            if let Some(path) = &mut edit.hex_path {
                *path = service.resolve_path(path)?;
            }
        }
        Step::SetInput { value, unknown, .. }
            if !matches!((*value, *unknown), (Some(_), None) | (None, Some(true))) =>
        {
            return Err(Error::invalid("Specify value or unknown:true."));
        }
        Step::SetInput { target, .. } | Step::PluginAction { target, .. } => {
            if !component_target(target)?.1.is_empty() {
                return Err(Error::invalid(
                    "Inputs and plugin actions require root components.",
                ));
            }
        }
        _ if setup => {
            return Err(Error::invalid(
                "Setup accepts memory_write, set_input or plugin_action.",
            ));
        }
        Step::Tick { count: 0 }
        | Step::Batch { count: 0 }
        | Step::Run {
            ticks: 0,
            until: None,
        } => {
            return Err(Error::invalid(
                "Positive count required, except for run with until.",
            ));
        }
        _ => {}
    }
    Ok(step)
}

pub(super) fn seeded_project(doc: &Session) -> Arc<Project> {
    // A zero seed normally consults the host clock. Pin it in the test copy only.
    let mut project = doc.project.clone();
    let automatic =
        |c: &logisim_core::Component| c.kind == Kind::Random && c.sequential.random_seed == 0;
    if project
        .circuits
        .iter()
        .flat_map(|d| &d.circuit.components)
        .any(automatic)
    {
        for c in std::sync::Arc::make_mut(&mut project)
            .circuits
            .iter_mut()
            .flat_map(|d| &mut d.circuit.components)
        {
            if automatic(c) {
                c.sequential.random_seed = 1;
            }
        }
    }

    project
}

pub(super) struct Plan {
    spec: Spec,
    operations: Vec<(bool, usize, Step)>,
    total: usize,
}

impl Spec {
    pub(crate) fn execute(self, service: &Service, doc: &Session, session: &str) -> Result<Value> {
        let root = self
            .circuit
            .as_ref()
            .map(|v| doc.circuit_id(v))
            .transpose()?
            .unwrap_or(doc.project.main);
        let mode = self.mode.unwrap_or_default();
        let plan = self.prepare(service)?;
        let project = seeded_project(doc);
        let template = super::Template::prepare(&service.cache, doc, &project, root)?;
        let runtime = Runtime::open_template(template, mode, crate::memory::Category::Runtimes)?;
        plan.execute(runtime, session, &[])
    }

    pub(super) fn prepare(mut self, service: &Service) -> Result<Plan> {
        if self.steps.is_empty() || self.steps.len() + self.setup.len() > MAX_STEPS {
            return Err(Error::invalid(
                "Provide steps and at most 4096 operations including setup.",
            ));
        }
        if let Some(watch) = &self.watch {
            super::target::validate_watch(watch)?;
        }
        if let Some(spec) = &mut self.vcd {
            spec.prepare(service)?;
        }
        let mut planned = 0;
        let mut total = 0;
        let mut operations = Vec::new();
        for (setup, items) in [(true, &self.setup), (false, &self.steps)] {
            for (index, item) in items.iter().enumerate() {
                let step = parse(item, setup, service).map_err(|e| indexed(e, setup, index))?;
                match &step {
                    Step::Run { ticks: count, .. }
                    | Step::Tick { count }
                    | Step::Batch { count } => {
                        planned = u64::saturating_add(planned, *count);
                        if planned > MAX_TICKS {
                            return Err(indexed(
                                Error::invalid(
                                    "At most 1000000 requested ticks and event batches per test.",
                                ),
                                setup,
                                index,
                            ));
                        }
                    }
                    Step::Assert { .. } | Step::AssertMemory { .. } => total += 1,
                    _ => {}
                }
                operations.push((setup, index, step));
            }
        }

        Ok(Plan {
            spec: self,
            operations,
            total,
        })
    }
}

impl Plan {
    pub(super) fn output(&self) -> Option<&std::path::Path> {
        self.spec.vcd.as_ref().map(|v| v.output.as_path())
    }
    pub(super) fn execute(
        mut self,
        mut runtime: Runtime,
        session: &str,
        default_watch: &[Value],
    ) -> Result<Value> {
        runtime.require_ready()?;
        if self.spec.reset.unwrap_or(true) {
            runtime.reset_runtime()?;
            runtime.require_ready()?;
        }
        // Setup always propagates, including when the source checkpoint was paused.
        if !self.spec.setup.is_empty() && !runtime.sim.enabled() {
            runtime.sim.set_enabled(true);
        }
        let project = runtime.template.project.clone();
        let watch = self.spec.watch.as_deref().unwrap_or(default_watch);
        let scope = Scope::root(&project, &runtime.sim);
        let mut bench = Bench {
            project: &project,
            session,
            watch: resolve_watch(&project, &runtime.sim, &scope, watch)?,
            wave: None,
            trace: VecDeque::new(),
            runtime,
            ticks: 0,
        };
        let mut passed = 0;
        let mut failure = Value::Null;
        let mut executed = 0;
        for (setup, index, step) in self.operations {
            if !setup && index == 0 {
                bench
                    .runtime
                    .sim
                    .set_enabled(self.spec.auto_settle.unwrap_or(true));
                bench.wave = self
                    .spec
                    .vcd
                    .take()
                    .map(|spec| {
                        Wave::new(
                            spec,
                            &bench.runtime.lease.governor,
                            &project,
                            &bench.runtime.sim,
                            &scope,
                            watch,
                        )
                    })
                    .transpose()?;
                bench.trace.clear();
                bench.record();
            }
            let assertion = matches!(step, Step::Assert { .. } | Step::AssertMemory { .. });
            let result = bench.execute(step).map_err(|e| indexed(e, setup, index))?;
            if setup {
                continue;
            }
            executed += 1;
            if let Some(mut mismatch) = result {
                mismatch["step_index"] = index.into();
                mismatch["tick"] = bench.ticks.into();
                mismatch["assertion"] = self.spec.steps[index].clone();
                mismatch["recent_trace"] = bench.recent();
                failure = mismatch;
                break;
            }
            if assertion {
                passed += 1;
            }
        }
        let final_values: Vec<_> = bench
            .watch
            .iter()
            .map(|p| p.project(&bench.runtime.sim))
            .collect();
        let wave = bench.wave.map(Wave::finish).transpose()?;
        Ok(
            json!({"passed":failure.is_null(),"assertions_passed":passed,"assertions_total":self.total,
            "ticks":bench.ticks,"steps":executed,"failure":failure,"root":bench.runtime.root_info(&project),
            "watch":{"signals":final_values},"vcd":wave}),
        )
    }
}

struct Bench<'p> {
    project: &'p Project,
    session: &'p str,
    runtime: Runtime,
    watch: Vec<Port<'p>>,
    trace: VecDeque<(u64, Vec<Signal>)>,
    wave: Option<Wave<'p>>,
    ticks: u64,
}

fn record(
    trace: &mut VecDeque<(u64, Vec<Signal>)>,
    watch: &[Port<'_>],
    sim: &ProjectSimulator,
    tick: u64,
) {
    if watch.is_empty() {
        return;
    }
    let mut row = if trace.len() == WINDOW {
        trace.pop_front().unwrap().1
    } else {
        Vec::with_capacity(watch.len())
    };
    row.clear();
    row.extend(watch.iter().map(|p| p.read(sim)));
    trace.push_back((tick, row));
}

impl Bench<'_> {
    fn recent(&self) -> Value {
        self.trace.iter().map(|(tick,row)|json!({"tick":tick,"values":row.iter().map(|v|v.binary()).collect::<Vec<_>>() })).collect()
    }

    fn record(&mut self) {
        record(&mut self.trace, &self.watch, &self.runtime.sim, self.ticks);
    }

    fn advance(&mut self, ticks: u64, until: Option<Value>) -> Result<()> {
        let mut budget = MAX_PREDICATES;
        let scope = Scope::root(self.project, &self.runtime.sim);
        let condition = until
            .as_ref()
            .map(|v| Condition::compile(self.project, &self.runtime.sim, &scope, v, 1, &mut budget))
            .transpose()?;
        let (advanced, _) = self.runtime.run_ticks(ticks, condition, |sim, offset| {
            let tick = self.ticks + offset;
            record(&mut self.trace, &self.watch, sim, tick);
            if let Some(wave) = &mut self.wave {
                wave.capture(sim, tick)?;
            }
            Ok(())
        })?;
        self.ticks += advanced;
        self.runtime.require_ready()
    }

    fn execute(&mut self, step: Step) -> Result<Option<Value>> {
        let rt = &mut self.runtime;
        let scope = Scope::root(self.project, &rt.sim);
        let root_id = |target: &Value| {
            let (identity, path) = component_target(target)?;
            if !path.is_empty() {
                return Err(Error::invalid(
                    "Inputs and plugin actions require root components.",
                ));
            }
            Ok(scope.component(&identity)?.id)
        };
        match step {
            Step::SetInput {
                target,
                value,
                unknown,
            } => {
                let input = match (value, unknown) {
                    (Some(n), None) => Input::Known(n),
                    (None, Some(true)) => Input::Unknown,
                    _ => return Err(Error::invalid("Specify value or unknown:true.")),
                };
                rt.set_input(self.project, root_id(&target)?, input)?;
            }
            Step::PluginAction {
                target,
                action,
                argument,
            } => {
                rt.plugin_action(
                    self.project,
                    self.session,
                    Reference::Id(root_id(&target)?),
                    action,
                    argument,
                )?;
            }
            Step::MemoryWrite { target, edit } => {
                let (target, path) = component_target(&target)?;
                rt.memory_write(
                    self.project,
                    MemoryWrite {
                        session: self.session.into(),
                        target,
                        path,
                        edit,
                    },
                )?;
            }
            Step::Batch { count } => {
                for _ in 0..count {
                    let advanced = rt.sim.step();
                    rt.check_execution();
                    rt.require_ready()?;
                    if !advanced {
                        break;
                    }
                }
            }
            Step::Settle {} => {
                rt.settle_pending();
            }
            Step::Reset {} => rt.reset_runtime()?,
            Step::Tick { count } => {
                self.advance(count, None)?;
                return Ok(None);
            }
            Step::Run { ticks, until } => {
                self.advance(ticks, until)?;
                return Ok(None);
            }
            Step::Assert {
                target,
                op,
                value: expected,
                message,
            } => {
                let actual = Port::resolve(self.project, &rt.sim, &scope, &target)?.read(&rt.sim);
                if matches!(op.as_str(), "changed" | "rising" | "falling") {
                    return Err(Error::invalid("Use temporal predicates with run.until."));
                }
                let mut test = Test::compile(&op, expected.as_ref(), actual)?;
                return Ok((!test.sample(actual)).then(||json!({"target":target,"expected":expected.unwrap_or(Value::String(op)),
                    "actual":value(actual),"message":message.unwrap_or_else(||"Signal assertion failed.".into())})));
            }
            Step::AssertMemory {
                target,
                address,
                words,
                message,
            } => {
                let (identity, path) = component_target(&target)?;
                let memory = Scope::resolve(self.project, &rt.sim, &path)?;
                let c = memory.component(&identity)?;
                let contents = rt.contents(&memory, c)?;
                let end = range_end(c, address, words.len().try_into().map_err(Error::invalid)?)?;
                let expected = words
                    .iter()
                    .map(|v| word(v, c.bits))
                    .collect::<Result<Vec<_>>>()?;
                let actual: Vec<_> = (address..end).map(|i| contents.get(i)).collect();
                return Ok((actual!=expected).then(||json!({"target":target,"address":address,"expected":expected,
                    "actual":actual,"message":message.unwrap_or_else(||"Memory assertion failed.".into())})));
            }
        }
        rt.require_ready()?;
        if let Some(wave) = &mut self.wave {
            wave.capture(&rt.sim, self.ticks)?;
        }
        self.record();
        Ok(None)
    }
}
