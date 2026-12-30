//! Capture logical nets before moving any terminal. Only generated segments
//! are normalized here, so even a noncanonical frozen wire keeps its identity.
use super::*;
use crate::project::{
    edit, geometry,
    journal::{self, Role},
    patch::{Change, axes::Axes, field_error, remap},
    reference, wire_summary,
};
use slew_core::{Circuit, Facing, Kind, Point, WireIndex};
use std::collections::{BTreeMap, BTreeSet};

// Keep the nested component spelling local to the two selective operations.
#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum SelectedEndpoint {
    Direct(Endpoint),
    Component { component: ComponentKey, port: Port },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum ComponentKey {
    Local(Id),
    Selector(Target),
}

impl SelectedEndpoint {
    fn resolve(&self, project: &Project, owner: Id, aliases: &Aliases) -> Result<PortKey> {
        match self {
            Self::Direct(endpoint) => endpoint.resolve(project, owner, aliases),
            Self::Component { component, port } => {
                let target = match component {
                    ComponentKey::Local(id) => &Target::Id(*id),
                    ComponentKey::Selector(selector) => selector,
                };
                port.resolve(target.component(project, owner, aliases, false)?)
            }
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct Selection {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    circuit_agent_id: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    endpoints: Option<Vec<SelectedEndpoint>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    components: Option<Vec<Reference>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Disconnect {
    #[serde(flatten)]
    scope: Scope,
    #[serde(flatten)]
    selection: Selection,
    #[serde(default)]
    remove_tunnels: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Reroute {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    forbid_dangling: Option<bool>,
    #[serde(flatten)]
    avoidance: RouteOptions,
    #[serde(flatten)]
    scope: Scope,
    #[serde(flatten)]
    selection: Selection,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    moves: Option<Vec<Move>>,
    #[serde(default)]
    replace_tunnels: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    net_overrides: Vec<Override>,
    #[serde(default)]
    policy: RoutingPolicy,
    #[serde(default)]
    order: Order,
    #[serde(default)]
    explain: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Move {
    target: Reference,
    position: Value,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    facing: Option<Facing>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    appearance: Option<slew_core::SplitAppearance>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    label_facing: Option<Facing>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    top_right: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    branch_permutation: Option<Vec<u8>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Override {
    endpoint: Endpoint,
    #[serde(flatten)]
    controls: Controls,
    #[serde(flatten)]
    guide: GuideOptions,
    #[serde(default)]
    style: Style,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    name: Option<String>,
}

type PortKey = (Id, usize);

#[derive(Default)]
struct Captured {
    endpoints: Vec<Endpoint>,
    tunnels: Vec<Endpoint>,
    wires: Vec<Id>,
}

struct Snapshot {
    owner: Id,
    ports: BTreeMap<PortKey, usize>,
    order: Vec<usize>,
    nets: BTreeMap<usize, Captured>,
    moves: Vec<Id>,
}

fn component(
    project: &Project,
    owner: Id,
    aliases: &Aliases,
    target: &Reference,
    path: &str,
) -> Result<Id> {
    let (_, id) = target
        .resolve_in(project, AgentIdKind::Component, Some(owner), aliases)
        .map_err(|mut e| {
            e.details["field_path"] = path.into();
            e.details["selector"] = json!(target);
            e.details["circuit"] = owner.into();
            e
        })?;
    aliases.resolved(owner, id, Role::Read, path);
    Ok(id)
}

impl Selection {
    fn capture(
        &self,
        scope: &Scope,
        project: &mut Project,
        aliases: &Aliases,
        ids: &mut BatchIds,
        previous: &mut [Change],
        moves: Option<&[Move]>,
    ) -> Result<Snapshot> {
        let owner = if let Some(tag) = &self.circuit_agent_id {
            if scope.resolve(project, aliases)?.is_some() {
                return Err(field_error(
                    "circuit_agent_id",
                    "Supply one circuit selector.",
                ));
            }
            reference::by_agent_id(project, AgentIdKind::Circuit, tag)?.1
        } else {
            scope.required(project, aliases)?
        };
        for (field, empty) in [
            (
                "endpoints",
                self.endpoints.as_ref().is_some_and(Vec::is_empty),
            ),
            (
                "components",
                self.components.as_ref().is_some_and(Vec::is_empty),
            ),
            ("moves", moves.is_some_and(<[_]>::is_empty)),
        ] {
            if empty {
                return Err(field_error(
                    field,
                    "Omit this list or supply at least one entry.",
                ));
            }
        }
        let c = circuit(project, owner)?;
        // A prefix router may have created provisional, untagged segments.
        if c.wires
            .iter()
            .any(|w| !c.agent_ids.items.contains_key(&w.id))
        {
            remap(owner, previous, &ids.normalize_wires(owner, c)?)?;
        }
        let c = &project.circuit(owner).unwrap().circuit;
        let topology = c.connectivity();
        let ports: BTreeMap<_, _> = topology
            .terminals
            .iter()
            .map(|t| ((t.component.id, t.index), t.net))
            .collect();
        let mut order = Vec::new();
        let mut nets = BTreeMap::new();
        let mut select = |net| {
            nets.entry(net).or_insert_with(|| {
                order.push(net);
                Captured::default()
            });
        };
        for (i, endpoint) in self.endpoints.iter().flatten().enumerate() {
            let port = endpoint
                .resolve(project, owner, aliases)
                .map_err(|e| endpoint_error(e, i, owner))?;
            aliases.resolved(owner, port.0, Role::Read, &format!("endpoints[{i}]"));
            select(ports[&port]);
        }
        let mut select_component = |id| {
            for (_, &net) in ports.range((id, 0)..=(id, usize::MAX)) {
                select(net);
            }
        };
        for (i, target) in self.components.iter().flatten().enumerate() {
            select_component(component(
                project,
                owner,
                aliases,
                target,
                &format!("components[{i}]"),
            )?);
        }
        let mut moved = Vec::new();
        let mut seen = BTreeSet::new();
        for (i, entry) in moves.unwrap_or_default().iter().enumerate() {
            let path = format!("moves[{i}].target");
            let id = component(project, owner, aliases, &entry.target, &path)?;
            if !seen.insert(id) {
                return Err(field_error(&path, "Move each component at most once."));
            }
            moved.push(id);
            // Always include every port of every moved component. An additional
            // selector cannot leave another of its wires behind.
            select_component(id);
        }
        if nets.is_empty() && moved.is_empty() {
            return Err(field_error(
                "endpoints",
                "Select at least one terminal or component with ports.",
            ));
        }
        let mut count = 0;
        for t in topology.terminals {
            if let Some(net) = nets.get_mut(&t.net) {
                count += 1;
                journal::bound(count, "affected_nets")?;
                let endpoint = Endpoint::local((t.component.id, t.index));
                if t.component.kind == Kind::Tunnel {
                    net.tunnels.push(endpoint);
                } else {
                    net.endpoints.push(endpoint);
                }
            }
        }
        for (w, net) in c.wires.iter().zip(topology.wire_nets) {
            if let Some(selected) = nets.get_mut(&net) {
                selected.wires.push(w.id);
            }
        }
        Ok(Snapshot {
            owner,
            ports,
            order,
            nets,
            moves: moved,
        })
    }
}

impl Snapshot {
    fn strip(&self, c: &mut Circuit, ids: &mut BatchIds, change: &mut Value, remove: bool) {
        let owner = self.owner;
        let mut retired = BTreeSet::new();
        let mut wires = Vec::new();
        let mut tunnels = Vec::new();
        let mut abutting = BTreeMap::<(usize, Point), Vec<Endpoint>>::new();
        change["circuit"] = owner.into();
        change["affected_nets"] = self.order.iter().map(|n| {
            let net = &self.nets[n];
            retired.extend(&net.wires);
            json!({"net_id":n, "endpoints":net.endpoints, "tunnels":net.tunnels, "wire_ids":net.wires})
        }).collect();
        for w in &c.wires {
            if retired.contains(&w.id) {
                wires.push(wire_summary(w, &c.agent_ids));
                ids.journal.retire(owner, w.id, None, "removed_wires");
            }
        }
        for part in &c.components {
            for (i, at) in part.ports().into_iter().enumerate() {
                let net = self.ports[&(part.id, i)];
                if !self.nets.contains_key(&net) {
                    continue;
                }
                ids.journal
                    .record(owner, part.id, Role::Read, "affected_nets", false);
                if remove && part.kind == Kind::Tunnel {
                    retired.insert(part.id);
                    tunnels.push(json!({"id":part.id,"agent_id":AgentIdKind::Component.encode(c.agent_ids.items[&part.id]),
                        "circuit":owner,"position":point(part.position),"bits":part.bits,"label":part.label}));
                    ids.journal.retire(owner, part.id, None, "removed_tunnels");
                } else if change["op"] == "disconnect_net" {
                    abutting
                        .entry((net, at))
                        .or_default()
                        .push(Endpoint::local((part.id, i)));
                }
            }
        }
        c.remove(&retired);
        change["removed_wires"] = wires.into();
        change["removed_tunnels"] = tunnels.into();
        if change["op"] == "disconnect_net" {
            change["retained_abutments"] = abutting.into_iter()
                .filter(|(_,ports)| ports.len() > 1)
                .map(|((net,at),ports)| json!({"net_id":net,"position":point(at),"endpoints":ports})).collect();
        }
    }

    fn replay(&self, change: &mut Change) {
        if change.planning {
            let fields = change.value.as_object_mut().unwrap();
            for field in ["owner_agent_id", "circuit_agent_id", "circuit_alias"] {
                fields.remove(field);
            }
            change.value["circuit"] = self.owner.into();
            change.resolved = Some(change.value.clone());
        }
    }
}

impl Disconnect {
    pub(in crate::project::patch) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        ids: &mut BatchIds,
        change: &mut Change,
        previous: &mut [Change],
    ) -> Result<()> {
        let mut snapshot =
            self.selection
                .capture(&self.scope, project, aliases, ids, previous, None)?;
        snapshot.order.sort_unstable();
        snapshot.replay(change);
        snapshot.strip(
            circuit(project, snapshot.owner)?,
            ids,
            &mut change.value,
            self.remove_tunnels,
        );
        Ok(())
    }
}

impl Reroute {
    fn placements(
        &self,
        snapshot: &Snapshot,
        project: &Project,
        aliases: &Aliases,
    ) -> Result<Vec<(Component, Value)>> {
        let owner = snapshot.owner;
        let c = &project.circuit(owner).unwrap().circuit;
        let mut placements = Vec::new();
        for (i, (&id, entry)) in snapshot
            .moves
            .iter()
            .zip(self.moves.iter().flatten())
            .enumerate()
        {
            let old = c.component(id).unwrap();
            if self.replace_tunnels && old.kind == Kind::Tunnel {
                return Err(field_error(
                    &format!("moves[{i}].target"),
                    "Cannot move a tunnel selected for removal.",
                ));
            }
            let mut part = old.clone();
            if let Some(facing) = entry.facing {
                if !part.kind.rotatable() {
                    return Err(field_error(
                        &format!("moves[{i}].facing"),
                        "Component has no writable facing.",
                    ));
                }
                part.facing = facing;
            }
            let mut properties = serde_json::Map::new();
            for (key, value) in [
                ("appearance", json!(entry.appearance)),
                ("label_facing", json!(entry.label_facing)),
                ("top_right", json!(entry.top_right)),
            ] {
                if !value.is_null() {
                    properties.insert(key.into(), value);
                }
            }
            if !properties.is_empty() {
                edit::apply(&mut part, &properties)?;
            }
            if let Some(perm) = &entry.branch_permutation {
                let count = part.splitter.fanout;
                if part.kind != Kind::Splitter
                    || perm.len() != usize::from(count)
                    || !perm
                        .iter()
                        .copied()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .eq(0..count)
                {
                    return Err(field_error(
                        &format!("moves[{i}].branch_permutation"),
                        "Supply the new zero-based index of every Splitter branch exactly once.",
                    ));
                }
                for bit in part.splitter.mapping[..usize::from(part.bits)]
                    .iter_mut()
                    .flatten()
                {
                    *bit = perm[usize::from(*bit)];
                }
            }
            // Every reference sees the same original sheet. Self attachments
            // use the new facing, even when two components exchange places.
            let mut axes = Axes::new(project, owner, aliases);
            let path = format!("moves[{i}].position");
            part.position = axes.point(&entry.position, Some(&part), &path)?;
            edit::validate_component(&part, project).map_err(|mut e| {
                e.details["field_path"] = path.into();
                e
            })?;
            let mut item = json!({"id":id, "circuit":owner, "agent_id":AgentIdKind::Component.encode(c.agent_ids.items[&id]),
                "previous_position":point(old.position),"previous_facing":old.facing,
                "position":point(part.position),"facing":part.facing});
            geometry::orientation(&part, &mut item);
            axes.record(&mut item);
            geometry::placed(&part, &mut item);
            placements.push((part, item));
        }
        Ok(placements)
    }

    fn overrides<'a>(
        &'a self,
        snapshot: &Snapshot,
        project: &Project,
        aliases: &Aliases,
    ) -> Result<BTreeMap<usize, (usize, &'a Override)>> {
        let mut overrides = BTreeMap::new();
        for (i, spec) in self.net_overrides.iter().enumerate() {
            let path = format!("net_overrides[{i}].endpoint");
            let port = spec
                .endpoint
                .resolve(project, snapshot.owner, aliases)
                .map_err(|mut e| {
                    e.details["field_path"] = path.clone().into();
                    e
                })?;
            aliases.resolved(snapshot.owner, port.0, Role::Constraint, &path);
            let net = snapshot.ports[&port];
            if !snapshot
                .nets
                .get(&net)
                .is_some_and(|n| n.endpoints.len() >= 2)
            {
                return Err(field_error(
                    &path,
                    "Override a selected net with at least two non-tunnel terminals.",
                ));
            }
            if overrides.insert(net, (i, spec)).is_some() {
                return Err(field_error(&path, "Override each net at most once."));
            }
        }
        Ok(overrides)
    }

    pub(in crate::project::patch) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        ids: &mut BatchIds,
        change: &mut Change,
        previous: &mut [Change],
    ) -> Result<bool> {
        let mut snapshot = self.selection.capture(
            &self.scope,
            project,
            aliases,
            ids,
            previous,
            self.moves.as_deref(),
        )?;
        let owner = snapshot.owner;
        let placements = self.placements(&snapshot, project, aliases)?;
        let overrides = self.overrides(&snapshot, project, aliases)?;
        snapshot.replay(change);
        let c = circuit(project, owner)?;
        let mut before = dangling::Before::capture(c, owner, ids)?;
        snapshot.strip(c, ids, &mut change.value, self.replace_tunnels);
        let mut moved = vec![];
        let mut pin_edit = false;
        for (i, (part, item)) in placements.into_iter().enumerate() {
            let old = c.components.iter_mut().find(|p| p.id == part.id).unwrap();
            // Overrides and affected_nets refer to the original topology.
            // Move both the bit groups and their captured contacts together.
            if let Some(perm) = &self.moves.as_ref().unwrap()[i].branch_permutation {
                let nets: Vec<_> = (1..=perm.len())
                    .map(|p| snapshot.ports[&(part.id, p)])
                    .collect();
                for (new, net) in perm.iter().zip(nets) {
                    snapshot.ports.insert((part.id, usize::from(*new) + 1), net);
                }
                for net in snapshot.nets.values_mut() {
                    for ep in &mut net.endpoints {
                        if let (Target::Id(id), Port::Index(port)) = (&ep.target, &mut ep.port)
                            && *id == part.id
                            && *port > 0
                        {
                            *port = u64::from(perm[*port as usize - 1]) + 1;
                        }
                    }
                }
            }
            for (field, changed) in [
                (
                    "appearance",
                    old.splitter.appearance != part.splitter.appearance,
                ),
                (
                    "branch_permutation",
                    old.splitter.mapping != part.splitter.mapping,
                ),
                (
                    "label_facing",
                    old.label_facing != part.label_facing || old.label_center != part.label_center,
                ),
                ("top_right", old.plexing.top_right != part.plexing.top_right),
                ("position", old.position != part.position),
                ("facing", old.facing != part.facing),
                ("ports", old.ports() != part.ports()),
            ] {
                if changed {
                    ids.journal.record(
                        owner,
                        part.id,
                        Role::Write,
                        &format!("moves[{i}].{field}"),
                        true,
                    );
                }
            }
            pin_edit |= part.kind == Kind::Pin;
            *old = part;
            moved.push(item);
        }
        change.value["moved_components"] = moved.into();
        snapshot.check_placement(c)?;
        let frozen = c.wires.len();
        before.frozen = frozen;
        let (routed, skipped): (Vec<_>, Vec<_>) = snapshot
            .order
            .iter()
            .copied()
            .partition(|n| snapshot.nets[n].endpoints.len() >= 2);
        let guide = GuideOptions::default();
        let controls = Controls::default();
        let inputs = routed
            .iter()
            .map(|n| {
                let net = &snapshot.nets[n];
                let mut endpoints: Vec<_> = net.endpoints.iter().collect();
                if !self.replace_tunnels {
                    endpoints.extend(&net.tunnels);
                }
                let spec = overrides.get(n).map(|(_, spec)| *spec);
                Input {
                    endpoints,
                    guide: spec.map_or(&guide, |s| &s.guide),
                    controls: spec.map_or(&controls, |s| &s.controls),
                    style: spec.map_or(Style::Auto, |s| s.style),
                    name: spec.and_then(|s| s.name.as_deref()),
                    pair: false,
                    lane: None,
                }
            })
            .collect::<Vec<_>>();
        let mut policy = self.avoidance.resolve(self.policy.clone());
        if let Some(forbid) = self.forbid_dangling {
            policy.forbid_dangling = forbid;
        }
        apply_inputs(
            project,
            owner,
            aliases,
            ids,
            change,
            &policy,
            &inputs,
            Some(before),
            true,
            matches!(self.order, Order::Request),
            self.explain,
        )
        .map_err(|mut e| {
            if let Some(i) = e.details["net_index"].as_u64() {
                let n = routed[i as usize];
                e.details["net_id"] = n.into();
                if let Some((source, _)) = overrides.get(&n) {
                    override_path(&mut e, i as usize, *source);
                }
            }
            e
        })?;
        for check in &mut change.checks {
            if let Some(index) = check.index {
                check.override_index = overrides.get(&routed[index]).map(|(source, _)| *source);
            }
        }
        change.value["rerouted_nets"] = routed.len().into();
        change.value["skipped_nets"] = json!(skipped);
        for (i, n) in routed.iter().enumerate() {
            change.value["nets"][i]["net_id"] = (*n).into();
        }
        normalize_routes(
            owner,
            circuit(project, owner)?,
            frozen,
            ids,
            change,
            previous,
        )?;
        Ok(pin_edit)
    }
}

impl Snapshot {
    fn check_placement(&self, c: &Circuit) -> Result<()> {
        if self.moves.is_empty() {
            return Ok(());
        }
        let moved: BTreeMap<_, _> = self
            .moves
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, i))
            .collect();
        let blocked = |id, reason, components: Vec<Id>, wire: Option<Id>| {
            let mut e = Error::new(
                "placement_blocked",
                "The moved component would overlap an obstacle or short two nets.",
            );
            e.details = json!({"phase":"placement","circuit":self.owner,"reason":reason,
                "field_path": format!("moves[{}].position",moved[&id]),"component_ids":components,"wire_id":wire});
            e
        };
        let layout = c.layout_diagnostics();
        for pair in layout.overlapping_components {
            if let Some(id) = [pair.a, pair.b]
                .into_iter()
                .find(|id| moved.contains_key(id))
            {
                let mut e = blocked(id, "component_overlap", vec![pair.a, pair.b], None);
                e.details["bounds"] = json!([pair.bounds]);
                return Err(e);
            }
        }
        for hit in layout.wire_body_collisions {
            if moved.contains_key(&hit.component_id) {
                return Err(blocked(
                    hit.component_id,
                    "wire_body",
                    vec![hit.component_id],
                    Some(hit.wire_id),
                ));
            }
        }
        // Body diagnostics deliberately allow shared edges and a wire meeting
        // a port. Here either can silently join two formerly independent nets.
        let wires = WireIndex::new(&c.wires);
        let mut points = BTreeMap::new();
        for part in &c.components {
            let id = part.id;
            for (index, at) in part.ports().into_iter().enumerate() {
                let net = self.ports[&(id, index)];
                if moved.contains_key(&id) {
                    let mut wire = None;
                    wires.visit(at, |_, w| wire = Some(w.id));
                    if wire.is_some() {
                        return Err(blocked(id, "wire_contact", vec![id], wire));
                    }
                }
                if let Some((other, previous)) = points.insert(at, (id, net))
                    && previous != net
                {
                    let target = if moved.contains_key(&id) { id } else { other };
                    return Err(blocked(target, "port_contact", vec![id, other], None));
                }
            }
        }
        Ok(())
    }
}

// W3 appends untagged segments. A full-sheet normalization could merge
// unrelated collinear wires or split a previously frozen interior contact.
// Keep those wires out of the pass and compose their identity mapping back in.
fn normalize_routes(
    owner: Id,
    c: &mut Circuit,
    frozen: usize,
    ids: &mut BatchIds,
    change: &mut Change,
    previous: &mut [Change],
) -> Result<()> {
    if c.wires.len() == frozen {
        return Ok(());
    }
    let mut prefix = std::mem::take(&mut c.wires);
    c.wires = prefix.split_off(frozen);
    let tags = std::mem::take(&mut c.agent_ids);
    let mut report = c
        .normalize_with_evidence(ids.stops.entry(owner).or_default(), journal::LIMIT)
        .map_err(|context| journal::admission(context, "normalization"))?;
    c.agent_ids = tags;
    for w in &c.wires {
        let tag = ids.allocate(("wire_segment", owner, w.id, w.a.x, w.a.y, w.b.x, w.b.y));
        c.agent_ids.items.insert(w.id, tag);
    }
    ids.journal.normalized(owner, c, &report)?;
    report
        .mapped
        .extend(prefix.iter().map(|w| (w.id, BTreeSet::from([w.id]))));
    prefix.append(&mut c.wires);
    c.wires = prefix;
    ids.compose(owner, &report.mapped)?;
    remap(owner, previous, &report.mapped)?;
    remap(owner, std::slice::from_mut(change), &report.mapped)
}
