//! Multi-tick execution. No JSON construction or signal formatting between boundaries.
use super::{
    ProjectSimulator, Runtime, Scope, Signal,
    condition::{Condition, MAX_PREDICATES},
    resolve_watch,
    vcd::{Vcd, Wave},
};
use crate::{Error, Result, supplied};
use logisim_core::Project;
use serde::Deserialize;
use serde_json::{Value, json};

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
    #[serde(default)]
    include_state: bool,
    #[serde(default, deserialize_with = "supplied")]
    pub(crate) vcd: Option<Vcd>,
}

struct Trace {
    interval: u64,
    samples: Vec<Signal>,
}

impl Trace {
    fn new(interval: u64, ticks: u64, ports: usize) -> Result<Self> {
        if interval == 0 || ports == 0 {
            return Err(Error::invalid(
                "sample_every requires a positive interval and a nonempty watch.",
            ));
        }
        let count = ticks / interval;
        if count > MAX_SAMPLES || count * ports as u64 > MAX_TRACE_VALUES {
            return Err(Error::invalid(
                "Trace would exceed 4096 samples or 65536 values. Increase sample_every.",
            ));
        }
        Ok(Self {
            interval,
            samples: Vec::with_capacity(count as usize * ports),
        })
    }

    fn project(self, start: u64, ports: usize) -> Value {
        self.samples
            .chunks_exact(ports)
            .enumerate()
            .map(|(i, row)| {
                let values: Vec<_> = row.iter().map(|v| v.binary()).collect();
                json!({"tick":start.saturating_add((i as u64+1)*self.interval),"values":values})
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
        let watch = resolve_watch(
            project,
            &self.sim,
            &scope,
            request.watch.as_deref().unwrap_or_default(),
        )?;
        let mut budget = MAX_PREDICATES;
        let condition = request
            .until
            .as_ref()
            .map(|spec| Condition::compile(project, &self.sim, &scope, spec, 1, &mut budget))
            .transpose()?;
        let mut trace = request
            .sample_every
            .map(|n| Trace::new(n, ticks, watch.len()))
            .transpose()?;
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
        let start = self.sim.ticks();
        // Keep the settled boundary for rollback if RAM or the VCD buffer
        // outgrows the process budget midway through a live run.
        let before = self.checkpoint()?;
        let result = self.run_ticks(ticks, condition, |sim, advanced| {
            if let Some(trace) = &mut trace
                && advanced.is_multiple_of(trace.interval)
            {
                trace
                    .samples
                    .extend(watch.iter().map(|port| port.read(sim)));
            }
            if let Some(wave) = &mut wave {
                wave.capture(sim, advanced)?;
            }
            Ok(())
        });
        let (advanced, matched) = match result {
            Err(e) if e.code == "memory_limit" => {
                drop(wave);
                self.restore(&before)?;
                return Err(e);
            }
            other => other?,
        };
        self.account()?;

        if let Some(reason) = &self.failure
            && !self.sim.limited()
        {
            let mut error = Error::new("plugin_error", reason);
            error.details = json!({"ticks": self.sim.ticks(), "ticks_advanced":advanced,
                "state":self.state(project,&request.session)});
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
        data["matched_condition"] = if matched {
            request.until.unwrap()
        } else {
            Value::Null
        };
        if let Some(trace) = trace {
            data["trace"] = trace.project(start, watch.len());
        }
        if request.include_state {
            data["state"] = self.state(project, &request.session);
        }
        if let Some(wave) = wave {
            data["vcd"] = wave.finish()?;
        }
        Ok(data)
    }

    /// Shared settled-boundary loop. The observer receives relative tick numbers.
    pub(super) fn run_ticks(
        &mut self,
        ticks: u64,
        mut condition: Option<Condition<'_>>,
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
