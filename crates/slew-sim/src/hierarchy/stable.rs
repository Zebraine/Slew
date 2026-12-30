use super::*;
use crate::stable::{Error, Failure, Report};

impl ProjectSimulator {
    /// Validate the complete hierarchy before any pending drive or state changes.
    pub fn prepare(&mut self) -> Result<Report, Error> {
        if let Some(error) = &self.error {
            return Err(Error {
                path: vec![],
                reason: Failure::InvalidProject(error.clone()),
            });
        }
        let template = self.current_template();
        let schedule = template.schedule()?;
        let mut report = Report::default();
        for active in &schedule.active {
            let path = &active.path;
            let instance = self.states.get_mut(path).unwrap();
            let program = schedule.programs.get(&instance.definition);
            report.include(
                instance
                    .sim
                    .prepare_stable_program(program)
                    .map_err(|reason| Error {
                        path: path.clone(),
                        reason,
                    })?,
            );
        }
        report.inlined_instances = schedule.inlined.len();
        report.instances += report.inlined_instances;
        if self.limited
            || schedule
                .active
                .iter()
                .any(|a| self.states[&a.path].sim.limited())
        {
            return Err(Error {
                path: vec![],
                reason: Failure::PropagationLimit,
            });
        }
        Ok(report)
    }

    pub(crate) fn prepare_analysis(&mut self) -> Result<(), Error> {
        self.prepare()?;
        self.current_template()
            .schedule()?
            .require_combinational_topology()
    }

    /// Settle a stimulus completely, using simultaneous whole-design state samples.
    pub fn settle(&mut self) -> Result<Report, Error> {
        let (report, result) = self.settle_report();
        result.map(|()| report)
    }

    /// Preserve measurements from completed work even when settling fails.
    pub fn settle_report(&mut self) -> (Report, Result<(), Error>) {
        self.propagate_batches(true)
    }

    /// Execute one cooperative stable-state batch, without advancing clocks.
    /// `pending_count` includes unfinished state closure even with no queued drives.
    /// Repeated calls retain the convergence budget.
    pub fn step_batch(&mut self) -> Result<Report, Error> {
        let (report, result) = self.step_batch_report();
        result.map(|()| report)
    }

    /// Like step_batch, retaining measurements on a fault.
    pub fn step_batch_report(&mut self) -> (Report, Result<(), Error>) {
        self.propagate_batches(false)
    }

    fn propagate_batches(&mut self, settle: bool) -> (Report, Result<(), Error>) {
        let mut report = Report::default();
        let result = self
            .prepare()
            .and_then(|initial| {
                report = initial;
                loop {
                    self.run_batch(&mut report)?;
                    if !settle || !self.stable_active {
                        return Ok(());
                    }
                }
            })
            .inspect_err(|error| {
                if matches!(error.reason, Failure::Plugin { .. }) {
                    self.enabled = false;
                }
            });
        (report, result)
    }

    fn run_batch(&mut self, report: &mut Report) -> Result<(), Error> {
        let starting = !self.stable_active;
        if starting {
            self.progress.restart();
            self.stable_active = true;
        }
        let template = self.template.as_ref().unwrap().clone();
        let schedule = template.schedule()?;
        self.views.clear_cache();
        self.views.active = !schedule.inlined.is_empty();
        if schedule.cyclic && starting && self.states.values().any(|s| s.sim.needs_feedback_seed())
        {
            self.seed_bridge_feedback(schedule);
        }
        self.links.begin_pass(&template);
        for visit in &schedule.visits {
            let active = &schedule.active[visit.owner];
            let path = &active.path;
            let sim = &mut self.states.get_mut(path).unwrap().sim;
            if !visit.first && sim.pending_count() == 0 {
                continue;
            }
            report.evaluated_instructions += sim.stable_combinational_pass();
            sim.read_boundaries(path, report)?;
            if !active.outgoing.is_empty() && sim.pending_count() != 0 {
                // Publish newly scheduled RAM/plugin drives and their expression
                // consumers in this visit. Longer local chains retain the usual
                // cooperative pass budget and must settle before sampling.
                report.evaluated_instructions += sim.update_stable_expressions();
                sim.read_boundaries(path, report)?;
            }
            self.propagate(active);
        }
        self.links.finish_pass();
        report.combinational_passes += 1;
        if self.pending_drives() == 0 {
            // Stage every plugin first. A Wasm failure must not partially commit
            // this whole-design state sample, including built-in registers.
            let mut error = None;
            for active in &schedule.active {
                let path = &active.path;
                let instance = self.states.get_mut(path).unwrap();
                if instance.sim.plugin_states.is_empty() {
                    continue;
                }
                match instance.sim.stage_stable_plugins() {
                    Ok(sampled) => {
                        report.sampled_plugins += sampled;
                        report.sampled_components += sampled;
                    }
                    Err(reason) => {
                        error = Some(Error {
                            path: path.clone(),
                            reason,
                        });
                        break;
                    }
                }
            }
            if let Some(error) = error {
                for active in &schedule.active {
                    self.states
                        .get_mut(&active.path)
                        .unwrap()
                        .sim
                        .discard_stable_plugin_samples();
                }
                return Err(error);
            }
            // None of these calls commits outputs. Tree traversal order cannot
            // make a later register observe an earlier register's next state.
            let mut needs_pass = false;
            for active in &schedule.active {
                let path = &active.path;
                let instance = self.states.get_mut(path).unwrap();
                let (sampled, state) = instance.sim.stable_sample_state();
                report.sampled_components += sampled;
                self.state_mutated |= state.mutated;
                needs_pass |= state.needs_pass;
                if !instance.sim.plugin_states.is_empty() {
                    let plugins = instance.sim.commit_stable_plugins();
                    self.state_mutated |= plugins.active;
                    self.plugin_history_mutated |= plugins.history_mutated;
                    needs_pass |= plugins.needs_pass;
                }
            }
            report.state_samples += 1;
            if self.pending_drives() == 0 && !needs_pass {
                for &owner in &schedule.observers {
                    let path = &schedule.active[owner].path;
                    self.state_mutated |= self
                        .states
                        .get_mut(path)
                        .unwrap()
                        .sim
                        .observe_breakpoints(path);
                }
                self.progress.record_batch(false);
                self.stable_active = false;
                return Ok(());
            }
        }
        if !self.progress.record_batch(true) {
            return Ok(());
        }
        self.limited = true;
        self.enabled = false;
        for instance in self.states.values_mut() {
            instance.sim.stable_limit();
        }
        Err(Error {
            path: vec![],
            reason: Failure::PropagationLimit,
        })
    }

    // In a cyclic schedule every instance is active and every interface
    // remains a bridge. Never seed an interface pin independently of its parent.
    fn seed_bridge_feedback(&mut self, schedule: &schedule::Schedule) {
        let mut paths = crate::stable::UnaryPaths::default();
        let owners: BTreeMap<_, _> = schedule
            .active
            .iter()
            .enumerate()
            .map(|(i, a)| (&a.path, i))
            .collect();
        for (i, a) in schedule.active.iter().enumerate() {
            paths.add_instance(i, &self.states[&a.path].sim);
        }
        for bridge in self.bridges.iter() {
            let (src, port, dst, target) = bridge.endpoints();
            paths.connect(
                (owners[dst], target),
                &self.states[src].sim,
                (owners[src], port),
                0..32,
                false,
            );
        }
        paths.seed(|i, port, bit| {
            let sim = &mut self.states.get_mut(&schedule.active[i].path).unwrap().sim;
            if sim.needs_feedback_seed()
                && !(sim.inputs.contains_key(&port.0)
                    && sim
                        .circuit
                        .component(port.0)
                        .is_some_and(|c| c.kind == Kind::Pin))
            {
                sim.seed_pending(port, bit);
            }
        });
    }
}

impl Simulator {
    fn read_boundaries(&mut self, path: &[Id], report: &mut Report) -> Result<(), Error> {
        if !self.plugin_states.is_empty() {
            report.evaluated_plugins += self.stable_plugin_outputs().map_err(|reason| Error {
                path: path.to_vec(),
                reason,
            })?;
        }
        if !self.memories.entries().is_empty() {
            report.evaluated_memories += self.stable_memory_outputs();
        }
        Ok(())
    }
}
