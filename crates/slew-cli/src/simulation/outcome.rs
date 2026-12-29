//! One retained fault and one set of Stable counters per execution boundary.
use super::Runtime;
use serde::Serialize;
use serde_json::{Value, json};
use slew_core::Id;
use slew_sim::{
    combinational::BoundaryReason,
    stable::{self, Failure, Report},
};

#[derive(Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FaultReason {
    Topology,
    HierarchyRequiresProject,
    InvalidProject,
    Plugin,
    PropagationLimit,
}

#[derive(Clone, Serialize)]
struct Topology {
    reason: &'static str,
}

#[derive(Clone, Serialize)]
pub(super) struct RuntimeFault {
    pub reason: FaultReason,
    pub path: Vec<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    component: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    topology: Option<Topology>,
    pub message: String,
}

impl RuntimeFault {
    pub fn new(reason: FaultReason, message: impl Into<String>) -> Self {
        Self {
            reason,
            path: vec![],
            component: None,
            topology: None,
            message: message.into(),
        }
    }

    pub fn plugin(path: Vec<Id>, component: Id, message: &str) -> Self {
        Self {
            path,
            component: Some(component),
            ..Self::new(FaultReason::Plugin, message)
        }
    }
}

impl From<stable::Error> for RuntimeFault {
    fn from(error: stable::Error) -> Self {
        let message = error.to_string();
        let mut topology = None;
        let (reason, component) = match error.reason {
            Failure::Topology { component, reason } => {
                topology = Some(Topology {
                    reason: match reason {
                        BoundaryReason::ExternalInput => "external_input",
                        BoundaryReason::State => "state",
                        BoundaryReason::Interaction => "interaction",
                        BoundaryReason::Plugin => "plugin",
                        BoundaryReason::Hierarchy => "hierarchy",
                        BoundaryReason::UnsupportedComponent => "unsupported_component",
                        BoundaryReason::WidthMismatch => "width_mismatch",
                        BoundaryReason::Feedback => "feedback",
                    },
                });
                (FaultReason::Topology, Some(component))
            }
            Failure::HierarchyRequiresProject(id) => {
                (FaultReason::HierarchyRequiresProject, Some(id))
            }
            Failure::InvalidProject(_) => (FaultReason::InvalidProject, None),
            Failure::Plugin { component, .. } => (FaultReason::Plugin, Some(component)),
            Failure::PropagationLimit => (FaultReason::PropagationLimit, None),
        };
        Self {
            reason,
            path: error.path,
            component,
            topology,
            message,
        }
    }
}

#[derive(Serialize)]
struct ExecutionReport {
    batches: usize,
    evaluations: usize,
    instances: usize,
    inlined_instances: usize,
    compiled_nodes: usize,
    folded_nodes: usize,
    state_samples: usize,
    sampled_components: usize,
    evaluated_plugins: usize,
    sampled_plugins: usize,
    evaluated_memories: usize,
    pending_count: usize,
    pending: bool,
    settled: bool,
    limited: bool,
}

#[derive(Clone, Default)]
pub(super) struct Progress {
    pub fault: Option<Box<RuntimeFault>>,
    counters: Report,
}

impl Progress {
    pub fn capture(
        &mut self,
        (r, outcome): (Report, std::result::Result<(), stable::Error>),
    ) -> std::result::Result<(), stable::Error> {
        let total = &mut self.counters;
        total.instances = r.instances;
        total.inlined_instances = r.inlined_instances;
        total.compiled_nodes = r.compiled_nodes;
        total.folded_nodes = r.folded_nodes;
        total.combinational_passes += r.combinational_passes;
        total.state_samples += r.state_samples;
        total.evaluated_instructions += r.evaluated_instructions;
        total.sampled_components += r.sampled_components;
        total.evaluated_plugins += r.evaluated_plugins;
        total.sampled_plugins += r.sampled_plugins;
        total.evaluated_memories += r.evaluated_memories;
        outcome
    }
}

impl Runtime {
    pub(super) fn attach_status(&self, data: &mut Value) {
        data["enabled"] = self.sim.enabled().into();
        data["pending_count"] = self.sim.pending_count().into();
        data["settled"] = self.sim.is_settled().into();
        data["fault"] = json!(self.progress.fault);
    }

    pub(super) fn attach_recovery(&self, data: &mut Value) {
        self.attach_status(data);
        data["recovery_hints"] = json!(["restore_checkpoint", "reset_then_settle_or_enable"]);
    }

    pub(super) fn attach_progress(&self, data: &mut Value) {
        self.attach_outcome(data, true);
        if self.progress.fault.is_some() {
            self.attach_fault_capture(data);
        }
    }

    pub(super) fn attach_outcome(&self, data: &mut Value, report: bool) {
        data["fault"] = json!(self.progress.fault);
        if report || self.progress.fault.is_some() {
            let r = self.progress.counters;
            let pending_count = self.sim.pending_count();
            data["report"] = json!(ExecutionReport {
                batches: r.combinational_passes,
                evaluations: r.evaluated_instructions,
                instances: r.instances,
                inlined_instances: r.inlined_instances,
                compiled_nodes: r.compiled_nodes,
                folded_nodes: r.folded_nodes,
                state_samples: r.state_samples,
                sampled_components: r.sampled_components,
                evaluated_plugins: r.evaluated_plugins,
                sampled_plugins: r.sampled_plugins,
                evaluated_memories: r.evaluated_memories,
                pending_count,
                pending: pending_count != 0,
                settled: self.sim.is_settled(),
                limited: self.sim.limited(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w8_topology_boundary_preserves_reason_and_numeric_path() {
        let fault = RuntimeFault::from(stable::Error {
            path: vec![42, 17],
            reason: Failure::Topology {
                component: 3,
                reason: BoundaryReason::WidthMismatch,
            },
        });
        let data = json!(fault);
        assert_eq!(data["path"], json!([42, 17]));
        assert_eq!(data["reason"], "topology");
        assert_eq!(data["component"], 3);
        assert_eq!(data["topology"], json!({"reason":"width_mismatch"}));
        assert!(data["message"].is_string());
    }
}
