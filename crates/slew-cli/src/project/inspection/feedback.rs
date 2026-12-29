//! Scope and provenance for static checks. Net IDs and component IDs are local.
use super::finding;
use crate::CheckScope;
use serde_json::{Value, json};
use slew_core::{CircuitDefinition, Id, Project, ValidationContext};
use slew_sim::{
    Topology,
    combinational::{
        BoundaryReason, Source,
        hierarchy::{Analysis, Endpoint},
    },
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Checks {
    pub diagnostics: Vec<Value>,
    pub(super) tri_state: super::release::Summary,
    pub evidence: Option<Evidence>,
    scope: CheckScope,
}

#[derive(Default)]
pub(super) struct Evidence {
    cycles: Vec<Value>,
    boundaries: Vec<Value>,
    pub gaps: Vec<Value>,
}

impl Checks {
    pub fn new(scope: CheckScope, detailed: bool) -> Self {
        Self {
            scope,
            diagnostics: vec![],
            tri_state: Default::default(),
            evidence: detailed.then(Evidence::default),
        }
    }

    pub fn finish(self, project: &Project) -> Value {
        let errors = self
            .diagnostics
            .iter()
            .filter(|d| d["severity"] == "error")
            .count();
        let mut report = json!({"scope":self.scope,"ok":errors==0,
            "summary":{"errors":errors,"warnings":self.diagnostics.len()-errors}});
        report["tri_state_summary"] = self.tri_state.finish(project);
        report["diagnostics"] = self.diagnostics.into();
        if let Some(evidence) = self.evidence {
            report["analysis"] = match self.scope {
                CheckScope::Definition => "conservative_local_dependencies",
                CheckScope::Hierarchy => "conservative_hierarchy_dependencies",
            }
            .into();
            report["cycles"] = evidence.cycles.into();
            report["boundaries"] = evidence.boundaries.into();
            report["coverage_gaps"] = evidence.gaps.into();
        }
        report
    }

    pub fn failure(
        &mut self,
        project: &Project,
        root: Id,
        context: &ValidationContext,
        message: &str,
    ) {
        let id = context.circuit.unwrap_or(root);
        let name = project.circuit(id).map_or("", |d| &d.name);
        let code = if context.budget.is_some() && context.field.starts_with("hierarchy.") {
            "hierarchy_limit"
        } else {
            "invalid_project"
        };
        let mut d = json!({"severity":"error","code":code,"root_circuit_id":root,"circuit_id":id,
            "circuit_name":name,"components":context.item.as_slice(),"message":message,
            "field":context.field,"instance_path":context.path});
        if let Some((actual, limit)) = context.budget {
            d["actual"] = actual.into();
            d["limit"] = limit.into();
        }
        self.diagnostics.push(d);
        if let Some(e) = &mut self.evidence {
            e.gaps
                .push(json!({"kind":code,"field":context.field,"circuit_id":id,
                "instance_path":context.path,"component":context.item,"port":null,"net_id":null}));
        }
    }

    pub fn definition(&mut self, def: &CircuitDefinition, topology: &Topology<'_>) {
        let local = if let Some(out) = &mut self.evidence {
            let (analysis, groups) = topology.feedback_analysis();
            let mut nets = BTreeMap::new();
            for (id, net) in topology.nets().enumerate() {
                for &port in net.ports {
                    nets.insert(port, id);
                }
            }
            let endpoint = |s: Source| {
                json!({"instance_path":[],"circuit_id":def.id,
                "component":s.port.0,"port":s.port.1,"bit":s.bit,"net_id":nets[&s.port]})
            };
            for group in groups {
                let path: Vec<_> = group
                    .path
                    .into_iter()
                    .map(|(src, dst)| json!({"kind":"net","from":endpoint(src),"to":endpoint(dst)}))
                    .collect();
                let members: Vec<_> = group
                    .components
                    .iter()
                    .map(|id| json!({"instance_path":[],"circuit_id":def.id,"component":id}))
                    .collect();
                out.cycles.push(json!({"circuit_id":def.id,"root_circuit_id":def.id,
                    "circuit_ids":[def.id],"instance_paths":[[]],"cross_sheet":false,
                    "components":group.components,"members":members,"path":path,"structural":true}));
            }
            for b in &analysis.boundaries {
                out.boundary(def.id, &[], b.component, b.reason);
            }
            analysis
        } else {
            topology.combinational_analysis()
        };
        let feedback: Vec<_> = local
            .boundaries
            .into_iter()
            .filter(|b| b.reason == BoundaryReason::Feedback)
            .map(|b| b.component)
            .collect();
        if !feedback.is_empty() {
            let mut d = finding(
                def,
                "warning",
                "combinational_feedback",
                &feedback,
                "Possible combinational feedback within this circuit.",
            );
            d["cross_sheet"] = false.into();
            d["instance_paths"] = json!([[]]);
            d["circuit_ids"] = json!([def.id]);
            d["root_circuit_id"] = def.id.into();
            self.diagnostics.push(d);
        }
    }

    pub fn hierarchy(&mut self, project: &Project, analysis: &Analysis<'_>) {
        let sheets = &analysis.sheets;
        if let Some(out) = &mut self.evidence {
            for &(i, component, reason) in &analysis.boundaries {
                out.boundary(
                    sheets[i].circuit_id,
                    &sheets[i].instance_path,
                    component,
                    reason,
                );
            }
        }
        let endpoint = |e: Endpoint| {
            json!({"instance_path":sheets[e.sheet].instance_path,
            "circuit_id":sheets[e.sheet].circuit_id,"component":e.terminal.port.0,
            "port":e.terminal.port.1,"bit":e.terminal.bit,"net_id":e.net_id})
        };
        for cycle in &analysis.cycles {
            let instances: BTreeSet<_> = cycle.members.iter().map(|e| e.sheet).collect();
            let primary = *instances.first().unwrap(); // parents precede descendants
            let def = project.circuit(sheets[primary].circuit_id).unwrap();
            let cross = instances.len() > 1;
            let members: BTreeSet<_> = cycle
                .members
                .iter()
                .map(|e| (e.sheet, e.terminal.port.0))
                .collect();
            let ids: Vec<_> = members
                .iter()
                .filter(|m| m.0 == primary)
                .map(|m| m.1)
                .collect();
            let message = if cross {
                "Possible combinational feedback across circuit instances."
            } else {
                "Possible combinational feedback within this circuit."
            };
            let mut d = finding(def, "warning", "combinational_feedback", &ids, message);
            d["root_circuit_id"] = sheets[0].circuit_id.into();
            d["cross_sheet"] = cross.into();
            d["circuit_ids"] = json!(
                instances
                    .iter()
                    .map(|&i| sheets[i].circuit_id)
                    .collect::<BTreeSet<_>>()
            );
            d["instance_paths"] = json!(
                instances
                    .iter()
                    .map(|&i| &sheets[i].instance_path)
                    .collect::<BTreeSet<_>>()
            );
            if let Some(out) = &mut self.evidence {
                let mut record = json!({"structural":true});
                for key in [
                    "circuit_id",
                    "root_circuit_id",
                    "components",
                    "cross_sheet",
                    "circuit_ids",
                    "instance_paths",
                ] {
                    record[key] = d[key].clone();
                }
                record["members"] = members.into_iter().map(|(i,id)|
                    json!({"instance_path":sheets[i].instance_path,"circuit_id":sheets[i].circuit_id,"component":id})).collect();
                record["path"] = cycle
                    .path
                    .windows(2)
                    .map(|pair| {
                        let (from, to) = (pair[0], pair[1]);
                        let kind = if from.sheet != to.sheet {
                            "interface"
                        } else if from.drives {
                            "net"
                        } else {
                            "component"
                        };
                        json!({"kind":kind,"from":endpoint(from),"to":endpoint(to)})
                    })
                    .collect();
                out.cycles.push(record);
            }
            self.diagnostics.push(d);
        }
    }
}

impl Evidence {
    fn boundary(&mut self, id: Id, path: &[Id], component: Id, reason: BoundaryReason) {
        use BoundaryReason::*;
        let kind = match reason {
            Feedback | WidthMismatch => return, // reported by SCC and per-net checks
            ExternalInput => "external_input",
            State => "state",
            Interaction => "interaction",
            Hierarchy => "subcircuit",
            Plugin => "plugin",
            UnsupportedComponent => "unsupported_component",
        };
        let item = json!({"circuit_id":id,"instance_path":path,"component":component,
            "port":null,"kind":kind,"net_id":null});
        if reason == UnsupportedComponent {
            self.gaps.push(item);
        } else {
            self.boundaries.push(item);
        }
    }
}
