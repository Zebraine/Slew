//! Filter the already committed views. Never run a batch while inspecting one.
use super::{Bit, Project, Runtime, Scope, control::Action, value};
use crate::{Error, Result, digest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{cell::LazyCell, collections::BTreeSet};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    #[serde(default)]
    pub(crate) report: bool,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub(crate) observe: Option<Observation>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    issues: BTreeSet<String>,
    #[serde(default)]
    scope: Extent,
    #[serde(default, deserialize_with = "crate::supplied")]
    limit: Option<usize>,
    #[serde(default, deserialize_with = "crate::supplied")]
    cursor: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Extent {
    #[default]
    Circuit,
    Subtree,
}

#[derive(Serialize)]
struct ObservationPage {
    limit: usize,
    returned: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

impl Options {
    pub(crate) fn validate_command(&self) -> Result<()> {
        if let Some(obs) = &self.observe {
            obs.validate()?;
            if obs.cursor.is_some() {
                return Err(Error::invalid(
                    "Only simulation_state accepts observe.cursor.",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn attach(
        &self,
        rt: &Runtime,
        project: &Project,
        scope: &Scope<'_>,
        session: Option<&str>,
        data: &mut Value,
    ) -> Result<()> {
        // Preserve the fault from a rejected action on an unavailable module.
        if data.get("report").is_none() {
            rt.attach_outcome(data, self.report || self.observe.is_some());
        }
        if let Some(obs) = &self.observe {
            obs.validate()?;
            obs.attach(rt, project, scope, session, data)?;
        }
        Ok(())
    }
}

impl Runtime {
    pub(crate) fn progress(
        &mut self,
        project: &Project,
        session: &str,
        action: Action,
        path: &[Value],
        options: Options,
    ) -> Result<Value> {
        options.validate_command()?;
        let scope = if path.is_empty() {
            Scope::root(project, &self.sim)
        } else {
            Scope::resolve(project, &self.sim, path)?
        };
        let mut result = self.control(project, session, action, &scope);
        let data = match &mut result {
            Ok(v) => v,
            Err(e) => &mut e.details,
        };
        options.attach(self, project, &scope, Some(session), data)?;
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
        session: Option<&str>,
        data: &mut Value,
    ) -> Result<()> {
        let sim = &rt.sim;
        let limit = self.limit.unwrap_or(100);
        let fingerprint = LazyCell::new(|| {
            let bytes = serde_json::to_vec(&(
                "observe-v2",
                session,
                rt.generation,
                sim.root(),
                &scope.path,
                &self.scope,
                &self.issues,
                sim.ticks(),
                sim.steps() - rt.step_origin,
                sim.pending_count(),
            ))
            .expect("serializable observation identity");
            digest::sha256(&bytes)
        });
        let invalid = || Error::invalid("Malformed, stale or mismatched observe.cursor.");
        let start = if let Some(token) = &self.cursor {
            digest::cursor_offset(&fingerprint, token).ok_or_else(invalid)?
        } else {
            0
        };
        let mut skip = start;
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
                        if n.width_mismatch != bit.is_none() || !self.issues.contains(issue) {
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
        if start > 0 && issues.is_empty() {
            return Err(invalid());
        }
        // An isolated test runtime is disposed with its result. Its pages
        // cannot be continued against the session's live simulation.
        let next_cursor = session
            .filter(|_| truncated)
            .map(|_| digest::cursor(&fingerprint, start + issues.len()));
        data["observation"] = json!(ObservationPage {
            limit,
            returned: issues.len(),
            truncated,
            next_cursor
        });
        data["issues"] = issues.into();
        Ok(())
    }
}
