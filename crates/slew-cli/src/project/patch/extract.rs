//! Extract one selection on the disposable batch clone. Build the definition
//! first so a following symbol edit can choose the new instance's terminals.
mod auto;
mod cut;
pub use auto::AutoPartition;

use super::{
    Aliases, BatchIds, Change, Reference, Scope, check_limits, circuit,
    connect::{self, RouteFallback},
    invalid, point,
};
use crate::{Error, Result, project::point as coords};
use cut::{Partition, Port};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{AgentIdKind, Circuit, Component, Facing, Id, Kind, Point, Project};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(flatten)]
    scope: Scope,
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
    name: String,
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
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    intent: Option<crate::policy::Intent>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    policy: Option<crate::policy::RoutingPolicy>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    fallback: Option<RouteFallback>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    endpoint: connect::Endpoint,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    label: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pin_at: Option<[i32; 2]>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    symbol_at: Option<[i32; 2]>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    bits: Option<u8>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    output: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    inside_guide: Option<Guide>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    outside_guide: Option<Guide>,
}

use slew_core::routing::RouteGuide as Guide;

struct Link {
    pin: Id,
    ports: Vec<Port>,
    guide: Option<Guide>,
    field: String,
}

pub(super) struct Reconnect {
    owner: Id,
    child: Id,
    instance_alias: Option<String>,
    position: Option<Point>,
    center: Point,
    fallback: RouteFallback,
    policy: Option<crate::policy::RoutingPolicy>,
    parent: Partition,
    links: Vec<Link>,
    explicit_symbol: Option<slew_core::Appearance>,
}

fn add(
    project: &mut Project,
    owner: Id,
    component: Component,
    ids: &mut BatchIds,
    item: &mut Value,
    path: &str,
) -> Result<Id> {
    slew_file::validate_component(&component, project).map_err(invalid)?;
    let c = circuit(project, owner)?;
    let id = c.add_component(component);
    ids.add_item(owner, c, AgentIdKind::Component, id, item, path);
    Ok(id)
}

impl Spec {
    fn selection(&self, project: &Project, owner: Id, aliases: &Aliases) -> Result<BTreeSet<Id>> {
        if self.components.is_empty() {
            return Err(invalid("Select at least one component to extract."));
        }
        let mut selected = BTreeSet::new();
        for (index, reference) in self.components.iter().enumerate() {
            let (_, id) =
                reference.resolve_in(project, AgentIdKind::Component, Some(owner), aliases)?;
            aliases.resolved(
                owner,
                id,
                super::Role::Read,
                &format!("components[{index}]"),
            );
            if !selected.insert(id) {
                return Err(invalid("Duplicate component in extraction."));
            }
            let part = project
                .circuit(owner)
                .unwrap()
                .circuit
                .component(id)
                .unwrap();
            if part.kind == Kind::Pin {
                return Err(invalid(
                    "Pins define the source interface and cannot be extracted.",
                ));
            }
        }
        Ok(selected)
    }

    pub(super) fn prepare(
        &self,
        project: &mut Project,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        result: &mut Change,
        previous: &mut [Change],
        policy: Option<&crate::policy::RoutingPolicy>,
    ) -> Result<Reconnect> {
        let owner = self.scope.required(project, aliases)?;
        if let Some(manual) = &self.policy {
            manual.validate_intent(self.intent, "policy")?;
        }
        let manual = self.policy.as_ref().filter(|p| p.strict(self.intent));
        if self.fallback == Some(RouteFallback::Tunnel)
            && manual.is_some_and(|p| p.preset == crate::policy::RoutingPreset::ZeroTunnel)
        {
            return Err(super::field_error(
                "policy.preset",
                "The zero_tunnel preset forbids tunnel fallback.",
            ));
        }
        // An explicit single-operation fallback selects the original per-leg router.
        let policy = policy.or(manual.filter(|_| self.fallback.is_none()));
        let fallback = self.fallback.unwrap_or_default();
        let change = &mut result.value;
        let position = self.position.map(point).transpose()?;
        if position.is_some_and(|p| p.x % 10 != 0 || p.y % 10 != 0) {
            let mut error =
                super::field_error("position", "Place the new instance on the 10-unit grid.");
            error.details["phase"] = "placement".into();
            error.details["reason"] = "off_grid".into();
            return Err(error);
        }
        let selected = self.selection(project, owner, aliases)?;
        let child = project.add(self.name.clone()).map_err(invalid)?;
        aliases.bind(self.alias.as_deref(), AgentIdKind::Circuit, child, child)?;
        let tag = ids.allocate(("extract", owner, child, &self.name, &selected));
        circuit(project, child)?.agent_ids.circuit = Some(tag);
        ids.journal.register(
            AgentIdKind::Circuit,
            child,
            child,
            tag,
            Some(&format!("{}new_circuit_id", aliases.prefix)),
        );
        change["circuit"] = owner.into();
        change["new_circuit_id"] = child.into();
        change["new_circuit_agent_id"] = AgentIdKind::Circuit.encode(tag).into();
        change["wires"] = json!([]);
        change["tunnels"] = json!([]);

        let c = circuit(project, owner)?;
        // Split at junctions before pruning. Keep earlier routing reports in sync.
        super::remap(owner, previous, &ids.normalize_wires(owner, c)?)?;
        let cut = cut::partition(c, &selected, result.planning)?;
        if result.planning {
            change["candidate_ids"] = json!(selected);
            change["exclusions"]=c.components.iter().filter(|p|!selected.contains(&p.id)).map(|p|
                json!({"id":p.id,"reason":if p.kind==Kind::Pin {"interface"} else {"not_selected"}})).collect();
        }
        let mut choices = BTreeMap::new();
        for (index, choice) in self.boundaries.iter().flatten().enumerate() {
            let path = format!("boundaries[{index}]");
            let port = choice
                .endpoint
                .resolve(project, owner, aliases)
                .map_err(|mut e| {
                    e.details["field_path"] = format!("{path}.endpoint").into();
                    e.details["selector"] = json!(choice.endpoint);
                    e
                })?;
            let field = if aliases.prefix.is_empty() {
                "endpoint"
            } else {
                "witness"
            };
            aliases.resolved(
                owner,
                port.0,
                super::Role::Constraint,
                &format!("{path}.{field}"),
            );
            let Some(net) = cut
                .child
                .get(&port)
                .or_else(|| cut.parent.get(&port))
                .filter(|n| cut.boundaries.iter().any(|b| b.net == **n))
            else {
                return Err(super::field_error(&path, "Endpoint is not on a cut net."));
            };
            if choices.insert(*net, (index, choice)).is_some() {
                return Err(super::field_error(&path, "Bind each cut net once."));
            }
        }
        let c = circuit(project, owner)?;
        let mut moving = vec![];
        let mut min = Point::new(i32::MAX, i32::MAX);
        let mut max = Point::new(i32::MIN, i32::MIN);
        for part in c.components.iter().filter(|p| selected.contains(&p.id)) {
            let (a, b) = part.grid_bounds();
            min = Point::new(min.x.min(a.x), min.y.min(a.y));
            max = Point::new(max.x.max(b.x), max.y.max(b.y));
            moving.push(part.clone());
        }
        let center = Point::new((min.x + max.x) / 2, (min.y + max.y) / 2);
        for &id in &cut.remove {
            if !selected.contains(&id) && !cut.internal.iter().any(|w| w.id == id) {
                ids.journal.retire(owner, id, None, "wires");
            }
        }
        c.remove(&cut.remove);
        // Include wire detours in the child margins. Translate by a whole grid
        // offset even when a component's visual bounds include odd padding.
        for p in cut.internal.iter().flat_map(|w| [w.a, w.b]) {
            min = Point::new(min.x.min(p.x), min.y.min(p.y));
            max.x = max.x.max(p.x);
        }
        let delta = Point::new(
            200 - 10 * min.x.div_euclid(10),
            80 - 10 * min.y.div_euclid(10),
        );
        let mut moved = Vec::new();
        let mut mapping = BTreeMap::new();
        for mut part in moving {
            let old = part.id;
            part.position = part.position + delta;
            point(coords(part.position))?;
            let mut item =
                json!({"circuit":child,"source_id":old,"position":coords(part.position)});
            mapping.insert(
                old,
                add(
                    project,
                    child,
                    part,
                    ids,
                    &mut item,
                    &format!("{}moved_components[{}].id", aliases.prefix, moved.len()),
                )?,
            );
            ids.journal
                .retire(owner, old, Some((child, mapping[&old])), "components");
            ids.moved.insert((owner, old), (child, mapping[&old]));
            moved.push(item);
        }
        change["moved_components"] = moved.into();
        let child_wires = result.routed.entry(child).or_default();
        for w in &cut.internal {
            let a = point(coords(w.a + delta))?;
            let b = point(coords(w.b + delta))?;
            child_wires.push(
                circuit(project, child)?
                    .add_wire(a, b)
                    .expect("translated wire"),
            );
        }

        ids.sync_wires(child, circuit(project, child)?);
        for (w, &id) in cut.internal.iter().zip(child_wires.iter()) {
            ids.journal.retire(owner, w.id, Some((child, id)), "wires");
        }
        let mut expected: Partition = cut
            .child
            .into_iter()
            .map(|((id, index), n)| ((mapping[&id], index), n))
            .collect();
        let mut pins = Vec::new();
        let mut links = Vec::new();
        let mut inside = Vec::new();
        let mut next_y = [80; 2];
        let mut slots = vec![];
        let mut labels = BTreeSet::new();
        let mut locations = BTreeSet::new();
        let mut proposals = vec![];
        for boundary in cut.boundaries {
            let choice = choices.get(&boundary.net).copied();
            let path = format!("boundaries[{}]", choice.map_or(pins.len(), |c| c.0));
            let choice = choice.map(|c| c.1);
            if choice.is_some_and(|c| {
                c.bits.is_some_and(|v| v != boundary.bits)
                    || c.output.is_some_and(|v| v != boundary.output)
            }) {
                return Err(super::field_error(
                    &path,
                    "Boundary direction or width differs from the cut.",
                ));
            }
            let inside_guide = choice.and_then(|c| c.inside_guide.clone());
            let outside_guide = choice.and_then(|c| c.outside_guide.clone());
            for (field, guide, ports) in [
                ("inside_guide", &inside_guide, &boundary.inside),
                ("outside_guide", &outside_guide, &boundary.outside),
            ] {
                if let Some(g) = guide {
                    if ports.len() > 63 {
                        return Err(super::field_error(
                            &path,
                            "A guided boundary accepts at most 63 contacts per side.",
                        ));
                    }
                    g.check(ports.len() + 1).map_err(|err| {
                        let mut e = connect::route_error(err, owner, ports, Some(g));
                        e.details["field_path"] = format!("{path}.{field}").into();
                        e
                    })?;
                }
            }
            let min_y = &mut next_y[usize::from(boundary.output)];
            let y = (*min_y).max((boundary.y + delta.y).div_euclid(10) * 10);
            *min_y = y + 60;
            let x = if boundary.output {
                (max.x + delta.x + 109).div_euclid(10) * 10
            } else {
                100
            };
            let [x, y] = choice.and_then(|c| c.pin_at).unwrap_or([x, y]);
            if x % 10 != 0 || y % 10 != 0 || !locations.insert((x, y)) {
                return Err(super::field_error(
                    &format!("{path}.pin_at"),
                    "Pin locations must be distinct grid points.",
                ));
            }
            let mut pin = Component::new(Kind::Pin, point([x, y])?);
            pin.bits = boundary.bits;
            pin.output = boundary.output;
            pin.facing = if pin.output {
                Facing::West
            } else {
                Facing::East
            };
            pin.label = choice
                .and_then(|c| c.label.clone())
                .unwrap_or(boundary.label);
            if pin.label.trim().is_empty() || !labels.insert(pin.label.clone()) {
                return Err(super::field_error(
                    &format!("{path}.label"),
                    "Choose a unique nonempty Pin label.",
                ));
            }
            let mut item = json!({"circuit":child,"label":pin.label,"output":pin.output,"bits":pin.bits,"position":[x,y]});
            let id = add(
                project,
                child,
                pin,
                ids,
                &mut item,
                &format!("{}boundary_pins[{}].id", aliases.prefix, pins.len()),
            )?;
            if let Some(slot) = choice.and_then(|c| c.symbol_at) {
                slots.push(json!({"pin":{"id":id},"position":slot}));
            }
            if result.planning {
                let endpoints = |ports: &[Port]| {
                    ports
                        .iter()
                        .map(|&(id, port)| json!({"id":id,"port":port}))
                        .collect::<Vec<_>>()
                };
                let inside = endpoints(&boundary.inside);
                proposals.push(json!({"net":boundary.net,"endpoint":inside[0],"inside":inside,"outside":endpoints(&boundary.outside),
                    "drivers":boundary.drivers,"bits":boundary.bits,"output":boundary.output,"pin":id,"label":item["label"],
                    "pin_at":[x,y],"inside_guide":inside_guide,"outside_guide":outside_guide}));
            }
            pins.push(item);
            expected.insert((id, 0), boundary.net);
            links.push(Link {
                pin: id,
                ports: boundary.outside,
                guide: outside_guide,
                field: format!("{path}.outside_guide"),
            });
            inside.push(Link {
                pin: id,
                guide: inside_guide,
                field: format!("{path}.inside_guide"),
                ports: boundary
                    .inside
                    .into_iter()
                    .map(|(id, i)| (mapping[&id], i))
                    .collect::<Vec<_>>(),
            });
        }
        change["boundary_pins"] = pins.into();
        if result.planning {
            change["boundaries"] = proposals.into();
            change["budget"] = json!({"selected":selected.len(),"generated_pins":inside.len(),"components":selected.len()+inside.len(),"external_ports":inside.len(),"internal_wires":child_wires.len()});
        }
        let explicit = self.appearance.is_some() || !slots.is_empty();
        if explicit {
            let mut fields = self.appearance.clone().unwrap_or_default();
            if fields.insert("circuit".into(), child.into()).is_some() {
                return Err(super::field_error(
                    "appearance",
                    "The child is the implicit appearance target.",
                ));
            }
            fields
                .entry("ports")
                .or_insert(json!([]))
                .as_array_mut()
                .ok_or_else(|| invalid("Use a list of appearance ports."))?
                .extend(slots);
            let layout = super::appearance::Layout::deserialize(Value::Object(fields))
                .map_err(|e| super::field_error("appearance", &e.to_string()))?;
            layout
                .target
                .apply(project, aliases, Some(&layout), &mut json!({}))?;
        }
        check_limits(project)?;
        // Place every body before routing so later Pins cannot obscure earlier paths.
        let mut requests = Vec::new();
        if !result.planning {
            for link in inside {
                if link.guide.is_some() {
                    guided(project, child, &link, 0, ids, result)?;
                } else if policy.is_some() {
                    add_requests(&mut requests, (link.pin, 0), &link.ports, None);
                } else {
                    route(
                        project,
                        child,
                        (link.pin, 0),
                        &link.ports,
                        fallback,
                        ids,
                        result,
                    )?;
                }
            }
            if let Some(policy) = policy {
                connect::batch(project, child, &requests, policy, ids, result)?;
            }
            cut::verify(circuit(project, child)?, &expected)?;
        }
        project.refresh_interfaces(false);
        Ok(Reconnect {
            owner,
            child,
            instance_alias: self.instance_alias.clone(),
            position,
            center,
            fallback,
            policy: policy.cloned(),
            parent: cut.parent,
            links,
            explicit_symbol: if explicit {
                circuit(project, child)?.appearance.clone()
            } else {
                None
            },
        })
    }
}

impl Reconnect {
    pub(super) fn finish(
        mut self,
        project: &mut Project,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        change: &mut Change,
        policy: Option<&crate::policy::RoutingPolicy>,
    ) -> Result<()> {
        let policy = policy.or(self.policy.as_ref());
        if let Some(symbol) = &self.explicit_symbol
            && circuit(project, self.child)?.appearance.as_ref() != Some(symbol)
        {
            return Err(super::field_error(
                "appearance",
                "The following symbol edit conflicts with the explicit extraction symbol.",
            ));
        }
        let mut instance = project
            .instance(self.child, Point::ZERO)
            .expect("new definition");
        instance.position = match self.position {
            Some(p) => p,
            None => placement(circuit(project, self.owner)?, &instance, self.center)?,
        };
        let value = &mut change.value;
        value["position"] = json!(coords(instance.position));
        let mut item = json!({"circuit":self.owner,"circuit_id":self.child,"position":coords(instance.position)});
        let ports: BTreeMap<_, _> = instance
            .interface
            .ports
            .iter()
            .enumerate()
            .map(|(i, p)| (p.pin, i))
            .collect();
        let id = add(
            project,
            self.owner,
            instance,
            ids,
            &mut item,
            &format!("{}instance_id", aliases.prefix),
        )?;
        aliases.bind(
            self.instance_alias.as_deref(),
            AgentIdKind::Component,
            self.owner,
            id,
        )?;
        value["instance_id"] = id.into();
        value["instance_agent_id"] = item["agent_id"].take();
        let mut requests = Vec::new();
        let mut symbol = json!({});
        crate::project::appearance::describe(
            &project.circuit(self.child).unwrap().interface(),
            &mut symbol,
        );
        value["slots"] = symbol["appearance"]["ports"].take();
        if change.planning {
            let slots = value["slots"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| (s["pin"].as_u64().unwrap(), s["position"].clone()))
                .collect::<BTreeMap<_, _>>();
            for b in value["boundaries"].as_array_mut().unwrap() {
                b["symbol_at"] = slots[&b["pin"].as_u64().unwrap()].clone();
            }
            return Ok(());
        }
        for mut link in self.links {
            let pin = link.pin;
            let external = std::mem::take(&mut link.ports);
            let port = (id, ports[&pin]);
            self.parent.insert(port, self.parent[&external[0]]);
            if link.guide.is_some() {
                link.pin = id;
                link.ports = external;
                guided(project, self.owner, &link, port.1, ids, change)?;
                continue;
            }
            if policy.is_some() {
                let name = circuit(project, self.child)?
                    .component(pin)
                    .unwrap()
                    .label
                    .clone();
                add_requests(&mut requests, port, &external, Some(name));
            } else {
                route(
                    project,
                    self.owner,
                    port,
                    &external,
                    self.fallback,
                    ids,
                    change,
                )?;
            }
        }
        if let Some(policy) = policy {
            connect::batch(project, self.owner, &requests, policy, ids, change)?;
        }
        cut::verify(circuit(project, self.owner)?, &self.parent)?;
        Ok(())
    }
}

fn guided(
    project: &mut Project,
    owner: Id,
    link: &Link,
    index: usize,
    ids: &mut BatchIds,
    change: &mut Change,
) -> Result<()> {
    let mut endpoints = vec![(link.pin, index)];
    endpoints.extend_from_slice(&link.ports);
    let routed = connect::route(
        project,
        owner,
        &endpoints,
        slew_core::routing::RouteStyle::Wire,
        None,
        link.guide.as_ref(),
        ids,
    )
    .map_err(|mut e| {
        e.details["field_path"] = link.field.clone().into();
        e
    })?;
    change.routed.entry(owner).or_default().extend(routed.wires);
    check_limits(project)
}

// Both sides of an automatic extraction can have dense banks of new
// terminals. Negotiate each bank together, sharing the root on wide nets.
fn add_requests(
    requests: &mut Vec<slew_core::routing::NetRequest>,
    root: Port,
    ports: &[Port],
    name: Option<String>,
) {
    for chunk in ports.chunks(63) {
        let mut endpoints = vec![root];
        endpoints.extend_from_slice(chunk);
        requests.push(slew_core::routing::NetRequest {
            endpoints,
            name: name.clone(),
            ..Default::default()
        });
    }
}

fn placement(c: &Circuit, instance: &Component, center: Point) -> Result<Point> {
    let (a, b) = instance.grid_bounds();
    let origin = Point::snapped(
        (center.x - (a.x + b.x) / 2) as f32,
        (center.y - (a.y + b.y) / 2) as f32,
    );
    let mut obstacles: Vec<_> = c.components.iter().map(Component::grid_bounds).collect();
    obstacles.extend(c.wires.iter().map(|w| (w.a.min(w.b), w.a.max(w.b))));
    // Search around the selection if centering would overlap a retained
    // component or create an electrical junction on a retained wire.
    for radius in 0i32..=24 {
        for dx in -radius..=radius {
            let dy = radius - dx.abs();
            for y in [dy, -dy] {
                let p = origin + Point::new(dx * 10, y * 10);
                let (min, max) = (p + a, p + b);
                if point(coords(p)).is_ok()
                    && !obstacles.iter().any(|(lo, hi)| {
                        min.x <= hi.x && min.y <= hi.y && max.x >= lo.x && max.y >= lo.y
                    })
                {
                    return Ok(p);
                }
            }
        }
    }
    let mut error = Error::new(
        "route_blocked",
        "No clear instance position near this selection. Supply position.",
    );
    let (min, max) = (origin + a, origin + b);
    let blockers: Vec<_> = obstacles
        .iter()
        .enumerate()
        .filter(|(_, (lo, hi))| min.x <= hi.x && min.y <= hi.y && max.x >= lo.x && max.y >= lo.y)
        .take(8)
        .map(|(i, &(lo, hi))| {
            let mut item = json!({"bounds":[coords(lo),coords(hi)]});
            if let Some(component) = c.components.get(i) {
                item["component_id"] = component.id.into();
            } else {
                item["wire_id"] = c.wires[i - c.components.len()].id.into();
            }
            item
        })
        .collect();
    error.details = json!({"phase":"placement","reason":"instance_placement","blockers":blockers,
        "position":coords(origin),"bounds":[coords(min),coords(max)],"radius":240});
    Err(error)
}

fn route(
    project: &mut Project,
    owner: Id,
    root: Port,
    ports: &[Port],
    fallback: RouteFallback,
    ids: &mut BatchIds,
    change: &mut Change,
) -> Result<()> {
    // The common root joins chunks on fan-outs larger than one router call.
    for chunk in ports.chunks(63) {
        let mut endpoints = vec![root];
        endpoints.extend_from_slice(chunk);
        let route = connect::route(
            project,
            owner,
            &endpoints,
            fallback.style(),
            None,
            None,
            ids,
        )?;
        change.routed.entry(owner).or_default().extend(route.wires);
        for mut t in route.tunnels {
            t["circuit"] = owner.into();
            change.value["tunnels"].as_array_mut().unwrap().push(t);
        }
        check_limits(project)?;
    }
    Ok(())
}
