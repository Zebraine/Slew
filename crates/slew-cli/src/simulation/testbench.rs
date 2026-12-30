//! Declarative tests own a fresh runtime and share immutable projects, circuit plans and Wasm modules.
use super::{
    Port, Runtime, Scope,
    condition::{Condition, MAX_PREDICATES, Test},
    control::Input,
    memory::{MemoryEdit, range_end},
    resolve_watch,
    run::{MAX_TICKS, Trace},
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
use serde::Deserialize;
use serde_json::{Value, json};
use slew_core::{Kind, Project};
use std::sync::Arc;

pub(crate) const MAX_STEPS: usize = 4096;
const WINDOW: usize = 16;

fn one() -> u64 {
    1
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(default, deserialize_with = "supplied")]
    pub(super) capture: Option<super::capture::Config>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) report: Option<bool>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) observe: Option<super::observe::Observation>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) explain_on_failure: Option<super::explain::OnFailure>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) circuit: Option<Value>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) reset: Option<bool>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) auto_settle: Option<bool>,
    #[serde(default)]
    setup: Vec<Value>,
    steps: Vec<Value>,
    #[serde(default, deserialize_with = "supplied")]
    pub(super) trace_window: Option<usize>,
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
    TriggerResetPulse {
        target: Value,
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
        #[serde(default, deserialize_with = "supplied")]
        require_match: Option<bool>,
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
        Step::TriggerResetPulse { target } => {
            component_target(target)?;
        }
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
                "Setup accepts memory_write, set_input, trigger_reset_pulse or plugin_action.",
            ));
        }
        Step::Run {
            until: None,
            require_match: Some(_),
            ..
        } => return Err(Error::invalid("require_match requires until.")),
        Step::Tick { count: 0 }
        | Step::Batch { count: 0 }
        | Step::Run {
            ticks: 0,
            until: None,
            ..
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
        |c: &slew_core::Component| c.kind == Kind::Random && c.sequential.random_seed == 0;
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
    options: super::observe::Options,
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
        let plan = self.prepare(service)?;
        let project = seeded_project(doc);
        let template = super::Template::prepare(&service.cache, doc, &project, root)?;
        let runtime = Runtime::open_template(template, crate::memory::Category::Runtimes)?;
        plan.execute(runtime, session, &[])
    }

    pub(super) fn prepare(mut self, service: &Service) -> Result<Plan> {
        let options = super::observe::Options {
            report: self.report.unwrap_or_default(),
            observe: self.observe.take(),
        };
        options.validate_command()?;
        if let Some(capture) = &self.capture {
            capture.validate()?;
        }
        if let Some(request) = &self.explain_on_failure {
            request.validate()?;
        }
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
                                    "At most 1000000 requested ticks and propagation batches per test.",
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
            options,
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
        let ready: Result<()> = (|| {
            runtime.require_ready()?;
            if self.spec.reset.unwrap_or(true) {
                runtime.reset_runtime()?;
                runtime.require_ready()?;
            }
            Ok(())
        })();
        let project = runtime.template.project.clone();
        let scope = Scope::root(&project, &runtime.sim);
        let capture = runtime.configure_capture(self.spec.capture.take(), None);
        if let Err(mut e) = ready {
            if let Err(reason) = capture {
                e.details["capture_error"] = json!(reason);
            }
            runtime.attach_capture(&mut e.details);
            self.options
                .attach(&runtime, &project, &scope, None, &mut e.details)?;
            if let Some(request) = &self.spec.explain_on_failure {
                request.capture(
                    &runtime,
                    &runtime.template.project,
                    &mut e.details,
                    self.spec.watch.as_deref().unwrap_or(default_watch),
                );
            }
            return Err(e);
        }
        capture?;
        // Setup always propagates, including when the source checkpoint was paused.
        if !self.spec.setup.is_empty() && !runtime.sim.enabled() {
            runtime.sim.set_enabled(true);
        }
        let watch = self.spec.watch.as_deref().unwrap_or(default_watch);
        let mut bench = Bench {
            project: &project,
            session,
            watch: resolve_watch(&project, &runtime.sim, &scope, watch)?,
            wave: None,
            trace: Trace::new(self.spec.trace_window.unwrap_or(WINDOW), watch.len())?,
            index: None,
            deadlines: Vec::new(),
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
                bench.index = None;
                bench.record();
            }
            let assertion = matches!(step, Step::Assert { .. } | Step::AssertMemory { .. });
            bench.index = (!setup).then_some(index);
            let result = match bench.execute(step) {
                Ok(result) => {
                    // Tests and batch cases run to their own assertions and deadlines.
                    bench.runtime.take_hits();
                    result
                }
                Err(mut e) => {
                    self.options
                        .attach(&bench.runtime, &project, &scope, None, &mut e.details)?;
                    bench.runtime.attach_capture(&mut e.details);
                    e.details["recent_trace"] = bench.trace.project();
                    e.details["relative_tick"] = bench.ticks.into();
                    e.details["tick"] = bench.runtime.sim.ticks().into();
                    if !setup {
                        e.details["step"] = self.spec.steps[index].clone();
                    }
                    if let Some(request) = &self.spec.explain_on_failure {
                        request.capture(&bench.runtime, &project, &mut e.details, watch);
                    }
                    return Err(indexed(e, setup, index));
                }
            };
            if setup {
                continue;
            }
            executed += 1;
            if let Some(mut mismatch) = result {
                mismatch["step_index"] = index.into();
                mismatch["tick"] = bench.ticks.into();
                mismatch["assertion"] = self.spec.steps[index].clone();
                mismatch["recent_trace"] = bench.trace.project();
                if let Some(request) = &self.spec.explain_on_failure {
                    request.capture(&bench.runtime, &project, &mut mismatch, watch);
                }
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
        let mut report = json!({"passed":failure.is_null(),"assertions_passed":passed,"assertions_total":self.total,
            "ticks":bench.ticks,"steps":executed,"failure":failure,"root":bench.runtime.root_info(&project),
            "watch":{"signals":final_values},"vcd":wave});
        if self.spec.trace_window.is_some() {
            report["trace"] = bench.trace.project();
        }
        if !bench.deadlines.is_empty() {
            report["deadlines"] = bench.deadlines.into();
        }
        self.options
            .attach(&bench.runtime, &project, &scope, None, &mut report)?;
        bench.runtime.attach_capture(&mut report);
        Ok(report)
    }
}

struct Bench<'p> {
    project: &'p Project,
    session: &'p str,
    runtime: Runtime,
    watch: Vec<Port<'p>>,
    trace: Trace,
    index: Option<usize>,
    deadlines: Vec<Value>,
    wave: Option<Wave<'p>>,
    ticks: u64,
}

impl Bench<'_> {
    fn record(&mut self) {
        self.trace
            .record(&self.watch, &self.runtime.sim, self.index, self.ticks);
    }

    fn advance(
        &mut self,
        ticks: u64,
        until: Option<Value>,
        require_match: bool,
    ) -> Result<Option<Value>> {
        let mut budget = MAX_PREDICATES;
        let scope = Scope::root(self.project, &self.runtime.sim);
        let mut condition = until
            .as_ref()
            .map(|v| Condition::compile(self.project, &self.runtime.sim, &scope, v, 1, &mut budget))
            .transpose()?;
        let start = self.runtime.sim.ticks();
        let outcome =
            self.runtime
                .run_ticks(ticks, condition.as_mut(), false, None, |sim, offset| {
                    let tick = self.ticks + offset;
                    self.trace.record(&self.watch, sim, self.index, tick);
                    if let Some(wave) = &mut self.wave {
                        wave.capture(sim, tick)?;
                    }
                    Ok(())
                });
        self.ticks += self.runtime.sim.ticks().saturating_sub(start);
        let super::run::RunOutcome {
            advanced, matched, ..
        } = outcome?;
        self.runtime.require_ready()?;
        if let (Some(condition), Some(spec)) = (condition, until) {
            let mut deadline = condition.deadline(&spec, ticks, advanced, matched, require_match);
            deadline["step_index"] = json!(self.index);
            deadline["tick"] = self.runtime.sim.ticks().into();
            deadline["relative_tick"] = self.ticks.into();
            if require_match && !matched {
                let failure = json!({"message":"Required predicate did not match by the tick limit.","deadline":deadline,
                    "expected":spec,"actual":false});
                self.deadlines.push(deadline);
                return Ok(Some(failure));
            }
            self.deadlines.push(deadline);
        }
        Ok(None)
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
        let manual_batch = matches!(step, Step::Batch { .. });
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
            Step::TriggerResetPulse { target } => {
                let (identity, path) = component_target(&target)?;
                let scope = Scope::resolve(self.project, &rt.sim, &path)?;
                rt.trigger_reset_pulse(&scope, &identity)?;
            }
            Step::PluginAction {
                target,
                action,
                argument,
            } => {
                rt.plugin_action(
                    self.project,
                    Reference::Id(root_id(&target)?),
                    action,
                    argument,
                )?;
            }
            Step::MemoryWrite { target, edit } => {
                let (target, path) = component_target(&target)?;
                let memory = Scope::resolve(self.project, &rt.sim, &path)?;
                rt.write_image(self.project, self.session, &memory, &target, edit)?;
            }
            Step::Batch { count } => {
                for _ in 0..count {
                    let advanced = rt.step_pending();
                    if advanced {
                        if rt.capture.is_some() {
                            rt.reserve_growth()?;
                        }
                        self.trace
                            .record(&self.watch, &rt.sim, self.index, self.ticks);
                    }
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
                return self.advance(count, None, false);
            }
            Step::Run {
                ticks,
                until,
                require_match,
            } => {
                let required = require_match.unwrap_or(until.is_some());
                return self.advance(ticks, until, required);
            }
            Step::Assert {
                target,
                op,
                value: expected,
                message,
            } => {
                let port = Port::resolve(self.project, &rt.sim, &scope, &target)?;
                let actual = port.read(&rt.sim);
                let describe = |mut e: Error| {
                    e.details["resolved_target"] = port.resolved();
                    e
                };
                if matches!(op.as_str(), "changed" | "rising" | "falling") {
                    return Err(describe(Error::invalid(
                        "Use temporal predicates with run.until.",
                    )));
                }
                let mut test = Test::compile(&op, expected.as_ref(), actual).map_err(describe)?;
                if test.sample(actual) {
                    return Ok(None);
                }
                let mut failure = json!({"target":target,"resolved_target":port.resolved(),
                    "expected":expected.clone().unwrap_or(Value::String(op)),"actual":value(actual),
                    "message":message.unwrap_or_else(||"Signal assertion failed.".into())});
                let operand = expected
                    .as_ref()
                    .map(|v| super::condition::operand(v, actual.width()))
                    .transpose()?;
                let bits: Vec<_> = (0..actual.width())
                    .filter(|&bit| {
                        if let Some(ref expected) = operand {
                            actual.bit(bit) != expected.bit(bit)
                        } else {
                            match test {
                                Test::Contains(value) => actual.bit(bit) != value,
                                Test::Known => matches!(
                                    actual.bit(bit),
                                    super::Bit::Unknown | super::Bit::Error
                                ),
                                _ => false,
                            }
                        }
                    })
                    .collect();
                failure["differing_mask"] =
                    bits.iter().fold(0u32, |mask, i| mask | (1u32 << i)).into();
                failure["differing_bits"] = json!(bits);
                return Ok(Some(failure));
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
                let resolved = json!({"component":memory.describe_component(c)});
                let describe = |mut e: Error| {
                    e.details["resolved_target"] = resolved.clone();
                    e.details["address"] = address.into();
                    e
                };
                let contents = rt.contents(&memory, c).map_err(describe)?;
                let end = range_end(c, address, words.len().try_into().map_err(Error::invalid)?)
                    .map_err(describe)?;
                let expected = words
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        word(v, c.bits).map_err(|e| {
                            let mut e = describe(e);
                            e.details["address"] = (address + i as u32).into();
                            e
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                let actual: Vec<_> = (address..end).map(|i| contents.get(i)).collect();
                return Ok(actual.iter().zip(&expected).position(|(a,b)|a!=b).map(|i|json!({"target":target,"resolved_target":resolved,"address":address+i as u32,"start_address":address,"expected":expected,
                    "actual":actual,"message":message.unwrap_or_else(||"Memory assertion failed.".into())})));
            }
        }
        if rt.capture.is_some() {
            rt.reserve_growth()?;
        }
        rt.require_ready()?;
        if let Some(wave) = &mut self.wave {
            wave.capture(&rt.sim, self.ticks)?;
        }
        if !manual_batch {
            self.record();
        }
        Ok(None)
    }
}
