//! Agent counters and mode selection belong to the same boundary as simulator state.
use super::*;
use crate::Error;
use logisim_sim::ProjectCheckpoint;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Saved {
    checkpoint: ProjectCheckpoint,
    mode: SimulationMode,
    engine: Engine,
    template: Arc<Template>,
    runtime_bytes: usize,
    failure: Option<String>,
    step_origin: u64,
}

impl Saved {
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.checkpoint.estimated_bytes()
            + self.failure.as_ref().map_or(0, String::len)
            + match &self.engine {
                Engine::Event {
                    fallback: Some(message),
                } => message.len(),
                _ => 0,
            }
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
            mode: self.mode,
            engine: self.engine,
            template: self.template,
            lease,
            failure: self.failure,
            step_origin: self.step_origin,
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
            mode: self.mode,
            engine: self.engine.clone(),
            template: self.template.clone(),
            runtime_bytes: self.sim.estimated_bytes().max(self.lease.bytes()),
            failure: self.failure.clone(),
            step_origin: self.step_origin,
        })
    }

    pub(crate) fn restore(&mut self, saved: &Saved) -> Result<()> {
        self.lease.resize(saved.runtime_bytes)?;
        self.sim
            .restore(&saved.checkpoint)
            .map_err(|e| Error::new("invalid_state", e))?;
        self.mode = saved.mode;
        self.engine = saved.engine.clone();
        self.template = saved.template.clone();
        self.failure.clone_from(&saved.failure);
        self.step_origin = saved.step_origin;
        Ok(())
    }

    pub(crate) fn metadata(&self, project: &Project, session: &str) -> Value {
        let (engine, fallback) = self.engine_info();
        let root = self.root_info(project);
        json!({"session_id":session,"root":root,"root_name":root["name"],"mode":self.mode,
            "engine":engine,"fallback_reason":fallback,"ticks":self.sim.ticks(),
            "steps":self.sim.steps()-self.step_origin,"enabled":self.sim.enabled(),
            "failure":self.failure,"limited":self.sim.limited(),"pending_count":self.sim.pending_count()})
    }
}
