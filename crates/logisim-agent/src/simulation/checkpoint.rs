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
    plugins: Arc<Vec<Value>>,
    registry: logisim_plugin::Registry,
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

    pub(crate) fn fork(self) -> Result<Runtime> {
        Ok(Runtime {
            sim: ProjectSimulator::from_checkpoint(&self.checkpoint, self.registry.clone())
                .map_err(|e| Error::new("invalid_state", e))?,
            mode: self.mode,
            engine: self.engine,
            plugins: self.plugins,
            registry: self.registry,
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
            plugins: self.plugins.clone(),
            registry: self.registry.clone(),
            failure: self.failure.clone(),
            step_origin: self.step_origin,
        })
    }

    pub(crate) fn restore(&mut self, saved: &Saved) -> Result<()> {
        self.sim
            .restore(&saved.checkpoint)
            .map_err(|e| Error::new("invalid_state", e))?;
        self.mode = saved.mode;
        self.engine = saved.engine.clone();
        self.plugins = saved.plugins.clone();
        self.registry = saved.registry.clone();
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
