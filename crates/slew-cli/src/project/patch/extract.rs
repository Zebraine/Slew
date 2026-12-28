//! Extract one selection on the disposable batch clone. Build the definition
//! first so a following symbol edit can choose the new instance's terminals.
mod auto;
mod cut;
pub use auto::AutoPartition;

use super::{
    Aliases, BatchIds, Change, Reference, Scope, check_limits, circuit, connect, invalid, point,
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
    #[serde(default)]
    policy: crate::policy::RoutingPolicy,
    #[serde(flatten)]
    routing: BankOptions,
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
    boundary: usize,
}

pub(super) struct Reconnect {
    owner: Id,
    child: Id,
    instance_alias: Option<String>,
    position: Option<Point>,
    center: Point,
    policy: crate::policy::RoutingPolicy,
    routing: BankOptions,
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
    ) -> Result<Reconnect> {
        let owner = self.scope.required(project, aliases)?;
        let policy = &self.policy;
        policy.validate("policy")?;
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
            let boundary_index = choice.map_or(pins.len(), |c| c.0);
            let path = format!("boundaries[{boundary_index}]");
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
            let inside_guide = choice
                .and_then(|c| c.inside_guide.clone())
                .filter(|g| g != &Guide::default());
            let outside_guide = choice
                .and_then(|c| c.outside_guide.clone())
                .filter(|g| g != &Guide::default());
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
                        guide_path(&mut e, &format!("{path}.{field}"));
                        e.details["boundary_index"] = boundary_index.into();
                        e.details["side"] = field.trim_end_matches("_guide").into();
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
                slots.push((boundary_index, id, slot));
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
                boundary: boundary_index,
                field: format!("{path}.outside_guide"),
            });
            inside.push(Link {
                pin: id,
                guide: inside_guide,
                boundary: boundary_index,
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
            let mut boundaries = BTreeMap::new();
            if !slots.is_empty() {
                let ports = fields
                    .entry("ports")
                    .or_insert(json!([]))
                    .as_array_mut()
                    .ok_or_else(|| {
                        super::field_error("appearance.ports", "Use a list of appearance ports.")
                    })?;
                for (index, pin, slot) in slots {
                    boundaries.insert(pin, index);
                    ports.push(json!({"pin":{"id":pin},"position":slot}));
                }
            }
            let layout = super::appearance::Layout::deserialize(Value::Object(fields))
                .map_err(|e| super::field_error("appearance", &e.to_string()))?;
            let mut package = json!({});
            layout
                .target
                .apply(project, aliases, Some(&layout), &mut package)
                .map_err(|mut e| {
                    let path = e.details["field_path"].as_str().unwrap_or("ports");
                    if let Some(index) = e.details["pin"]
                        .as_u64()
                        .and_then(|pin| boundaries.get(&pin))
                    {
                        e.details["boundary_index"] = (*index).into();
                        e.details["field_path"] = format!("boundaries[{index}].symbol_at").into();
                    } else {
                        e.details["field_path"] = format!("appearance.{path}").into();
                    }
                    e
                })?;
            if result.planning {
                change["recipe"] = package["recipe"].take();
            }
        }
        check_limits(project)?;
        // Place every body before routing so later Pins cannot obscure earlier paths.
        if !result.planning {
            let mut bank = Bank {
                options: self.routing,
                ..Default::default()
            };
            for link in inside {
                bank.push((link.pin, 0), link, None);
            }
            bank.route(project, child, "inside", policy, ids, result)?;
            cut::verify(circuit(project, child)?, &expected)?;
        }
        project.refresh_interfaces(false);
        Ok(Reconnect {
            owner,
            child,
            instance_alias: self.instance_alias.clone(),
            position,
            center,
            policy: policy.clone(),
            routing: self.routing,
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
    ) -> Result<()> {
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
        instance.position = placement(
            circuit(project, self.owner)?,
            &instance,
            self.center,
            self.position,
        )
        .map_err(|mut e| {
            e.details["circuit"] = self.owner.into();
            e
        })?;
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
        let mut bank = Bank {
            options: self.routing,
            ..Default::default()
        };
        let def = project.circuit(self.child).unwrap();
        crate::project::appearance::report(def, &def.interface(), value)?;
        if change.planning {
            let slots = value["slots"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| (s["pin"].as_u64().unwrap(), s["drawing"].clone()))
                .collect::<BTreeMap<_, _>>();
            for b in value["boundaries"].as_array_mut().unwrap() {
                b["symbol_at"] = slots[&b["pin"].as_u64().unwrap()].clone();
            }
            return Ok(());
        }
        for link in self.links {
            let port = (id, ports[&link.pin]);
            self.parent.insert(port, self.parent[&link.ports[0]]);
            let name = circuit(project, self.child)?
                .component(link.pin)
                .unwrap()
                .label
                .clone();
            bank.push(port, link, Some(name));
        }
        bank.route(project, self.owner, "outside", &self.policy, ids, change)?;
        cut::verify(circuit(project, self.owner)?, &self.parent)?;
        Ok(())
    }
}

#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default)]
struct BankOptions {
    order: connect::Order,
    allow_reverse: bool,
}

/// Keep each chunk's original cut witness beside the resolved router request.
#[derive(Default)]
struct Bank {
    options: BankOptions,
    requests: Vec<slew_core::routing::NetRequest>,
    fields: Vec<(usize, String)>,
}
impl Bank {
    fn push(&mut self, root: Port, link: Link, name: Option<String>) {
        for chunk in link.ports.chunks(63) {
            let mut endpoints = vec![root];
            endpoints.extend_from_slice(chunk);
            self.requests.push(slew_core::routing::NetRequest {
                endpoints,
                constraints: slew_core::routing::RouteConstraints {
                    allow_reverse: Some(self.options.allow_reverse && link.guide.is_none()),
                    ..Default::default()
                },
                guide: link.guide.clone(),
                name: name.clone(),
                ..Default::default()
            });
            self.fields.push((link.boundary, link.field.clone()));
        }
    }
    fn route(
        self,
        project: &mut Project,
        owner: Id,
        side: &str,
        policy: &crate::policy::RoutingPolicy,
        ids: &mut BatchIds,
        change: &mut Change,
    ) -> Result<()> {
        let (outcomes, summary) = connect::batch(
            project,
            owner,
            &self.requests,
            policy,
            ids,
            change,
            matches!(self.options.order, connect::Order::Request),
        )
        .map_err(|mut e| {
            e.details["side"] = side.into();
            if let Some(i) = e.details["net_index"].as_u64()
                && let Some((index, path)) = self.fields.get(i as usize)
            {
                e.details["boundary_index"] = (*index).into();
                guide_path(&mut e, path);
            }
            e
        })?;
        change.value["routing"][side] = json!({"nets":outcomes,"summary":summary});
        Ok(())
    }
}

fn guide_path(e: &mut Error, prefix: &str) {
    let path = e.details["field_path"].as_str().unwrap_or("");
    e.details["field_path"] =
        if path.starts_with("waypoints") || path.starts_with("trunk") || path == "route_mode" {
            format!("{prefix}.{path}")
        } else {
            prefix.to_owned()
        }
        .into();
}

fn placement(
    c: &Circuit,
    instance: &Component,
    center: Point,
    explicit: Option<Point>,
) -> Result<Point> {
    let (a, b) = instance.grid_bounds();
    let origin = explicit.unwrap_or_else(|| {
        Point::snapped(
            (center.x - (a.x + b.x) / 2) as f32,
            (center.y - (a.y + b.y) / 2) as f32,
        )
    });
    let ports = instance.ports();
    let mut obstacles = Vec::new();
    for part in &c.components {
        obstacles.push(("component_id", part.id, part.grid_bounds()));
        obstacles.extend(
            part.ports()
                .into_iter()
                .map(|p| ("component_id", part.id, (p, p))),
        );
    }
    obstacles.extend(
        c.wires
            .iter()
            .map(|w| ("wire_id", w.id, (w.a.min(w.b), w.a.max(w.b)))),
    );
    let limit = if explicit.is_some() { 0 } else { 24 };
    let mut samples = Vec::new();
    let mut attempts = Vec::new();
    let mut count = 0;
    let mut blockers = 0;
    for radius in 0i32..=limit {
        for dx in -radius..=radius {
            let dy = radius - dx.abs();
            for y in [dy, -dy].into_iter().take(if dy == 0 { 1 } else { 2 }) {
                let p = origin + Point::new(dx * 10, y * 10);
                count += 1;
                let (min, max) = (p + a, p + b);
                let out = point(coords(p)).is_err()
                    || ports.iter().any(|&q| point(coords(q + p)).is_err());
                let conflict = obstacles.iter().find(|(_, _, (lo, hi))| {
                    let touches = |min: Point, max: Point| {
                        min.x <= hi.x && min.y <= hi.y && max.x >= lo.x && max.y >= lo.y
                    };
                    touches(min, max) || ports.iter().any(|&q| touches(p + q, p + q))
                });
                if !out && conflict.is_none() {
                    return Ok(p);
                }
                if let Some(&(key, id, (lo, hi))) = conflict {
                    blockers += 1;
                    if samples.len() < 8 {
                        samples.push(json!({key:id,"bounds":[coords(lo),coords(hi)],"position":coords(p),"reason":"overlap"}));
                    }
                }
                if attempts.len() < 8 {
                    attempts.push(json!({"kind":"placement","bounds":[coords(min),coords(max)],"position":coords(p),"pops_used":0,"rejected":if out{"out_of_range"}else{"overlap"}}));
                }
            }
        }
    }
    let mut e = Error::new(
        "placement_blocked",
        "No clear instance placement among the tested positions.",
    );
    e.details = json!({"phase":"placement","side":"outside","field_path":"position","reason":if explicit.is_some(){"instance_collision"}else{"placement_exhausted"},
        "position":coords(origin),"bounds":[coords(origin+a),coords(origin+b)],"radius":limit*10,"blockers":samples,"blocker_count":blockers,
        "attempts":attempts,"candidate_count":count,"truncated":count>8,"windows":[],"contact_proof":[],"pops_used":0,"rejected_alternatives":attempts});
    Err(e)
}
