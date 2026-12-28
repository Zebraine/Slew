//! CLI counters belong to the same boundary as simulator state.
use super::*;
use crate::Error;
use slew_sim::ProjectCheckpoint;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Saved {
    checkpoint: ProjectCheckpoint,
    template: Arc<Template>,
    runtime_bytes: usize,
    failure: Option<String>,
    step_origin: u64,
    progress: observe::Progress,
}

impl Saved {
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.checkpoint.estimated_bytes()
            + self.failure.as_ref().map_or(0, String::len)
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
        lease.resize(self.runtime_bytes.max(sim.estimated_bytes()))?;
        Ok(Runtime {
            sim,
            template: self.template,
            lease,
            failure: self.failure,
            step_origin: self.step_origin,
            progress: self.progress.clone(),
        })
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
            return Err(e);
        }
        Ok(Saved {
            checkpoint: self
                .sim
                .checkpoint()
                .map_err(|e| Error::new("invalid_state", e))?,
            template: self.template.clone(),
            runtime_bytes: self.sim.estimated_bytes().max(self.lease.bytes()),
            failure: self.failure.clone(),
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
        self.failure.clone_from(&saved.failure);
        self.step_origin = saved.step_origin;
        self.progress.clone_from(&saved.progress);
        Ok(())
    }

    pub(crate) fn metadata(&self, project: &Project, session: &str) -> Value {
        let root = self.root_info(project);
        json!({"session_id":session,"root":root,"root_name":root["name"],"ticks":self.sim.ticks(),
            "steps":self.sim.steps()-self.step_origin,"enabled":self.sim.enabled(),
            "failure":self.failure,"limited":self.sim.limited(),"pending_count":self.sim.pending_count()})
    }
}
