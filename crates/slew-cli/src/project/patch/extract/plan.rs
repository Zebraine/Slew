//! Resolve every selector on the source. Only after that may a child claim
//! components, aliases, or space on the staged parent.
use super::*;
use crate::project::patch::{Role, field_error, remap};

pub(super) struct Selection {
    cuts: cut::CutPlan,
    exclusions: Vec<Value>,
}

pub(super) fn at_group(grouped: bool, i: usize, mut e: Error) -> Error {
    if grouped {
        e.details["group_index"] = i.into();
        let path = e.details["field_path"].as_str().unwrap_or("");
        if !path.starts_with("groups[") && !path.starts_with("policy.") {
            e.details["field_path"] = format!("groups[{i}].{path}").trim_end_matches('.').into();
        }
    }
    e
}

impl Selection {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        project: &Project,
        owner: Id,
        aliases: &mut Aliases,
        topology: &slew_core::Connectivity<'_>,
        groups: &[Group],
        grouped: bool,
        remaining: &mut usize,
        reasons: BTreeMap<Id, &'static str>,
    ) -> Result<Self> {
        let c = &project.circuit(owner).unwrap().circuit;
        let numbers: Partition = topology
            .terminals
            .iter()
            .map(|t| ((t.component.id, t.index), t.net))
            .collect();
        let mut membership = BTreeMap::new();
        let mut groups_to_cut = vec![];
        for (i, g) in groups.iter().enumerate() {
            let error = |e| at_group(grouped, i, e);
            if grouped {
                aliases.prefix = format!("groups[{i}].");
            }
            let selected = g.selection(project, owner, aliases).map_err(error)?;
            for &id in &selected {
                if membership.insert(id, i).is_some() {
                    return Err(error(field_error(
                        "components",
                        "Extraction groups must be disjoint.",
                    )));
                }
            }
            let mut bound = BTreeMap::new();
            for (k, ch) in g.boundaries.iter().flatten().enumerate() {
                let path = format!("boundaries[{k}].endpoint");
                let p = ch
                    .endpoint
                    .resolve(project, owner, aliases)
                    .map_err(|mut e| {
                        e.details["field_path"] = path.clone().into();
                        e.details["selector"] = json!(ch.endpoint);
                        error(e)
                    })?;
                aliases.resolved(owner, p.0, Role::Constraint, &path);
                let n = numbers
                    .get(&p)
                    .ok_or_else(|| error(field_error(&path, "Unknown cut terminal.")))?;
                if bound.insert(*n, (k, ch.clone())).is_some() {
                    return Err(error(field_error(&path, "Bind each cut net once.")));
                }
            }
            groups_to_cut.push(cut::Cut {
                selected,
                choices: bound,
                ..Default::default()
            });
        }
        aliases.prefix.clear();
        let mut exclusions = vec![];
        for p in &c.components {
            if let Some(&i) = membership.get(&p.id) {
                groups_to_cut[i].moving.push(p.clone());
            } else {
                let reason = reasons
                    .get(&p.id)
                    .copied()
                    .unwrap_or(if p.kind == Kind::Pin {
                        "interface"
                    } else {
                        "not_selected"
                    });
                exclusions.push(json!({"id":p.id,"kind":p.kind.name(),"reason":reason}));
            }
        }
        let cuts = cut::partition(c, topology, &membership, groups_to_cut, remaining, grouped)?;
        Ok(Self { cuts, exclusions })
    }
}

pub(super) struct Config<'a> {
    pub owner: Id,
    pub grouped: bool,
    pub limits: Option<auto::Limits>,
    pub policy: &'a crate::policy::RoutingPolicy,
    pub routing: BankOptions,
}

fn counts(c: &Circuit) -> Value {
    json!({"components":c.components.len(),"wires":c.wires.len(),"tunnels":c.components.iter().filter(|p|p.kind==Kind::Tunnel).count()})
}

impl Config<'_> {
    #[allow(clippy::too_many_arguments)]
    pub fn execute(
        &self,
        project: &mut Project,
        groups: &[Group],
        plan: Selection,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        result: &mut Change,
        previous: &mut [Change],
    ) -> Result<()> {
        let owner = self.owner;
        let mut resolved = result.value.clone();
        let cut::CutPlan {
            remove,
            mut parent,
            cuts,
        } = plan.cuts;
        let source = circuit(project, owner)?;
        result.value["circuit"] = owner.into();
        result.value["exclusions"] = plan.exclusions.into();
        result.value["before"] = counts(source);
        let internal: BTreeSet<_> = cuts
            .iter()
            .flat_map(|c| c.internal.iter().map(|w| w.id))
            .collect();
        for w in &source.wires {
            if remove.contains(&w.id) && !internal.contains(&w.id) {
                ids.journal.retire(owner, w.id, None, "wires");
            }
        }
        source.remove(&remove);
        let mut prepared = vec![];
        for (i, cut) in cuts.into_iter().enumerate() {
            if self.grouped {
                aliases.prefix = format!("groups[{i}].");
            }
            let mut p = groups[i]
                .prepare(project, owner, aliases, ids, cut, self.routing)
                .map_err(|e| at_group(self.grouped, i, e))?;
            if let Some(limits) = self.limits {
                limits
                    .check(circuit(project, p.child)?, "structure")
                    .map_err(|e| at_group(self.grouped, i, e))?;
                p.step.value["budget"]["component_limit"] = limits.components.into();
                p.step.value["budget"]["port_limit"] = limits.ports.into();
            }
            if self.grouped {
                p.step.value["group_index"] = i.into();
            }
            p.step.fonts = result.fonts.clone();
            prepared.push(p);
        }
        aliases.prefix.clear();
        self.substitute(&mut prepared, &mut parent)?;
        if result.planning && !prepared.is_empty() {
            if self.grouped {
                for k in ["name_prefix", "eligibility", "appearance"] {
                    resolved.as_object_mut().unwrap().remove(k);
                }
                resolved["groups"] = prepared.iter_mut().map(|p| p.resolved.take()).collect();
                if let Some(limits) = self.limits {
                    resolved["policy"]["subcircuits"]["max_components_per_sheet"] =
                        limits.components.into();
                    resolved["policy"]["subcircuits"]["max_external_ports"] = limits.ports.into();
                }
            } else {
                resolved
                    .as_object_mut()
                    .unwrap()
                    .append(prepared[0].resolved.as_object_mut().unwrap());
            }
            result.resolved = Some(resolved);
        }
        for (i, mut p) in prepared.into_iter().enumerate() {
            if !result.planning {
                let error = |e| at_group(self.grouped, i, e);
                p.inside
                    .route(project, p.child, "inside", self.policy, ids, &mut p.step)
                    .map_err(error)?;
                let c = circuit(project, p.child)?;
                remap(
                    p.child,
                    std::slice::from_mut(&mut p.step),
                    &ids.normalize_wires(p.child, c)?,
                )?;
                cut::verify(c, &p.expected).map_err(error)?;
                if let Some(limits) = self.limits {
                    limits.check(c, "routed").map_err(|mut e| {
                        e.details["side"] = "inside".into();
                        e.details["routing"] = p.step.value["routing"].take();
                        error(e)
                    })?;
                }
                p.step.value["child_after"] = counts(c);
                p.step.value["generated_components"] =
                    (c.components.len() - groups[i].components.len()).into();
                p.outside
                    .route(project, owner, "outside", self.policy, ids, &mut p.step)
                    .map_err(error)?;
            }
            if self.grouped {
                result.groups.push(p.step);
            } else {
                result.routed = p.step.routed;
                result
                    .value
                    .as_object_mut()
                    .unwrap()
                    .append(p.step.value.as_object_mut().unwrap());
            }
        }
        if !result.planning {
            let c = circuit(project, owner)?;
            let mapped = ids.normalize_wires(owner, c)?;
            remap(owner, previous, &mapped)?;
            remap(owner, std::slice::from_mut(result), &mapped)?;
            cut::verify(c, &parent)?;
            result.value["after"] = counts(c);
        }
        Ok(())
    }

    // One request per shared parent net, even when every original terminal
    // moved. A sole explicit guide owns that link, otherwise request order wins.
    fn substitute(&self, prepared: &mut [Prepared], parent: &mut Partition) -> Result<()> {
        let mut terminals = BTreeMap::<usize, Vec<Port>>::new();
        for (&port, &n) in parent.iter() {
            terminals.entry(n).or_default().push(port);
        }
        let mut roots = BTreeMap::new();
        for (i, p) in prepared.iter().enumerate() {
            for (n, port, link, _) in &p.links {
                parent.insert(*port, *n);
                terminals.entry(*n).or_default().push(*port);
                let root = roots.entry(*n).or_insert((i, link.boundary, *port, false));
                if link.guide.is_some() {
                    if root.3 {
                        let mut e = field_error(
                            &link.field,
                            "Only one outside guide can bind a shared parent net.",
                        );
                        e.details["side"] = "outside".into();
                        e.details["boundary_index"] = link.boundary.into();
                        return Err(at_group(self.grouped, i, e));
                    }
                    *root = (i, link.boundary, *port, true);
                }
            }
        }
        for (i, p) in prepared.iter_mut().enumerate() {
            for (j, (n, port, mut link, name)) in p.links.drain(..).enumerate() {
                let (group, k, root, _) = roots[&n];
                let b = &mut p.step.value["boundaries"][j];
                b["parent_link"] = json!({"group_index":group,"boundary_index":k});
                b["outside_endpoints"] = json!(rooted_endpoints(root, &terminals[&n]));
                if i != group {
                    continue;
                }
                link.ports = terminals[&n]
                    .iter()
                    .copied()
                    .filter(|&x| x != port)
                    .collect();
                link.validate(self.owner, "outside")
                    .map_err(|e| at_group(self.grouped, i, e))?;
                p.outside.push(port, link, Some(name));
            }
        }
        Ok(())
    }
}
