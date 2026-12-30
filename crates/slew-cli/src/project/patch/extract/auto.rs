//! Inference is a review step. Group membership in a mutation is always explicit.
use super::*;
use crate::policy::AuthoringPolicy;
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
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    appearance: Option<Package>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    eligibility: Option<Eligibility>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) approval: Option<Approval>,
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
pub(super) struct Group {
    pub(super) name: String,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) boundaries: Option<Vec<Choice>>,
    pub(super) appearance: Package,
    pub(super) components: Vec<Reference>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) alias: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) instance_alias: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) position: Option<[i32; 2]>,
}

#[derive(Default, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Eligibility {
    include_kinds: Vec<String>,
    exclude_kinds: Vec<String>,
    include: Vec<Reference>,
    exclude: Vec<Reference>,
}
#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub components: usize,
    pub ports: usize,
}

impl Limits {
    pub fn check(self, c: &Circuit, stage: &str) -> Result<()> {
        let ports = c.components.iter().filter(|p| p.kind == Kind::Pin).count();
        if c.components.len() > self.components || ports > self.ports {
            let mut e = super::super::field_error(
                "policy.subcircuits",
                "Child exceeds the component or external port budget.",
            );
            e.details["stage"] = stage.into();
            e.details["actual"] = json!({"components":c.components.len(),"external_ports":ports});
            e.details["limits"] = self.value();
            return Err(e);
        }
        Ok(())
    }
    fn value(self) -> Value {
        json!({"max_components_per_sheet":self.components,"max_external_ports":self.ports})
    }
}
impl AutoPartition {
    pub(in crate::project::patch) fn approval(&self) -> Option<&Approval> {
        self.approval.as_ref()
    }
    pub(in crate::project::patch) fn apply(
        &self,
        project: &mut Project,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        result: &mut Change,
        previous: &mut [Change],
        remaining: &mut usize,
    ) -> Result<()> {
        let owner = self.scope.required(project, aliases)?;
        self.policy.routing.validate("policy.routing")?;
        let policy = &self.policy.subcircuits;
        let limits = (policy.auto_subcircuits
            || policy.max_components_per_sheet.is_some()
            || policy.max_external_ports.is_some())
        .then(|| Limits {
            components: policy.max_components_per_sheet.unwrap_or(128) as usize,
            ports: policy.max_external_ports.unwrap_or(32) as usize,
        });
        let c = circuit(project, owner)?;
        super::super::remap(owner, previous, &ids.normalize_wires(owner, c)?)?;
        let topology = project.circuit(owner).unwrap().circuit.connectivity();
        let mut inference = Value::Null;
        let mut reasons = BTreeMap::new();
        let inferred;
        let groups = if let Some(groups) = &self.groups {
            if groups.is_empty() {
                return Err(invalid("Select at least one group."));
            }
            if self.eligibility.is_some() || self.appearance.is_some() || self.name_prefix.is_some()
            {
                return Err(invalid(
                    "Eligibility, top-level appearance and name_prefix apply only to inference.",
                ));
            }
            groups
        } else {
            if !result.planning {
                return Err(invalid(
                    "Use project_plan for inference, then replay resolved_op or provide explicit groups.",
                ));
            }
            let limits = limits.ok_or_else(|| {
                invalid("Enable auto_subcircuits or specify a sheet or port limit.")
            })?;
            let appearance = self.appearance.as_ref().ok_or_else(|| {
                super::super::field_error(
                    "appearance",
                    "Choose an explicit package or default interface for inferred groups.",
                )
            })?;
            let prefix = self.name_prefix.as_deref().unwrap_or("Block");
            if prefix.trim().is_empty() {
                return Err(invalid("Use a nonempty name prefix."));
            }
            let eligible = self
                .eligibility
                .as_ref()
                .unwrap_or(&Eligibility::default())
                .resolve(project, owner, aliases, &mut reasons)?;
            let mut suffix = 1;
            inferred = clusters(&topology, eligible, limits, &mut inference)?
                .into_iter()
                .map(|ids| {
                    let name = loop {
                        let name = format!("{prefix}_{suffix}");
                        suffix += 1;
                        if project.named(&name).is_none() {
                            break name;
                        }
                    };
                    Group {
                        name,
                        components: ids.into_iter().map(Reference::Id).collect(),
                        alias: None,
                        instance_alias: None,
                        boundaries: None,
                        appearance: appearance.clone(),
                        position: None,
                    }
                })
                .collect::<Vec<_>>();
            &inferred
        };
        let plan = Selection::new(
            project, owner, aliases, &topology, groups, true, remaining, reasons,
        )?;
        let config = Config {
            owner,
            grouped: true,
            limits,
            policy: &self.policy.routing,
            routing: self.routing,
        };
        config.execute(project, groups, plan, aliases, ids, result, previous)?;
        result.value["limits"] = json!(limits.map(Limits::value));
        if !inference.is_null() {
            result.value["inference"] = inference;
        }
        Ok(())
    }
}

impl Eligibility {
    fn resolve(
        &self,
        project: &Project,
        owner: Id,
        aliases: &Aliases,
        reasons: &mut BTreeMap<Id, &'static str>,
    ) -> Result<BTreeSet<Id>> {
        let mut includes = BTreeSet::new();
        let mut excludes = BTreeSet::new();
        let mut kinds_in = BTreeSet::new();
        let mut kinds_out = BTreeSet::new();
        for (name, items, kinds, ids, names) in [
            (
                "include",
                &self.include,
                &self.include_kinds,
                &mut includes,
                &mut kinds_in,
            ),
            (
                "exclude",
                &self.exclude,
                &self.exclude_kinds,
                &mut excludes,
                &mut kinds_out,
            ),
        ] {
            for (i, r) in items.iter().enumerate() {
                let (_, id) =
                    r.resolve_in(project, AgentIdKind::Component, Some(owner), aliases)?;
                aliases.resolved(
                    owner,
                    id,
                    super::super::Role::Constraint,
                    &format!("eligibility.{name}[{i}]"),
                );
                if !ids.insert(id) {
                    return Err(invalid("Repeated eligibility selector."));
                }
            }
            for kind in kinds {
                let kind = crate::project::catalog::kind_name(kind)
                    .ok_or_else(|| invalid(format!("Unknown eligibility kind {kind}.")))?;
                if !names.insert(kind) {
                    return Err(invalid("Repeated eligibility kind."));
                }
            }
        }
        if kinds_in.contains(Kind::Pin.name()) || !kinds_in.is_disjoint(&kinds_out) {
            return Err(invalid(
                "Cannot include interface Pins or both include and exclude a kind.",
            ));
        }
        let mut eligible = BTreeSet::new();
        for p in &project.circuit(owner).unwrap().circuit.components {
            let include = includes.contains(&p.id) || kinds_in.contains(p.kind.name());
            let exclude = excludes.contains(&p.id) || kinds_out.contains(p.kind.name());
            if include && (exclude || p.kind == Kind::Pin) {
                return Err(invalid(
                    "Conflicting eligibility selectors or forbidden Pin inclusion.",
                ));
            }
            let reason = if p.kind == Kind::Pin {
                "interface"
            } else if exclude {
                "excluded"
            } else if p.kind.is_annotation() {
                "explicit_group_required"
            } else if impact(p.kind).is_none() || include {
                eligible.insert(p.id);
                "no_fitting_cluster"
            } else {
                "safe_defaults"
            };
            reasons.insert(p.id, reason);
        }
        Ok(eligible)
    }
}

// These moves change the path to a control, display, or sheet-local object.
// A plugin can own interactive graphics without declaring a host kind.
pub(super) fn impact(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Button
        | Kind::ResetPulse
        | Kind::Clock
        | Kind::Switch
        | Kind::DipSwitch
        | Kind::Slider
        | Kind::Joystick
        | Kind::Keyboard => "control_in_child",
        Kind::Led
        | Kind::LedBar
        | Kind::Breakpoint
        | Kind::HexDisplay
        | Kind::Probe
        | Kind::Tty
        | Kind::SevenSegment
        | Kind::RgbLed
        | Kind::DotMatrix => "display_in_child",
        Kind::Text | Kind::Frame | Kind::Callout => "annotation_in_child",
        Kind::Tunnel => "tunnel_scope_changed",
        Kind::Plugin => "plugin_ui_in_child",
        _ => return None,
    })
}

/// Grow a connected region from the lowest remaining ID. Favor shared
/// low-fanout nets over global buses. Count each cut net once, including
/// contacts to ineligible parts, and reserve one child Pin per cut.
fn clusters(
    topology: &slew_core::Connectivity<'_>,
    mut remaining: BTreeSet<Id>,
    limits: Limits,
    report: &mut Value,
) -> Result<Vec<Vec<Id>>> {
    let limit = limits.components;
    let max_ports = limits.ports;
    let mut attempts = Vec::new();
    let mut edges_report = vec![];
    let mut work = 0;
    let mut members = vec![BTreeSet::new(); topology.net_count];
    let mut incident = BTreeMap::<Id, BTreeSet<usize>>::new();
    for t in &topology.terminals {
        members[t.net].insert(t.component.id);
        incident.entry(t.component.id).or_default().insert(t.net);
    }
    // Sparse edges between successive members keep high fanout linear.
    let mut edges = BTreeMap::<Id, Vec<(Id, usize)>>::new();
    for (n, net) in members.iter().enumerate() {
        let logic: Vec<_> = net.intersection(&remaining).copied().collect();
        for pair in logic.windows(2) {
            let weight = 1 + 1024 / net.len();
            edges_report.push(json!({"net":n,"from":pair[0],"to":pair[1],"weight":weight}));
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
        let mut candidates = vec![];
        while let Some((Reverse(score), id)) = frontier.pop_first() {
            work += 1;
            crate::project::journal::bound(work, "partition_candidates")?;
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
            let mut failed = vec![];
            if ports > max_ports {
                failed.push("max_external_ports");
            }
            if group.len() + ports > limit {
                failed.push("max_components_per_sheet");
            }
            candidates.push(json!({"id":id,"score":score,"external_ports":ports,"components":group.len()+ports,"failed_budgets":failed}));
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
        attempts
            .push(json!({"seed":seed,"candidates":candidates,"selected":if best>=2{best}else{0}}));
        if best >= 2 {
            remaining.extend(group.drain(best..));
            groups.push(group);
        } else {
            // A seed with too many cut signals need not disqualify its
            // neighbors. Retire only this seed and try the remainder.
            remaining.extend(group.into_iter().skip(1));
        }
    }
    *report = json!({"weights":edges_report,"attempts":attempts});
    Ok(groups)
}
