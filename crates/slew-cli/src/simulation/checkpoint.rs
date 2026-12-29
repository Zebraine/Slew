//! CLI counters belong to the same boundary as simulator state.
use super::*;
use crate::Error;
use slew_sim::ProjectCheckpoint;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Saved {
    checkpoint: ProjectCheckpoint,
    capture: Option<Arc<capture::Recorder>>,
    template: Arc<Template>,
    runtime_bytes: usize,
    generation: u64,
    step_origin: u64,
    progress: Progress,
}

impl Saved {
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.checkpoint.estimated_bytes()
            + self.capture.as_ref().map_or(0, |r| r.estimated_bytes())
            + self.progress.fault.as_ref().map_or(0, |f| {
                size_of::<RuntimeFault>() + f.message.len() + size_of_val(f.path.as_slice())
            })
    }

    pub(crate) fn fork(self, category: Category) -> Result<Runtime> {
        // Keep the settled size reserved even while Stable tables are lazy.
        let mut lease = self
            .template
            .memory
            .try_reserve(self.runtime_bytes, category)?;
        let sim =
            ProjectSimulator::from_checkpoint(&self.checkpoint, self.template.registry.clone())
                .map_err(|e| Error::new("invalid_state", e))?;
        lease.resize(self.runtime_bytes.max(
            sim.estimated_bytes() + self.capture.as_ref().map_or(0, |r| r.estimated_bytes()),
        ))?;
        let mut runtime = Runtime {
            sim,
            capture: self.capture,
            template: self.template,
            lease,
            generation: self.generation,
            step_origin: self.step_origin,
            progress: self.progress,
        };
        runtime.rebind_capture();
        runtime.reserve_growth()?;
        Ok(runtime)
    }
}

impl Runtime {
    pub(crate) fn checkpoint(&mut self) -> Result<Saved> {
        if !self.sim.is_settled() {
            let mut e = Error::new(
                "not_settled",
                "Settle pending propagation before taking a snapshot.",
            );
            e.details["pending_count"] = self.sim.pending_count().into();
            self.attach_progress(&mut e.details);
            return Err(e);
        }
        Ok(Saved {
            checkpoint: self.sim.checkpoint().map_err(|e| {
                let mut error = Error::new("invalid_state", e);
                self.attach_progress(&mut error.details);
                error
            })?,
            template: self.template.clone(),
            capture: self.capture.clone(),
            runtime_bytes: self.estimated_bytes().max(self.lease.bytes()),
            generation: self.generation,
            step_origin: self.step_origin,
            progress: self.progress.clone(),
        })
    }

    pub(crate) fn restore(&mut self, saved: &Saved) -> Result<()> {
        self.lease.resize(saved.runtime_bytes)?;
        self.sim
            .restore(&saved.checkpoint)
            .map_err(|e| Error::new("invalid_state", e))?;
        self.template = saved.template.clone();
        self.capture.clone_from(&saved.capture);
        self.rebind_capture();
        self.changed();
        self.step_origin = saved.step_origin;
        self.progress.clone_from(&saved.progress);
        Ok(())
    }

    pub(crate) fn metadata(&self, project: &Project, session: &str, report: bool) -> Value {
        let root = self.root_info(project);
        let mut data = json!({"session_id":session,"root":root,"root_name":root["name"],"ticks":self.sim.ticks(),
            "steps":self.sim.steps()-self.step_origin,"enabled":self.sim.enabled(),
            "limited":self.sim.limited(),"pending_count":self.sim.pending_count()});
        self.attach_outcome(&mut data, report);
        data
    }
}
