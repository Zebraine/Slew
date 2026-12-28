//! Multi-tick execution. No JSON construction or signal formatting between boundaries.
use super::{
    Port, ProjectSimulator, Runtime, Scope, Signal,
    condition::{Condition, MAX_PREDICATES},
    resolve_watch,
    vcd::{Vcd, Wave},
};
use crate::{Error, Result, supplied};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_core::Project;
use std::collections::VecDeque;

pub(crate) const MAX_TICKS: u64 = 1_000_000;
const MAX_SAMPLES: u64 = 4096;
const MAX_TRACE_VALUES: u64 = 65_536;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub(crate) session: String,
    #[serde(default, deserialize_with = "supplied")]
    ticks: Option<u64>,
    #[serde(default)]
    path: Vec<Value>,
    #[serde(default, deserialize_with = "supplied")]
    watch: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "supplied")]
    until: Option<Value>,
    #[serde(default, deserialize_with = "supplied")]
    sample_every: Option<u64>,
    #[serde(default, deserialize_with = "supplied")]
    trace_window: Option<usize>,
    #[serde(default)]
    include_state: bool,
    #[serde(default, deserialize_with = "supplied")]
    observe: Option<super::observe::Observation>,
    #[serde(default)]
    state_scope: StateScope,
    #[serde(default, deserialize_with = "supplied")]
    pub(crate) vcd: Option<Vcd>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StateScope {
    #[default]
    Root,
    Selected,
}

struct Record {
    step_index: Option<usize>,
    tick: u64,
    relative_tick: u64,
    batch: u64,
    settled: bool,
    values: Vec<Signal>,
}

pub(super) struct Trace {
    limit: usize,
    samples: VecDeque<Record>,
}

impl Trace {
    pub fn new(limit: usize, ports: usize) -> Result<Self> {
        if limit > MAX_SAMPLES as usize || limit.saturating_mul(ports) > MAX_TRACE_VALUES as usize {
            return Err(Error::invalid(
                "Trace would exceed 4096 samples or 65536 values.",
            ));
        }
        Ok(Self {
            limit,
            samples: VecDeque::new(),
        })
    }

    pub fn record(
        &mut self,
        watch: &[Port<'_>],
        sim: &ProjectSimulator,
        step_index: Option<usize>,
        relative_tick: u64,
    ) {
        if self.limit == 0 || watch.is_empty() {
            return;
        }
        let mut values = if self.samples.len() == self.limit {
            self.samples.pop_front().unwrap().values
        } else {
            Vec::with_capacity(watch.len())
        };
        values.clear();
        values.extend(watch.iter().map(|p| p.read(sim)));
        self.samples.push_back(Record {
            step_index,
            tick: sim.ticks(),
            relative_tick,
            batch: sim.steps(),
            settled: sim.pending_count() == 0
                && !sim.limited()
                && sim.runtime_plugin_failure().is_none(),
            values,
        });
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    pub fn project(&self) -> Value {
        self.samples
            .iter()
            .map(|r| {
                json!({"step_index":r.step_index,"tick":r.tick,
            "relative_tick":r.relative_tick,"batch":r.batch,"settled":r.settled,
            "values":r.values.iter().map(|v|v.binary()).collect::<Vec<_>>()})
            })
            .collect()
    }
}

impl Runtime {
    pub(crate) fn run(&mut self, project: &Project, request: Run) -> Result<Value> {
        self.require_settled()?;
        let ticks = request.ticks.unwrap_or(if request.until.is_some() {
            MAX_TICKS
        } else {
            1
        });
        if ticks > MAX_TICKS || (ticks == 0 && request.until.is_none()) {
            return Err(Error::invalid(
                "Specify 1 to 1000000 ticks, or 0 with until.",
            ));
        }
        let scope = Scope::resolve(project, &self.sim, &request.path)?;
        if let Some(obs) = &request.observe {
            obs.validate()?;
        }
        let watch = resolve_watch(
            project,
            &self.sim,
            &scope,
            request.watch.as_deref().unwrap_or_default(),
        )?;
        let mut budget = MAX_PREDICATES;
        let mut condition = request
            .until
            .as_ref()
            .map(|spec| Condition::compile(project, &self.sim, &scope, spec, 1, &mut budget))
            .transpose()?;
        let mut trace = request
            .sample_every
            .map(|n| {
                if n == 0 || watch.is_empty() {
                    return Err(Error::invalid(
                        "sample_every requires a positive interval and a nonempty watch.",
                    ));
                }
                Trace::new((ticks / n) as usize, watch.len())
            })
            .transpose()?;
        let mut recent = Trace::new(request.trace_window.unwrap_or_default(), watch.len())?;
        let mut wave = request
            .vcd
            .map(|spec| {
                Wave::new(
                    spec,
                    &self.lease.governor,
                    project,
                    &self.sim,
                    &scope,
                    request.watch.as_deref().unwrap_or_default(),
                )
            })
            .transpose()?;
        if let Some(wave) = &wave
            && condition.is_none()
        {
            wave.check_capacity(ticks)?;
        }
        recent.record(&watch, &self.sim, None, 0);
        self.progress = Default::default();
        let (advanced, matched) = self
            .run_ticks(ticks, condition.as_mut(), |sim, advanced| {
                recent.record(&watch, sim, None, advanced);
                if let (Some(trace), Some(n)) = (&mut trace, request.sample_every)
                    && advanced.is_multiple_of(n)
                {
                    trace.record(&watch, sim, None, advanced);
                }
                if let Some(wave) = &mut wave {
                    wave.capture(sim, advanced)?;
                }
                Ok(())
            })
            .map_err(|mut e| {
                e.details["recent_trace"] = recent.project();
                e
            })?;
        self.account()?;

        if let Some(reason) = &self.failure
            && !self.sim.limited()
        {
            let mut error = Error::new("plugin_error", reason);
            error.details = json!({"ticks": self.sim.ticks(), "ticks_advanced":advanced,
                "state":self.state(project,&request.session),"recent_trace":recent.project()});
            self.attach_progress(&mut error.details);
            if let Some(obs) = &request.observe {
                obs.attach(self, project, &scope, &mut error.details);
            }
            return Err(error);
        }
        let mut data = self.compact(
            project,
            &request.session,
            &scope,
            request.watch.as_ref().map(|_| watch.as_slice()),
        );
        data["ticks_advanced"] = advanced.into();
        data["stop_reason"] = if self.sim.limited() {
            "propagation_limit"
        } else if matched {
            "condition_matched"
        } else {
            "tick_limit"
        }
        .into();
        if let (Some(c), Some(spec)) = (&condition, &request.until) {
            data["deadline"] = c.deadline(spec, ticks, advanced, matched, false);
        }
        if request.trace_window.is_some() {
            data["recent_trace"] = recent.project();
            if trace.is_none() {
                data["trace"] = data["recent_trace"].clone();
            }
        }
        data["matched_condition"] = if matched {
            request.until.unwrap()
        } else {
            Value::Null
        };
        if let Some(trace) = trace {
            data["trace"] = trace.project();
        }
        if request.include_state {
            data["state"] = match request.state_scope {
                StateScope::Root => self.state(project, &request.session),
                StateScope::Selected => {
                    let mut state = self.full_state(project, &request.session, &scope);
                    scope.describe(&mut state);
                    state
                }
            };
        }
        if let Some(obs) = request.observe {
            obs.attach(self, project, &scope, &mut data);
        }
        self.attach_progress(&mut data);
        if let Some(wave) = wave {
            data["vcd"] = wave.finish()?;
        }
        Ok(data)
    }

    /// Shared settled-boundary loop. The observer receives relative tick numbers.
    pub(super) fn run_ticks(
        &mut self,
        ticks: u64,
        mut condition: Option<&mut Condition<'_>>,
        mut sample: impl FnMut(&ProjectSimulator, u64) -> Result<()>,
    ) -> Result<(u64, bool)> {
        self.require_settled()?;
        if ticks > 0 && !self.sim.has_clock_source() {
            return Err(Error::new(
                "no_clocks",
                "No clock source in the active hierarchy.",
            ));
        }

        let mut advanced = 0;
        let mut matches =
            |sim: &ProjectSimulator| condition.as_mut().is_some_and(|c| c.sample(sim));
        let mut matched = matches(&self.sim);
        let mut outcome = Ok(());
        while !matched && advanced < ticks {
            outcome = self.advance_tick();
            advanced += 1;
            if outcome.is_err() || self.sim.limited() || self.sim.runtime_plugin_failure().is_some()
            {
                break;
            }
            if advanced.is_multiple_of(256) {
                self.reserve_growth()?;
            }
            sample(&self.sim, advanced)?;
            matched = matches(&self.sim);
        }
        self.finish_propagation(outcome);
        self.reserve_growth()?;
        Ok((advanced, matched))
    }
}
