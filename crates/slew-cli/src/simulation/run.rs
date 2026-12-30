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
    #[serde(default, deserialize_with = "supplied")]
    pub(super) capture: Option<super::capture::Config>,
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
    require_match: Option<bool>,
    #[serde(default, deserialize_with = "supplied")]
    stop_on_breakpoint: Option<bool>,
    #[serde(default, deserialize_with = "supplied")]
    sample_every: Option<u64>,
    #[serde(default, deserialize_with = "supplied")]
    trace_window: Option<usize>,
    #[serde(default)]
    include_state: bool,
    #[serde(flatten)]
    options: super::observe::Options,
    #[serde(default, deserialize_with = "supplied")]
    state_scope: Option<StateScope>,
    #[serde(default, deserialize_with = "supplied")]
    pub(crate) vcd: Option<Vcd>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StateScope {
    Root,
    #[default]
    Selected,
}

#[derive(Default)]
pub(super) struct RunOutcome {
    pub advanced: u64,
    pub matched: bool,
    hits: Vec<slew_sim::BreakpointHit>,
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
        request.options.validate_command()?;
        if let Some(config) = &request.capture {
            config.validate()?;
        }
        if !request.include_state && request.state_scope.is_some() {
            return Err(Error::invalid("state_scope requires include_state:true."));
        }
        if request.until.is_none() && request.require_match.is_some() {
            return Err(Error::invalid("require_match requires until."));
        }
        if request.until.is_some() && request.ticks.is_none() {
            return Err(Error::invalid("until requires an explicit ticks limit."));
        }
        let require_match = request.require_match.unwrap_or(request.until.is_some());
        let ticks = request.ticks.unwrap_or(1);
        if ticks > MAX_TICKS || (ticks == 0 && request.until.is_none()) {
            return Err(Error::invalid(
                "Specify 1 to 1000000 ticks, or 0 with until.",
            ));
        }
        let scope = if request.path.is_empty() {
            Scope::root(project, &self.sim)
        } else {
            Scope::resolve(project, &self.sim, &request.path)?
        };
        if let Err(mut error) = self.require_settled() {
            self.attach_progress(&mut error.details);
            request.options.attach(
                self,
                project,
                &scope,
                Some(&request.session),
                &mut error.details,
            )?;
            return Err(error);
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
        let RunOutcome {
            advanced,
            matched,
            hits,
        } = self
            .run_ticks(
                ticks,
                condition.as_mut(),
                request.stop_on_breakpoint.unwrap_or(true),
                request
                    .capture
                    .map(|config| (config, request.path.as_slice())),
                |sim, advanced| {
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
                },
            )
            .map_err(|mut e| {
                self.attach_progress(&mut e.details);
                e.details["recent_trace"] = recent.project();
                if e.code != "memory_limit" && e.code != "no_clocks" {
                    self.attach_capture(&mut e.details);
                }
                e
            })?;
        self.account()?;

        let mut data = self.compact(
            project,
            &request.session,
            &scope,
            request.watch.as_ref().map(|_| watch.as_slice()),
        );
        self.attach_capture(&mut data);
        data["ticks_advanced"] = advanced.into();
        data["breakpoint_hits"] = super::breakpoint_hits(&hits);
        let fault = self.progress.fault.as_ref();
        data["stop_reason"] = if self.sim.limited() {
            "propagation_limit"
        } else if fault.is_some() {
            "fault"
        } else if !hits.is_empty() {
            "breakpoint"
        } else if matched {
            "condition_matched"
        } else {
            "tick_limit"
        }
        .into();
        if fault.is_none()
            && hits.is_empty()
            && let (Some(c), Some(spec)) = (&condition, &request.until)
        {
            data["deadline"] = c.deadline(spec, ticks, advanced, matched, require_match);
        }
        if request.trace_window.is_some() {
            data["recent_trace"] = recent.project();
            if trace.is_none() {
                data["trace"] = data["recent_trace"].clone();
            }
        }
        if matched {
            data["matched_condition"] = request.until.unwrap();
        }
        if let Some(trace) = trace {
            data["trace"] = trace.project();
        }
        if request.include_state
            || fault.is_some_and(|f| !matches!(f.reason, super::FaultReason::Plugin))
        {
            let selected = match request.state_scope.unwrap_or_default() {
                StateScope::Root => Scope::root(project, &self.sim),
                StateScope::Selected => scope.clone(),
            };
            data["state"] = self.full_state(project, &request.session, &selected);
        }
        self.attach_progress(&mut data);
        request
            .options
            .attach(self, project, &scope, Some(&request.session), &mut data)?;
        if let Some(fault) = fault {
            if self.sim.limited() {
                return Ok(data);
            }
            let code = match fault.reason {
                super::FaultReason::Plugin => "plugin_error",
                _ => "invalid_state",
            };
            let mut error = Error::new(code, &fault.message);
            if code == "plugin_error" {
                self.attach_recovery(&mut data);
            }
            error.details = data;
            return Err(error);
        }
        if let Some(wave) = wave {
            data["vcd"] = wave.finish()?;
        }
        if require_match && !matched && hits.is_empty() {
            let mut error = Error::new(
                "deadline_expired",
                "Required predicate did not match by the tick limit.",
            );
            error.details = data;
            return Err(error);
        }
        Ok(data)
    }

    /// Shared settled-boundary loop. The observer receives relative tick numbers.
    pub(super) fn run_ticks(
        &mut self,
        ticks: u64,
        mut condition: Option<&mut Condition<'_>>,
        stop_on_breakpoint: bool,
        capture: Option<(super::capture::Config, &[Value])>,
        sample: impl FnMut(&ProjectSimulator, u64) -> Result<()>,
    ) -> Result<RunOutcome> {
        self.require_settled()?;

        let mut matches =
            |sim: &ProjectSimulator| condition.as_mut().is_some_and(|c| c.sample(sim));
        let matched = matches(&self.sim);
        // Opening a simulation settles the initial levels. Keep those events
        // visible to read-only state/render until the first execution request.
        let pending_hit = stop_on_breakpoint
            && self.template.has_breakpoints
            && self.sim.breakpoint_hits().next().is_some();
        let advancing = !matched && !pending_hit && ticks > 0;
        if advancing && !self.sim.has_clock_source() {
            return Err(Error::new(
                "no_clocks",
                "No clock source in the active hierarchy.",
            ));
        }
        if let Some((config, path)) = capture {
            self.configure_capture(Some(config), Some(path))?;
        }
        let initial = self.take_hits();
        if pending_hit {
            return Ok(RunOutcome {
                matched,
                hits: initial,
                advanced: 0,
            });
        }
        if advancing {
            self.changed();
        }
        if self.has_edge_summary() {
            self.run_loop::<true>(ticks, matched, stop_on_breakpoint, matches, sample)
        } else {
            self.run_loop::<false>(ticks, matched, stop_on_breakpoint, matches, sample)
        }
    }

    fn run_loop<const EDGES: bool>(
        &mut self,
        ticks: u64,
        mut matched: bool,
        stop_on_breakpoint: bool,
        mut matches: impl FnMut(&ProjectSimulator) -> bool,
        mut sample: impl FnMut(&ProjectSimulator, u64) -> Result<()>,
    ) -> Result<RunOutcome> {
        let mut advanced = 0;
        let mut hits = Vec::new();
        let mut outcome = Ok(());
        let mut reserved = self.capture.as_ref().map_or(0, |r| r.estimated_bytes());
        while !matched && advanced < ticks {
            outcome = self.advance_tick();
            advanced += 1;
            // Record the faulting boundary too. Charge growth immediately,
            // independently of the periodic RAM and plugin accounting below.
            let bytes = self.record_boundary::<EDGES>(Some(advanced));
            if bytes > reserved {
                self.lease.resize(self.lease.bytes() + (bytes - reserved))?;
                reserved = bytes;
            }
            if outcome.is_err() || self.sim.limited() || self.sim.runtime_plugin_failure().is_some()
            {
                break;
            }
            if advanced.is_multiple_of(256) {
                self.reserve_growth()?;
            }
            let current = self.take_hits();
            sample(&self.sim, advanced)?;
            matched = matches(&self.sim);
            if stop_on_breakpoint && !current.is_empty() {
                hits = current;
                break;
            }
        }
        self.finish_propagation(outcome);
        self.reserve_growth()?;
        Ok(RunOutcome {
            advanced,
            matched,
            hits,
        })
    }
}
