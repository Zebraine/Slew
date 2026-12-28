//! Plan disjoint groups against one snapshot. Each cut then uses the same
//! interface construction, symbol layout and topology checks as manual edits.
use super::*;
use crate::policy::AuthoringPolicy;
use crate::project::patch::appearance::Layout;
use std::cmp::Reverse;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AutoPartition {
    #[serde(flatten)]
    scope: Scope,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    groups: Option<Vec<Group>>,
    #[serde(default)]
    policy: AuthoringPolicy,
    #[serde(flatten)]
    routing: BankOptions,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    name_prefix: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    boundaries: Option<Vec<Choice>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    appearance: Option<serde_json::Map<String, Value>>,
    components: Vec<Reference>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    alias: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    instance_alias: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    position: Option<[i32; 2]>,
}

const AUTO_COMPONENTS: u32 = 128;
const AUTO_PORTS: u32 = 32;

fn counts(c: &Circuit) -> Value {
    json!({"components":c.components.len(),"wires":c.wires.len(),"tunnels":c.components.iter().filter(|p|p.kind==Kind::Tunnel).count()})
}

impl AutoPartition {
    fn selections(&self, project: &Project, owner: Id, aliases: &Aliases) -> Result<Vec<Group>> {
        let mut groups = Vec::new();
        if let Some(explicit) = &self.groups {
            if explicit.is_empty() {
                return Err(invalid("Select at least one group."));
            }
            // Resolve boundary selectors before earlier groups can move their
            // referents. A cut is identified by its net. Keep one terminal on
            // the selected side as its witness for the sequential replay.
            let mut nets = BTreeMap::new();
            if explicit.iter().any(|g| g.boundaries.is_some()) {
                for t in project
                    .circuit(owner)
                    .unwrap()
                    .circuit
                    .connectivity()
                    .terminals
                {
                    nets.insert((t.component.id, t.index), t.net);
                }
            }
            let mut seen = BTreeSet::new();
            for (group_index, group) in explicit.iter().enumerate() {
                let mut components = Vec::new();
                let mut witnesses = BTreeMap::new();
                for reference in &group.components {
                    let (_, id) = reference.resolve_in(
                        project,
                        AgentIdKind::Component,
                        Some(owner),
                        aliases,
                    )?;
                    if !seen.insert(id) {
                        return Err(invalid("Extraction groups must be disjoint."));
                    }
                    for (&port, &net) in nets.range((id, 0)..=(id, usize::MAX)) {
                        witnesses.entry(net).or_insert(port);
                    }
                    components.push(Reference::Id(id));
                }
                let mut boundaries = group.boundaries.clone();
                for (index, choice) in boundaries.iter_mut().flatten().enumerate() {
                    let path = format!("groups[{group_index}].boundaries[{index}].endpoint");
                    let endpoint = choice
                        .endpoint
                        .resolve(project, owner, aliases)
                        .and_then(|p| {
                            aliases.resolved(owner, p.0, super::super::Role::Constraint, &path);
                            nets.get(&p)
                                .and_then(|n| witnesses.get(n))
                                .copied()
                                .ok_or_else(|| invalid("Endpoint is not connected to this group."))
                        })
                        .map_err(|mut e| {
                            e.details["field_path"] = path.into();
                            e.details["selector"] = json!(choice.endpoint);
                            e
                        })?;
                    choice.endpoint = connect::Endpoint::local(endpoint);
                }
                groups.push(Group {
                    name: group.name.clone(),
                    components,
                    alias: group.alias.clone(),
                    instance_alias: group.instance_alias.clone(),
                    boundaries,
                    appearance: group.appearance.clone(),
                    position: group.position,
                });
            }
        } else {
            let limits = &self.policy.subcircuits;
            if !limits.auto_subcircuits && limits.max_components_per_sheet.is_none() {
                return Err(invalid(
                    "Supply groups, enable auto_subcircuits or specify max_components_per_sheet.",
                ));
            }
            let prefix = self.name_prefix.as_deref().unwrap_or("Block");
            if prefix.trim().is_empty() {
                return Err(invalid("Use a nonempty name prefix."));
            }
            let mut suffix = 1;
            let c = &project.circuit(owner).unwrap().circuit;
            for ids in clusters(
                c,
                limits.max_components_per_sheet.unwrap_or(AUTO_COMPONENTS) as usize,
                limits.max_external_ports.unwrap_or(AUTO_PORTS) as usize,
            ) {
                let name = loop {
                    let name = format!("{prefix}_{suffix}");
                    suffix += 1;
                    if !project.circuits.iter().any(|d| d.name == name) {
                        break name;
                    }
                };
                groups.push(Group {
                    name,
                    components: ids.into_iter().map(Reference::Id).collect(),
                    alias: None,
                    instance_alias: None,
                    boundaries: None,
                    appearance: None,
                    position: None,
                });
            }
        }
        Ok(groups)
    }

    pub(in crate::project::patch) fn apply(
        &self,
        project: &mut Project,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        result: &mut Change,
        previous: &mut [Change],
    ) -> Result<()> {
        let owner = self.scope.required(project, aliases)?;
        self.policy.routing.validate("policy.routing")?;
        let parent = circuit(project, owner)?;
        super::super::remap(owner, previous, &ids.normalize_wires(owner, parent)?)?;
        let before = counts(parent);
        let groups = self.selections(project, owner, aliases)?;
        let limits = &self.policy.subcircuits;
        let automatic = self.groups.is_none();
        let component_limit = limits
            .max_components_per_sheet
            .or(automatic.then_some(AUTO_COMPONENTS));
        let port_limit = limits
            .max_external_ports
            .or(automatic.then_some(AUTO_PORTS));
        let routing = &self.policy.routing;
        let mut extracted = Vec::new();
        // Every proposed partition is cut from the same pre-routing topology.
        let original = result
            .planning
            .then(|| project.circuit(owner).unwrap().circuit.clone());
        let mut chosen = BTreeSet::new();
        for (group_index, group) in groups.into_iter().enumerate() {
            aliases.prefix = format!("groups[{group_index}].");
            if let Some(source) = &original {
                circuit(project, owner)?.clone_from(source);
            }
            let spec = Spec {
                scope: self.scope.clone(),
                components: group.components,
                name: group.name,
                alias: group.alias,
                instance_alias: group.instance_alias,
                boundaries: group.boundaries,
                appearance: group.appearance,
                position: group.position,
                policy: routing.clone(),
                routing: self.routing,
            };
            let mut step = Change {
                checks: vec![],
                planning: result.planning,
                value: json!({}),
                fixed_parents: BTreeSet::new(),
                routed: BTreeMap::new(),
            };
            let group_error = |mut e: Error| {
                e.details["group_index"] = group_index.into();
                let path = e.details["field_path"].as_str().unwrap_or("");
                if !path.starts_with("groups[") && !path.starts_with("policy.") {
                    e.details["field_path"] = format!("groups[{group_index}].{path}").into();
                }
                e
            };
            let plan = spec
                .prepare(project, aliases, ids, &mut step, previous)
                .map_err(group_error)?;
            let child = plan.child;
            let ports = plan.links.len();
            let count = circuit(project, child)?.components.len();
            if port_limit.is_some_and(|n| ports > n as usize)
                || component_limit.is_some_and(|n| count > n as usize)
            {
                return Err(invalid(format!(
                    "{} exceeds the component or external port budget.",
                    spec.name
                )));
            }
            if circuit(project, child)?.appearance.is_none() {
                let layout = Layout::labeled(child);
                let mut package = json!({});
                layout
                    .target
                    .apply(project, aliases, Some(&layout), &mut package)
                    .map_err(group_error)?;
                if result.planning {
                    step.value["recipe"] = package["recipe"].take();
                }
            }
            plan.finish(project, aliases, ids, &mut step)
                .map_err(group_error)?;
            if result.planning {
                chosen.extend(
                    step.value["candidate_ids"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(Value::as_u64),
                );
                step.value["budget"]["component_limit"] = json!(component_limit);
                step.value["budget"]["port_limit"] = json!(port_limit);
                step.value["name"] = spec.name.into();
                step.value.as_object_mut().unwrap().remove("exclusions");
                extracted.push(step.value);
                continue;
            }
            extracted.push(json!({"circuit_id":child,"name":spec.name,"component_count":spec.components.len(),"port_count":ports,
                "boundary_pins":step.value["boundary_pins"],"slots":step.value["slots"],"symbol":step.value["symbol"],"generated_components":count-spec.components.len(),"moved_components":step.value["moved_components"].take(),
                "routing":step.value["routing"],"instance_id":step.value["instance_id"],"position":step.value["position"]}));
        }
        aliases.prefix.clear();
        if let Some(source) = original {
            result.value["exclusions"]=source.components.iter().filter(|p|!chosen.contains(&p.id)).map(|p|
                json!({"id":p.id,"reason":if !automatic {"not_selected"} else if internal(p.kind) {"no_fitting_cluster"} else {"ineligible"},"kind":p.kind.name()})).collect();
            result.value["circuit"] = owner.into();
            result.value["extracted"] = extracted.into();
            return Ok(());
        }
        let parent = circuit(project, owner)?;
        super::super::remap(owner, previous, &ids.normalize_wires(owner, parent)?)?;
        result.value["circuit"] = owner.into();
        result.value["before"] = before;
        result.value["after"] = counts(parent);
        result.value["extracted"] = extracted.into();
        Ok(())
    }
}

fn internal(kind: Kind) -> bool {
    // A plugin can own interactive graphics without declaring a host kind.
    !matches!(
        kind,
        Kind::Pin
            | Kind::Button
            | Kind::Clock
            | Kind::Switch
            | Kind::DipSwitch
            | Kind::Led
            | Kind::HexDisplay
            | Kind::Probe
            | Kind::Text
            | Kind::Tunnel
            | Kind::Plugin
            | Kind::Slider
            | Kind::Joystick
            | Kind::Keyboard
            | Kind::Tty
            | Kind::SevenSegment
            | Kind::RgbLed
            | Kind::DotMatrix
    )
}

/// Grow a connected region from the lowest remaining ID. Favor shared
/// low-fanout nets over global buses. Count each cut net once, including
/// contacts to ineligible parts, and reserve one child Pin per cut.
fn clusters(c: &Circuit, limit: usize, max_ports: usize) -> Vec<Vec<Id>> {
    let topology = c.connectivity();
    let mut remaining: BTreeSet<_> = c
        .components
        .iter()
        .filter(|p| internal(p.kind))
        .map(|p| p.id)
        .collect();
    let mut members = vec![BTreeSet::new(); topology.net_count];
    let mut incident = BTreeMap::<Id, BTreeSet<usize>>::new();
    for t in topology.terminals {
        members[t.net].insert(t.component.id);
        incident.entry(t.component.id).or_default().insert(t.net);
    }
    // Sparse edges between successive members keep high fanout linear.
    let mut edges = BTreeMap::<Id, Vec<(Id, usize)>>::new();
    for net in &members {
        let logic: Vec<_> = net.intersection(&remaining).copied().collect();
        for pair in logic.windows(2) {
            let weight = 1 + 1024 / net.len();
            edges.entry(pair[0]).or_default().push((pair[1], weight));
            edges.entry(pair[1]).or_default().push((pair[0], weight));
        }
    }
    let mut groups = Vec::new();
    while let Some(&seed) = remaining.first() {
        let mut frontier = BTreeSet::from([(Reverse(0usize), seed)]);
        let mut weights = BTreeMap::<Id, usize>::new();
        let mut inside = BTreeMap::<usize, usize>::new();
        let mut group = Vec::new();
        let mut ports = 0;
        let mut best = 0;
        while let Some((_, id)) = frontier.pop_first() {
            remaining.remove(&id);
            group.push(id);
            for &net in incident.get(&id).into_iter().flatten() {
                let count = inside.entry(net).or_default();
                if *count == 0 {
                    ports += 1;
                }
                *count += 1;
                if *count == members[net].len() {
                    ports -= 1;
                }
            }
            if ports <= max_ports && group.len() + ports <= limit {
                best = group.len();
            }
            if group.len() >= limit {
                break;
            }
            for &(next, weight) in edges.get(&id).into_iter().flatten() {
                if remaining.contains(&next) {
                    let score = weights.entry(next).or_default();
                    frontier.remove(&(Reverse(*score), next));
                    *score += weight;
                    frontier.insert((Reverse(*score), next));
                }
            }
        }
        if best >= 2 {
            remaining.extend(group.drain(best..));
            groups.push(group);
        } else {
            // A seed with too many cut signals need not disqualify its
            // neighbors. Retire only this seed and try the remainder.
            remaining.extend(group.into_iter().skip(1));
        }
    }
    groups
}
