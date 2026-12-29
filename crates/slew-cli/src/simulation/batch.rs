//! Validate and pin immutable inputs on the session owner. Only the case
//! workers create private simulators, plugin stores and waveform buffers.
use super::{Runtime, Saved, Template, testbench};
use crate::{Error, Result, Service, memory::Category, project::Session, supplied};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

pub(crate) const MAX_CASES: usize = 256;
pub(crate) const MAX_JOBS: usize = 64;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    #[serde(default, deserialize_with = "supplied")]
    pub(super) capture: Option<super::capture::Config>,
    #[serde(flatten)]
    options: super::observe::Options,
    #[serde(default, deserialize_with = "supplied")]
    explain_on_failure: Option<super::explain::OnFailure>,
    pub(crate) session: String,
    #[serde(default, deserialize_with = "supplied")]
    circuit: Option<Value>,
    #[serde(default, deserialize_with = "supplied")]
    checkpoint: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    reset: Option<bool>,
    #[serde(default, deserialize_with = "supplied")]
    auto_settle: Option<bool>,
    #[serde(default)]
    watch: Vec<Value>,
    #[serde(default, deserialize_with = "supplied")]
    jobs: Option<usize>,
    #[serde(default)]
    fail_fast: bool,
    #[serde(default, deserialize_with = "supplied")]
    trace_window: Option<usize>,
    #[serde(default)]
    results: Results,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    #[serde(default, deserialize_with = "supplied")]
    name: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    checkpoint: Option<String>,
    #[serde(flatten)]
    spec: testbench::Spec,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Results {
    #[default]
    All,
    Failures,
}

enum Seed {
    Fresh(Arc<Template>),
    Saved(Saved),
}

struct Prepared {
    name: Option<String>,
    seed: Seed,
    plan: testbench::Plan,
}

impl Prepared {
    fn run(self, session: &str, watch: &[Value]) -> Result<Value> {
        let runtime = match self.seed {
            Seed::Fresh(template) => Runtime::open_template(template, Category::Batch)?,
            Seed::Saved(saved) => saved.fork(Category::Batch)?,
        };
        self.plan.execute(runtime, session, watch)
    }
}

fn check_selection(checkpoint: bool, selected: bool) -> Result<()> {
    if checkpoint && selected {
        return Err(Error::invalid("A checkpoint pins its circuit."));
    }
    Ok(())
}

impl Batch {
    pub(crate) fn execute(self, service: &Service, doc: &Session) -> Result<Value> {
        let total = self.cases.len();
        if !(1..=MAX_CASES).contains(&total)
            || self.jobs.is_some_and(|n| !(1..=MAX_JOBS).contains(&n))
        {
            return Err(Error::invalid("Provide 1 to 256 cases and 1 to 64 jobs."));
        }
        self.options.validate_command()?;
        if let Some(capture) = &self.capture {
            capture.validate()?;
        }
        super::target::validate_watch(&self.watch)?;
        let jobs = self
            .jobs
            .unwrap_or_else(|| {
                thread::available_parallelism()
                    .map_or(1, |n| n.get())
                    .min(MAX_JOBS)
            })
            .min(total);
        check_selection(self.checkpoint.is_some(), self.circuit.is_some())?;
        let saved = self
            .checkpoint
            .as_deref()
            .map(|id| doc.saved(id))
            .transpose()?;
        let default_root = self
            .circuit
            .as_ref()
            .map(|c| doc.circuit_id(c))
            .transpose()?
            .unwrap_or(doc.project.main);
        let mut templates = HashMap::new();
        let mut project = None;
        let mut outputs = HashSet::new();
        let mut prepared = Vec::with_capacity(total);
        let mut prepare = |case: Case| -> Result<Prepared> {
            let Case {
                name,
                checkpoint,
                mut spec,
            } = case;
            if name.as_ref().is_some_and(|s| s.chars().count() > 128) {
                return Err(Error::invalid("Case name exceeds 128 characters."));
            }
            let snapshot = checkpoint
                .as_deref()
                .map(|id| doc.saved(id))
                .transpose()?
                .or_else(|| saved.clone());
            check_selection(snapshot.is_some(), spec.circuit.is_some())?;
            spec.capture = spec.capture.or_else(|| self.capture.clone());
            spec.report.get_or_insert(self.options.report);
            spec.observe = spec.observe.or_else(|| self.options.observe.clone());
            spec.trace_window = spec.trace_window.or(self.trace_window);
            spec.explain_on_failure = spec
                .explain_on_failure
                .or_else(|| self.explain_on_failure.clone());
            spec.reset = spec.reset.or(self.reset).or(Some(snapshot.is_none()));
            spec.auto_settle = spec.auto_settle.or(self.auto_settle);
            let seed = if let Some(snapshot) = snapshot {
                Seed::Saved(snapshot)
            } else {
                let root = spec
                    .circuit
                    .as_ref()
                    .map(|c| doc.circuit_id(c))
                    .transpose()?
                    .unwrap_or(default_root);
                let template = match templates.entry(root) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let project = project.get_or_insert_with(|| testbench::seeded_project(doc));
                        let template = Template::prepare(&service.cache, doc, project, root)?;
                        entry.insert(template)
                    }
                };
                Seed::Fresh(template.clone())
            };
            let plan = spec.prepare(service)?;
            if let Some(path) = plan.output()
                && !outputs.insert(path.to_owned())
            {
                return Err(Error::invalid("Cases must use distinct VCD destinations."));
            }
            Ok(Prepared { name, seed, plan })
        };
        for (index, case) in self.cases.into_iter().enumerate() {
            prepared.push(prepare(case).map_err(|mut e| {
                e.details["case_index"] = index.into();
                e
            })?);
        }
        let cases = execute(prepared, &self.session, &self.watch, jobs, self.fail_fast);
        let count = |status: &str| cases.iter().filter(|v| v["status"] == status).count();
        let passed = count("passed");
        let mut summary = json!({"session_id":self.session,"jobs":jobs,"total":total,
            "passed":passed==total,"passed_count":passed,"failed_count":count("failed"),
            "error_count":count("error"),"skipped_count":count("skipped")});
        summary["cases"] = match self.results {
            Results::All => Value::Array(cases),
            Results::Failures => cases
                .into_iter()
                .filter(|c| c["status"] == "failed" || c["status"] == "error")
                .collect(),
        };
        Ok(summary)
    }
}

fn execute(
    cases: Vec<Prepared>,
    session: &str,
    watch: &[Value],
    jobs: usize,
    fail_fast: bool,
) -> Vec<Value> {
    let results = Mutex::new(vec![None; cases.len()]);
    let queue = Mutex::new(cases.into_iter().enumerate());
    let stop = AtomicBool::new(false);
    let worker = || loop {
        let Some((index, mut case)) = queue.lock().unwrap().next() else {
            break;
        };
        let name = case.name.take();
        let mut result = if stop.load(Ordering::Acquire) {
            json!({"status":"skipped","passed":false})
        } else {
            let outcome =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| case.run(session, watch)))
                    .unwrap_or_else(|_| Err(Error::new("worker_stopped", "Batch case panicked.")));
            let data = match outcome {
                Ok(mut data) => {
                    data["status"] = if data["passed"] == true {
                        "passed"
                    } else {
                        "failed"
                    }
                    .into();
                    data
                }
                Err(error) => json!({"status":"error","passed":false,"error":error}),
            };
            if fail_fast && data["passed"] != true {
                stop.store(true, Ordering::Release);
            }
            data
        };
        result["index"] = index.into();
        if let Some(name) = name {
            result["name"] = name.into();
        }
        results.lock().unwrap()[index] = Some(result);
    };
    if jobs == 1 {
        worker();
    } else {
        thread::scope(|scope| {
            for _ in 0..jobs {
                scope.spawn(worker);
            }
        });
    }
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|v| v.expect("case result"))
        .collect()
}
