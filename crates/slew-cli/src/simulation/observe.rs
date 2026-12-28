//! Filter the already committed views. Never run a batch while inspecting one.
use super::{Bit, Project, Runtime, Scope, control::Action, value};
use crate::{Error, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_sim::stable::{self, Failure, Report};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    #[serde(default)]
    report: bool,
    #[serde(default)]
    path: Vec<Value>,
    #[serde(default, deserialize_with = "crate::supplied")]
    observe: Option<Observation>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    issues: Vec<String>,
    #[serde(default)]
    scope: Extent,
    #[serde(default, deserialize_with = "crate::supplied")]
    limit: Option<usize>,
    #[serde(default)]
    offset: usize,
}
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Extent {
    #[default]
    Circuit,
    Subtree,
}

#[derive(Clone, Default)]
pub(super) struct Progress {
    pub fault: Option<stable::Error>,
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
    pub(super) fn attach_progress(&self, data: &mut Value) {
        let r = self.progress.counters;
        data["report"] = json!({"batches":r.combinational_passes,"evaluations":r.evaluated_instructions,
            "instances":r.instances,"inlined_instances":r.inlined_instances,"compiled_nodes":r.compiled_nodes,"folded_nodes":r.folded_nodes,
            "state_samples":r.state_samples,"sampled_components":r.sampled_components,"evaluated_plugins":r.evaluated_plugins,
            "sampled_plugins":r.sampled_plugins,"evaluated_memories":r.evaluated_memories,
            "pending_count":self.sim.pending_count(),"pending":self.sim.pending_count()!=0,"settled":self.sim.is_settled(),"limited":self.sim.limited()});
        data["fault"] = if let Some(e) = &self.progress.fault {
            let (reason, component) = match &e.reason {
                Failure::Topology { component, .. } => ("topology", Some(*component)),
                Failure::HierarchyRequiresProject(id) => ("hierarchy_requires_project", Some(*id)),
                Failure::InvalidProject(_) => ("invalid_project", None),
                Failure::Plugin { component, .. } => ("plugin", Some(*component)),
                Failure::PropagationLimit => ("propagation_limit", None),
            };
            json!({"reason":reason,"path":e.path,"component":component,"message":e.to_string()})
        } else if let Some(message) = &self.failure {
            let detail = self
                .sim
                .plugin_failures()
                .into_iter()
                .find(|(_, _, s)| message == s);
            let (reason, path, component) = match detail {
                Some((path, id, _)) => ("plugin", path, Some(id)),
                None if self.sim.limited() => ("propagation_limit", vec![], None),
                None => ("invalid_project", vec![], None),
            };
            json!({"reason":reason,"path":path,"component":component,"message":message})
        } else {
            Value::Null
        };
    }

    pub(crate) fn progress(
        &mut self,
        project: &Project,
        session: &str,
        action: Action,
        options: Options,
    ) -> Result<Value> {
        if let Some(obs) = &options.observe {
            obs.validate()?;
        }
        let scope = if options.path.is_empty() {
            Scope::root(project, &self.sim)
        } else {
            Scope::resolve(project, &self.sim, &options.path)?
        };
        let mut result = self.control(project, session, action);
        let data = match &mut result {
            Ok(v) => v,
            Err(e) => &mut e.details,
        };
        if options.report || options.observe.is_some() || self.failure.is_some() {
            self.attach_progress(data);
        }
        if let Some(obs) = options.observe {
            obs.attach(self, project, &scope, data);
        }
        result
    }
}

impl Observation {
    pub(super) fn validate(&self) -> Result<()> {
        if !(1..=4096).contains(&self.limit.unwrap_or(100))
            || self.issues.is_empty()
            || self
                .issues
                .iter()
                .any(|s| !matches!(s.as_str(), "x" | "e" | "width_mismatch"))
        {
            return Err(Error::invalid(
                "Select x, e or width_mismatch issues and a limit of 1 to 4096.",
            ));
        }
        Ok(())
    }

    pub(super) fn attach(
        &self,
        rt: &Runtime,
        project: &Project,
        scope: &Scope<'_>,
        data: &mut Value,
    ) {
        let sim = &rt.sim;
        let limit = self.limit.unwrap_or(100);
        let mut skip = self.offset;
        let mut truncated = false;
        let mut issues = vec![];
        let mut stack = vec![(scope.path.clone(), scope.def)];
        let pending = sim.pending_count() != 0;
        'scan: while let Some((path, def)) = stack.pop() {
            let Some(view) = sim.view(&path) else {
                continue;
            };
            for (net, n) in view.signal_nets().enumerate() {
                for &(component, port) in n.ports {
                    let Some(resolved) = view.port_value(component, port) else {
                        continue;
                    };
                    for (issue, bit) in [
                        ("width_mismatch", None),
                        ("x", Some(Bit::Unknown)),
                        ("e", Some(Bit::Error)),
                    ] {
                        if n.width_mismatch != bit.is_none()
                            || !self.issues.iter().any(|s| s == issue)
                        {
                            continue;
                        }
                        let indices: Vec<_> = (0..resolved.width())
                            .filter(|&i| bit.is_none_or(|b| resolved.bit(i) == b))
                            .collect();
                        if indices.is_empty() && !n.width_mismatch {
                            continue;
                        }
                        if skip > 0 {
                            skip -= 1;
                            continue;
                        }
                        if issues.len() == limit {
                            truncated = true;
                            break 'scan;
                        }
                        issues.push(json!({"issue":issue,"path":path,"circuit":def.id,"net":net,"component":component,"port":port,
                            "driver":view.drive_value(component,port).map(value),"resolved":value(resolved),"bit_indices":indices,
                            "tick":sim.ticks(),"step":sim.steps()-rt.step_origin,"pending":pending}));
                    }
                }
            }
            if matches!(self.scope, Extent::Subtree) {
                for c in def.circuit.components.iter().rev() {
                    if let slew_core::Kind::Subcircuit(id) = c.kind
                        && let Some(child) = project.circuit(id)
                    {
                        let mut next = path.clone();
                        next.push(c.id);
                        stack.push((next, child));
                    }
                }
            }
        }
        data["observation"] = json!({"offset":self.offset,"limit":limit,"truncated":truncated,"next_offset":truncated.then(||self.offset+issues.len())});
        data["issues"] = issues.into();
    }
}
